use std::sync::Arc;

use cyder_domain::credit::AccountCurrency;
use futures::future::join_all;

use super::*;
use crate::{DatabaseIoConfig, TestDatabase};

async fn sqlite_database(name: &str, pool_size: u32) -> TestDatabase {
    TestDatabase::new_sqlite_source16(name, pool_size, DatabaseIoConfig::default()).await
}

async fn insert_api_key(database: &TestDatabase, id: i64) {
    let version_id = id + 10_000;
    database
        .execute_unbounded_fixture_batch(format!(
            "BEGIN;
             INSERT INTO api_key (
                id, current_version_id, current_name, description, revision,
                deleted_at, created_at, updated_at
             ) VALUES ({id}, {version_id}, 'credit-{id}', NULL, 0, NULL, 10, 10);
             INSERT INTO api_key_version (
                id, api_key_id, version_no, name, is_enabled, expires_at,
                default_action, rate_limit_rpm, max_concurrent_requests,
                quota_daily_requests, quota_daily_tokens, quota_monthly_tokens, created_at
             ) VALUES (
                {version_id}, {id}, 1, 'credit-{id}', TRUE, NULL,
                'ALLOW', NULL, NULL, NULL, NULL, NULL, 10
             );
             INSERT INTO api_key_credential (
                id, api_key_id, api_key_hash, key_prefix, key_last4,
                secret_ciphertext, secret_nonce, secret_format_version,
                secret_key_fingerprint, created_at, revoked_at
             ) VALUES (
                {credential_id}, {id}, 'credit-hash-{id}', 'ck-{id}', '{id:04}',
                NULL, NULL, NULL, NULL, 10, NULL
             );
             COMMIT;",
            credential_id = id + 20_000,
        ))
        .await;
}

async fn create_account(
    database: &TestDatabase,
    account_id: i64,
    api_key_id: i64,
    opening_amount_picos: i64,
) -> CreditAccountSnapshot {
    create_account_with_currency(
        database,
        account_id,
        api_key_id,
        AccountCurrency::Usd,
        opening_amount_picos,
    )
    .await
}

async fn create_account_with_currency(
    database: &TestDatabase,
    account_id: i64,
    api_key_id: i64,
    currency: AccountCurrency,
    opening_amount_picos: i64,
) -> CreditAccountSnapshot {
    CreditAccountRepository::create(
        database.runtime().as_ref(),
        CreateCreditAccountInput {
            account_id,
            api_key_id,
            currency,
            opening_amount_picos,
            created_at: 20,
        },
    )
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_api_key_balance_snapshot_fails_closed() {
    let database = sqlite_database("account-balance-snapshot.sqlite", 2).await;
    insert_api_key(&database, 1).await;
    create_account_with_currency(&database, 101, 1, AccountCurrency::Cny, 29_050_000_000_000).await;

    let snapshot = CreditAccountRepository::load_api_key_balance_snapshot(
        database.runtime().as_ref(),
        "credit-hash-1",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(snapshot.api_key_id, 1);
    assert_eq!(snapshot.name, "credit-1");
    assert!(snapshot.is_enabled);
    assert_eq!(
        snapshot.account,
        Some(AccountBalanceSnapshot {
            currency: AccountCurrency::Cny,
            available_amount_picos: 29_050_000_000_000,
        })
    );

    database
        .execute_unbounded_fixture_batch(
            "DELETE FROM credit_balance_projection WHERE credit_account_id = 101",
        )
        .await;
    let missing_projection = CreditAccountRepository::load_api_key_balance_snapshot(
        database.runtime().as_ref(),
        "credit-hash-1",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(missing_projection.account, None);

    database
        .execute_unbounded_fixture_batch(
            "UPDATE api_key_credential
                SET api_key_hash = NULL, revoked_at = 30
              WHERE api_key_id = 1 AND revoked_at IS NULL",
        )
        .await;
    assert_eq!(
        CreditAccountRepository::load_api_key_balance_snapshot(
            database.runtime().as_ref(),
            "credit-hash-1",
        )
        .await
        .unwrap(),
        None
    );
}

fn adjustment(
    account_id: i64,
    operation_id: u128,
    operation: CreditAdjustmentOperation,
    amount_micros: i64,
    created_at: i64,
) -> ManagerAdjustmentInput {
    ManagerAdjustmentInput {
        account_id,
        operation_id: Uuid::from_u128(operation_id),
        operation,
        amount: ManagerAmountMicros::try_new(amount_micros).unwrap(),
        reason: " operator correction ".to_string(),
        created_at,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_adjustment_receipt_idempotency_zero_set_and_batched_reasons() {
    let database = sqlite_database("r99-credit-adjustment.sqlite", 4).await;
    insert_api_key(&database, 1).await;
    insert_api_key(&database, 2).await;
    let account = create_account(&database, 101, 1, 5_000_000).await;
    assert_eq!(account.projection.revision, 1);

    let add = adjustment(101, 1, CreditAdjustmentOperation::Add, 1, 30);
    let added = CreditAccountRepository::adjust(database.runtime().as_ref(), add.clone())
        .await
        .unwrap();
    assert!(added.created);
    assert_eq!(added.receipt.requested_amount_picos, 1_000_000);
    assert_eq!(added.receipt.applied_delta_picos, 1_000_000);
    assert_eq!(added.receipt.balance_revision, 2);
    assert_eq!(added.projection.available_amount_picos, 6_000_000);

    let replayed = CreditAccountRepository::adjust(database.runtime().as_ref(), add)
        .await
        .unwrap();
    assert!(!replayed.created);
    assert_eq!(replayed.receipt, added.receipt);
    let mut changed_reason = adjustment(101, 1, CreditAdjustmentOperation::Add, 1, 30);
    changed_reason.reason = "different reason".to_string();
    assert!(matches!(
        CreditAccountRepository::adjust(database.runtime().as_ref(), changed_reason).await,
        Err(CreditAccountRepositoryError::OperationConflict(_))
    ));

    create_account(&database, 102, 2, 0).await;
    let conflict = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(102, 1, CreditAdjustmentOperation::Add, 1, 30),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        conflict,
        CreditAccountRepositoryError::OperationConflict(_)
    ));

    let deducted = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(101, 2, CreditAdjustmentOperation::Deduct, 8, 31),
    )
    .await
    .unwrap();
    assert_eq!(deducted.projection.available_amount_picos, -2_000_000);
    let set_zero = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(101, 3, CreditAdjustmentOperation::SetTo, 0, 32),
    )
    .await
    .unwrap();
    assert_eq!(set_zero.receipt.resulting_available_amount_picos, 0);
    assert_eq!(set_zero.transaction.unwrap().amount_picos, 2_000_000);
    let zero_revision = set_zero.projection.revision;

    let no_op = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(101, 4, CreditAdjustmentOperation::SetTo, 0, 33),
    )
    .await
    .unwrap();
    assert!(no_op.transaction.is_none());
    assert_eq!(no_op.receipt.balance_revision, zero_revision);
    assert_eq!(no_op.projection.revision, zero_revision);

    let page =
        CreditAccountRepository::list_transactions(database.runtime().as_ref(), 101, None, 20)
            .await
            .unwrap();
    assert_eq!(page.items.len(), 4);
    assert!(page.items.iter().take(3).all(|item| {
        item.manager_operation_id.is_some() && item.reason.as_deref() == Some("operator correction")
    }));
    assert!(page.items.last().unwrap().manager_operation_id.is_none());
    assert!(page.items.last().unwrap().reason.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_adjustment_failure_rolls_back_receipt_transaction_and_projection() {
    let database = sqlite_database("r99-credit-adjustment-rollback.sqlite", 2).await;
    insert_api_key(&database, 1).await;
    create_account(&database, 101, 1, 0).await;
    let input = adjustment(101, 1, CreditAdjustmentOperation::Add, 1, 30);
    let error = CreditAccountRepository::adjust_with_failpoint(
        database.runtime().as_ref(),
        input.clone(),
        CreditRepositoryFailpoint::AfterTransactionInsert,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        CreditAccountRepositoryError::InjectedFailure
    ));
    let account = CreditAccountRepository::load(database.runtime().as_ref(), 101)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.projection.revision, 0);
    assert_eq!(account.projection.available_amount_picos, 0);
    assert!(
        CreditAccountRepository::list_transactions(database.runtime().as_ref(), 101, None, 20,)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(
        CreditAccountRepository::adjust(database.runtime().as_ref(), input)
            .await
            .unwrap()
            .created
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_same_operation_concurrency_creates_one_receipt_and_transaction() {
    let database = sqlite_database("r99-credit-adjustment-concurrency.sqlite", 8).await;
    insert_api_key(&database, 1).await;
    create_account(&database, 101, 1, 0).await;
    let runtime = database.runtime();
    let input = adjustment(101, 1, CreditAdjustmentOperation::Add, 1, 30);
    let results = join_all((0..8).map(|_| {
        let runtime = Arc::clone(&runtime);
        let input = input.clone();
        async move { CreditAccountRepository::adjust(&runtime, input).await }
    }))
    .await
    .into_iter()
    .collect::<Result<Vec<_>, _>>()
    .unwrap();
    assert_eq!(results.iter().filter(|result| result.created).count(), 1);
    assert!(results.iter().all(|result| {
        result.receipt == results[0].receipt
            && result.projection.available_amount_picos == 1_000_000
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_projection_audit_rebuilds_each_terminal_field_and_missing_is_corruption() {
    let database = sqlite_database("r99-credit-projection-rebuild.sqlite", 2).await;
    insert_api_key(&database, 1).await;
    insert_api_key(&database, 2).await;
    create_account(&database, 101, 1, 5_000_000).await;
    CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(101, 1, CreditAdjustmentOperation::Deduct, 2, 30),
    )
    .await
    .unwrap();
    let healthy = CreditAccountRepository::audit_projection(database.runtime().as_ref(), 101)
        .await
        .unwrap();
    assert!(healthy.consistent);
    assert_eq!(healthy.expected.available_amount_picos, 3_000_000);
    assert_eq!(healthy.expected.consumed_amount_picos, 0);
    assert_eq!(healthy.expected.unknown_exposure_count, 0);
    assert_eq!(healthy.expected.revision, 2);

    database
        .execute_unbounded_fixture_batch(
            "UPDATE credit_balance_projection SET revision = 99,
             available_amount_picos = -9, consumed_amount_picos = 8,
             unknown_exposure_count = 7, updated_at = 99
             WHERE credit_account_id = 101",
        )
        .await;
    let damaged = CreditAccountRepository::audit_projection(database.runtime().as_ref(), 101)
        .await
        .unwrap();
    assert!(!damaged.consistent);
    let rebuilt = CreditAccountRepository::rebuild_projection(database.runtime().as_ref(), 101)
        .await
        .unwrap();
    assert!(!rebuilt.consistent);
    assert_eq!(
        rebuilt.expected,
        CreditAccountRepository::load(database.runtime().as_ref(), 101)
            .await
            .unwrap()
            .unwrap()
            .projection
    );

    create_account(&database, 102, 2, 0).await;
    database
        .execute_unbounded_fixture_batch(
            "DELETE FROM credit_balance_projection WHERE credit_account_id = 102",
        )
        .await;
    assert!(matches!(
        CreditAccountRepository::load(database.runtime().as_ref(), 102).await,
        Err(CreditAccountRepositoryError::Integrity(_))
    ));
}
