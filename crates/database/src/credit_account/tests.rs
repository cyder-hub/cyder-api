use std::sync::Arc;

use chrono::{Duration, NaiveDate};
use diesel::connection::SimpleConnection;
use futures::future::join_all;

use super::*;
use crate::DatabaseIoConfig;
use crate::{TestDatabase, startup::StartupDatabaseBackend};

async fn sqlite_database(name: &str, pool_size: u32) -> TestDatabase {
    TestDatabase::new_sqlite(name, pool_size, DatabaseIoConfig::default()).await
}

async fn insert_api_key(database: &TestDatabase, id: i64) {
    database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO api_key (
                    id, api_key_hash, key_prefix, key_last4, name, default_action,
                    is_enabled, created_at, updated_at
                 ) VALUES (
                    {id}, 'hash-{id}', 'cyde', 'last', 'credit-{id}', 'ALLOW',
                    TRUE, 100, 100
                 )"
        ))
        .await;
}

async fn create_account(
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
            created_at: 100,
        },
    )
    .await
    .expect("credit account should create")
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
        reason: " repository test adjustment ".to_string(),
        created_at,
    }
}

async fn insert_plan_cycle(
    database: &TestDatabase,
    account_id: i64,
    plan_id: i64,
    version_id: i64,
    cycle_id: i64,
    grant: i64,
) {
    database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO credit_replenishment_plan (
                    id, credit_account_id, revision, enabled, next_scheduled_at,
                    created_at, updated_at
                 ) VALUES ({plan_id}, {account_id}, 1, TRUE, 200, 100, 100);
                 INSERT INTO credit_replenishment_plan_version (
                    id, plan_id, version, mode, amount_picos, cap_amount_picos,
                    interval_kind, timezone, effective_from, created_at
                 ) VALUES (
                    {version_id}, {plan_id}, 1, 'FIXED_GRANT', {grant}, {grant},
                    'DAILY', 'UTC', 100, 100
                 );
                 INSERT INTO credit_replenishment_cycle (
                    id, plan_id, plan_version_id, local_cycle_key, scheduled_at,
                    balance_before_picos, balance_after_picos,
                    granted_amount_picos, created_at
                 ) VALUES (
                    {cycle_id}, {plan_id}, {version_id}, 'DAILY:2026-08-25', 200,
                    20000000, {after}, {grant}, 200
                 )",
            after = 20_000_000_i64.checked_add(grant).unwrap()
        ))
        .await;
}

async fn insert_settlement_sources(
    database: &TestDatabase,
    request_record_id: i64,
    cost_fact_id: i64,
    source_amount_picos: i64,
    rating_status: &str,
    fx_observation_id: i64,
    fx_fact_id: i64,
) {
    database
        .insert_request_record_fixture(request_record_id)
        .await;
    let (calculated_currency, calculated_amount, known_currency, known_amount) = match rating_status
    {
        "RATED" => (
            "'USD'",
            source_amount_picos.to_string(),
            "NULL",
            "NULL".into(),
        ),
        "PARTIALLY_RATED" => (
            "NULL",
            "NULL".into(),
            "'USD'",
            source_amount_picos.to_string(),
        ),
        _ => ("NULL", "NULL".into(), "NULL", "NULL".into()),
    };
    database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO cost_fact (
                    id, request_record_id, billing_mode, status, pricing_at,
                    schema_version, engine_version, input_fingerprint,
                    version_currency_code, calculated_currency_code,
                    calculated_amount_picos, known_subtotal_currency_code,
                    known_subtotal_amount_picos, created_at
                 ) VALUES (
                    {cost_fact_id}, {request_record_id}, 'METERED', '{rating_status}', 150,
                    2, 1, '{cost_fact_id:064x}', 'USD', {calculated_currency},
                    {calculated_amount}, {known_currency}, {known_amount}, 160
                 );
                 INSERT INTO fx_rate_observation (
                    id, kind, provider, provider_date, published_at, fetched_at,
                    effective_at, server_local_date, fingerprint, raw_sha256,
                    manual_reason, created_at
                 ) VALUES (
                    {fx_observation_id}, 'AUTOMATIC', 'ECB', '2026-08-25', 120, 120,
                    120, '2026-08-25', '{fx_observation_id:064x}', NULL, NULL, 120
                 );
                 INSERT INTO fx_rate_fact (
                    id, observation_id, base_currency, quote_currency,
                    rate_numerator, rate_denominator, derivation,
                    parent_fact_id_a, parent_fact_id_b, provider_date,
                    published_at, effective_at, fingerprint, created_at
                 ) VALUES (
                    {fx_fact_id}, {fx_observation_id}, 'USD', 'CNY', 7, 1, 'DIRECT',
                    NULL, NULL, '2026-08-25', 120, 120, '{fx_fact_id:064x}', 120
                 )"
        ))
        .await;
}

fn settled_input(
    request_record_id: i64,
    cost_fact_id: i64,
    account_id: i64,
    fx_fact_id: i64,
    source_amount_picos: i64,
    converted_amount_picos: i64,
    created_at: i64,
) -> CreditSettlementInput {
    CreditSettlementInput {
        request_record_id,
        cost_fact_id,
        account_id,
        fx_rate_fact_id: fx_fact_id,
        status: CreditSettlementStatus::Settled,
        source_currency: Some("USD".to_string()),
        source_amount_picos: Some(source_amount_picos),
        account_currency: AccountCurrency::Cny,
        converted_amount_picos: Some(converted_amount_picos),
        unknown_exposure_delta: 0,
        failure_reason: None,
        created_at,
    }
}

fn execute_startup(database: &TestDatabase, sql: &str) -> Result<(), diesel::result::Error> {
    let mut connection = database.startup_connection();
    match connection.backend_mut() {
        StartupDatabaseBackend::Postgres(connection) => connection.batch_execute(sql),
        StartupDatabaseBackend::Sqlite(connection) => connection.batch_execute(sql),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_account_adjustment_noop_close_overflow_and_keyset_matrix() {
    let database = sqlite_database("credit-adjustment.sqlite", 8).await;
    insert_api_key(&database, 1).await;
    insert_api_key(&database, 2).await;
    let account = create_account(&database, 10, 1, AccountCurrency::Usd, 5_000_000).await;
    assert_eq!(account.projection.revision, 1);
    assert_eq!(account.projection.available_amount_picos, 5_000_000);
    let second = create_account(&database, 20, 2, AccountCurrency::Usd, 0).await;
    assert_eq!(second.projection.revision, 0);
    assert!(second.projection.last_transaction_id.is_none());

    let add = adjustment(10, 1, CreditAdjustmentOperation::Add, 1, 200);
    let added = CreditAccountRepository::adjust(database.runtime().as_ref(), add.clone())
        .await
        .unwrap();
    assert!(added.created);
    assert_eq!(added.projection.available_amount_picos, 6_000_000);
    assert_eq!(added.projection.revision, 2);
    let replay = CreditAccountRepository::adjust(database.runtime().as_ref(), add.clone())
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.receipt, added.receipt);
    assert_eq!(replay.transaction, added.transaction);

    let conflict = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(20, 1, CreditAdjustmentOperation::Add, 1, 200),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        conflict,
        CreditAccountRepositoryError::OperationConflict(_)
    ));

    let deducted = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(10, 2, CreditAdjustmentOperation::Deduct, 8, 201),
    )
    .await
    .unwrap();
    assert_eq!(deducted.projection.available_amount_picos, -2_000_000);
    assert_eq!(deducted.projection.consumed_amount_picos, 0);
    let set_zero = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(10, 3, CreditAdjustmentOperation::SetTo, 0, 202),
    )
    .await
    .unwrap();
    assert_eq!(set_zero.transaction.unwrap().amount_picos, 2_000_000);
    let noop = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(10, 4, CreditAdjustmentOperation::SetTo, 0, 203),
    )
    .await
    .unwrap();
    assert!(noop.transaction.is_none());
    assert_eq!(noop.receipt.projection_revision, 4);

    let first_page =
        CreditAccountRepository::list_transactions(database.runtime().as_ref(), 10, None, 2)
            .await
            .unwrap();
    assert_eq!(first_page.items.len(), 2);
    let second_page = CreditAccountRepository::list_transactions(
        database.runtime().as_ref(),
        10,
        first_page.next_cursor,
        2,
    )
    .await
    .unwrap();
    assert_eq!(second_page.items.len(), 2);
    assert!(matches!(
        CreditAccountRepository::list_transactions(
            database.runtime().as_ref(),
            10,
            Some(CreditTransactionCursor {
                created_at: 999,
                id: 999,
            }),
            10,
        )
        .await,
        Err(CreditAccountRepositoryError::CursorNotFound)
    ));

    let closed = CreditAccountRepository::close(database.runtime().as_ref(), 10, 300)
        .await
        .unwrap();
    assert_eq!(closed.status, CreditAccountStatus::Closed);
    assert!(matches!(
        CreditAccountRepository::adjust(
            database.runtime().as_ref(),
            adjustment(10, 5, CreditAdjustmentOperation::Add, 1, 301),
        )
        .await,
        Err(CreditAccountRepositoryError::AccountClosed(10))
    ));

    insert_api_key(&database, 3).await;
    create_account(&database, 30, 3, AccountCurrency::Usd, i64::MAX).await;
    assert!(matches!(
        CreditAccountRepository::adjust(
            database.runtime().as_ref(),
            adjustment(30, 6, CreditAdjustmentOperation::Add, 1, 200),
        )
        .await,
        Err(CreditAccountRepositoryError::Amount(
            CreditAmountError::ArithmeticOverflow
        ))
    ));
    assert_eq!(
        CreditAccountRepository::load(database.runtime().as_ref(), 30)
            .await
            .unwrap()
            .unwrap()
            .projection
            .revision,
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_periodic_and_settlement_idempotency_currency_and_rollback_matrix() {
    let database = sqlite_database("credit-settlement.sqlite", 12).await;
    insert_api_key(&database, 1).await;
    create_account(&database, 10, 1, AccountCurrency::Cny, 20_000_000).await;
    insert_plan_cycle(&database, 10, 20, 21, 22, 5_000_000).await;
    let periodic = PeriodicGrantInput {
        account_id: 10,
        replenishment_cycle_id: 22,
        amount_picos: 5_000_000,
        created_at: 200,
    };
    assert!(
        CreditAccountRepository::append_periodic_grant_for_test(
            database.runtime().as_ref(),
            periodic.clone(),
        )
        .await
        .unwrap()
        .created
    );
    assert!(
        !CreditAccountRepository::append_periodic_grant_for_test(
            database.runtime().as_ref(),
            periodic.clone(),
        )
        .await
        .unwrap()
        .created
    );
    let mut conflicting_periodic = periodic;
    conflicting_periodic.amount_picos = 4_000_000;
    assert!(matches!(
        CreditAccountRepository::append_periodic_grant_for_test(
            database.runtime().as_ref(),
            conflicting_periodic,
        )
        .await,
        Err(CreditAccountRepositoryError::CycleConflict(22))
    ));

    insert_settlement_sources(&database, 31, 32, 4_000_000, "RATED", 33, 34).await;
    let settlement = settled_input(31, 32, 10, 34, 4_000_000, 3_000_000, 300);
    let rolled_back = CreditAccountRepository::settle_with_failpoint(
        database.runtime().as_ref(),
        settlement.clone(),
        CreditRepositoryFailpoint::AfterTransactionInsert,
    )
    .await;
    assert!(matches!(
        rolled_back,
        Err(CreditAccountRepositoryError::InjectedFailure)
    ));
    let rolled_back = CreditAccountRepository::settle_with_failpoint(
        database.runtime().as_ref(),
        settlement.clone(),
        CreditRepositoryFailpoint::AfterSettlementInsert,
    )
    .await;
    assert!(matches!(
        rolled_back,
        Err(CreditAccountRepositoryError::InjectedFailure)
    ));
    assert!(
        CreditAccountRepository::load_settlement_by_request(database.runtime().as_ref(), 31,)
            .await
            .unwrap()
            .is_none()
    );

    let settled = CreditAccountRepository::settle(database.runtime().as_ref(), settlement.clone())
        .await
        .unwrap();
    assert!(settled.created);
    assert_eq!(settled.transaction.unwrap().amount_picos, -3_000_000);
    assert_eq!(settled.projection.available_amount_picos, 22_000_000);
    assert_eq!(settled.projection.consumed_amount_picos, 3_000_000);
    assert!(
        execute_startup(
            &database,
            &format!(
                "UPDATE credit_settlement SET failure_reason = 'CORRUPT' WHERE id = {}",
                settled.settlement.id
            ),
        )
        .is_err()
    );
    assert!(
        execute_startup(
            &database,
            &format!(
                "DELETE FROM credit_settlement WHERE id = {}",
                settled.settlement.id
            ),
        )
        .is_err()
    );
    let replay = CreditAccountRepository::settle(database.runtime().as_ref(), settlement.clone())
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.settlement, settled.settlement);
    let mut conflict = settlement.clone();
    conflict.converted_amount_picos = Some(2_000_000);
    assert!(matches!(
        CreditAccountRepository::settle(database.runtime().as_ref(), conflict).await,
        Err(CreditAccountRepositoryError::SettlementConflict(31))
    ));
    let mut mismatch = settlement;
    mismatch.request_record_id = 41;
    mismatch.cost_fact_id = 42;
    mismatch.account_currency = AccountCurrency::Usd;
    assert!(matches!(
        CreditAccountRepository::settle(database.runtime().as_ref(), mismatch).await,
        Err(CreditAccountRepositoryError::CurrencyMismatch)
    ));

    insert_settlement_sources(&database, 41, 42, 0, "RATED", 43, 44).await;
    let zero = settled_input(41, 42, 10, 44, 0, 0, 301);
    let zero = CreditAccountRepository::settle(database.runtime().as_ref(), zero)
        .await
        .unwrap();
    assert!(zero.transaction.is_none());
    assert_eq!(
        zero.projection.revision,
        settled.projection.revision + 1,
        "a zero-debit settlement advances the projection revision without inventing a transaction"
    );

    insert_settlement_sources(&database, 51, 52, 2_000_000, "PARTIALLY_RATED", 53, 54).await;
    let partial = CreditSettlementInput {
        status: CreditSettlementStatus::PartiallySettled,
        unknown_exposure_delta: 1,
        ..settled_input(51, 52, 10, 54, 2_000_000, 1_000_000, 302)
    };
    let partial = CreditAccountRepository::settle(database.runtime().as_ref(), partial)
        .await
        .unwrap();
    assert_eq!(partial.projection.unknown_exposure_count, 1);
    assert_eq!(partial.projection.consumed_amount_picos, 4_000_000);
}

async fn insert_scale_ledger(
    database: &TestDatabase,
    account_id: i64,
    plan_id: i64,
    version_id: i64,
    count: usize,
    id_base: i64,
) {
    let mut sql = format!(
        "INSERT INTO credit_replenishment_plan (
                id, credit_account_id, revision, enabled, created_at, updated_at
             ) VALUES ({plan_id}, {account_id}, 1, TRUE, 100, 100);
             INSERT INTO credit_replenishment_plan_version (
                id, plan_id, version, mode, amount_picos, cap_amount_picos,
                interval_kind, timezone, effective_from, created_at
             ) VALUES (
                {version_id}, {plan_id}, 1, 'FIXED_GRANT', 1, 1,
                'DAILY', 'UTC', 100, 100
             );"
    );
    let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
    for ordinal in 0..count {
        let cycle_id = id_base + i64::try_from(ordinal).unwrap() * 2;
        let transaction_id = cycle_id + 1;
        let date = start + Duration::days(i64::try_from(ordinal).unwrap());
        let created_at = 200 + i64::try_from(ordinal).unwrap();
        let balance_before = i64::try_from(ordinal).unwrap();
        let balance_after = balance_before + 1;
        sql.push_str(&format!(
            "INSERT INTO credit_replenishment_cycle (
                    id, plan_id, plan_version_id, local_cycle_key, scheduled_at,
                    balance_before_picos, balance_after_picos,
                    granted_amount_picos, created_at
                 ) VALUES (
                    {cycle_id}, {plan_id}, {version_id}, 'DAILY:{date}',
                    {created_at}, {balance_before}, {balance_after}, 1, {created_at}
                 );
                 INSERT INTO credit_transaction (
                    id, credit_account_id, kind, amount_picos,
                    replenishment_cycle_id, created_at
                 ) VALUES (
                    {transaction_id}, {account_id}, 'PERIODIC_GRANT', 1,
                    {cycle_id}, {created_at}
                 );"
        ));
    }
    database.execute_unbounded_fixture_batch(sql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_rebuild_100_and_1000_repairs_corruption_missing_tail_and_is_byte_stable() {
    let database = sqlite_database("credit-rebuild.sqlite", 8).await;
    insert_api_key(&database, 1).await;
    insert_api_key(&database, 2).await;
    create_account(&database, 10, 1, AccountCurrency::Usd, 0).await;
    create_account(&database, 20, 2, AccountCurrency::Usd, 0).await;
    insert_scale_ledger(&database, 10, 30, 31, 100, 1_000).await;
    insert_scale_ledger(&database, 20, 40, 41, 1_000, 10_000).await;

    for (account_id, expected_count) in [(10, 100_i64), (20, 1_000_i64)] {
        let missing_tail =
            CreditAccountRepository::audit_projection(database.runtime().as_ref(), account_id)
                .await
                .unwrap();
        assert!(!missing_tail.consistent);
        assert_eq!(missing_tail.expected.revision, expected_count);
        let rebuild_started = std::time::Instant::now();
        let rebuilt =
            CreditAccountRepository::rebuild_projection(database.runtime().as_ref(), account_id)
                .await
                .unwrap();
        assert!(!rebuilt.consistent);
        assert_eq!(rebuilt.expected.available_amount_picos, expected_count);
        if expected_count == 1_000 {
            eprintln!(
                "R7.6 performance: fixture=1000 credit transactions rebuild; elapsed_ms={}; query_count={}; peak_rss_kib={}",
                rebuild_started.elapsed().as_millis(),
                CREDIT_PROJECTION_REBUILD_SQLITE_STATEMENT_COUNT,
                crate::test_support::process_peak_resident_kib().unwrap_or(0),
            );
        }
        let audit =
            CreditAccountRepository::audit_projection(database.runtime().as_ref(), account_id)
                .await
                .unwrap();
        assert!(audit.consistent);
        assert_eq!(audit.stored, rebuilt.expected);

        execute_startup(
            &database,
            &format!(
                "UPDATE credit_balance_projection
                     SET available_amount_picos = available_amount_picos + 7
                     WHERE credit_account_id = {account_id}"
            ),
        )
        .unwrap();
        assert!(
            !CreditAccountRepository::audit_projection(database.runtime().as_ref(), account_id,)
                .await
                .unwrap()
                .consistent
        );
        assert!(matches!(
            CreditAccountRepository::rebuild_projection_with_failpoint(
                database.runtime().as_ref(),
                account_id,
                CreditRepositoryFailpoint::BeforeProjectionReplace,
            )
            .await,
            Err(CreditAccountRepositoryError::InjectedFailure)
        ));
        let repaired =
            CreditAccountRepository::rebuild_projection(database.runtime().as_ref(), account_id)
                .await
                .unwrap();
        assert!(!repaired.consistent);
        let byte_stable =
            CreditAccountRepository::rebuild_projection(database.runtime().as_ref(), account_id)
                .await
                .unwrap();
        assert!(byte_stable.consistent);
        assert_eq!(byte_stable.stored, byte_stable.expected);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_rebuild_uses_checked_i128_and_rejects_an_i64_projection_overflow() {
    let database = sqlite_database("credit-rebuild-overflow.sqlite", 4).await;
    insert_api_key(&database, 1).await;
    create_account(&database, 10, 1, AccountCurrency::Usd, 0).await;
    database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO credit_replenishment_plan (
                    id, credit_account_id, revision, enabled, created_at, updated_at
                 ) VALUES (20, 10, 1, TRUE, 100, 100);
                 INSERT INTO credit_replenishment_plan_version (
                    id, plan_id, version, mode, amount_picos, cap_amount_picos,
                    interval_kind, timezone, effective_from, created_at
                 ) VALUES (
                    21, 20, 1, 'FIXED_GRANT', {max}, {max},
                    'DAILY', 'UTC', 100, 100
                 );
                 INSERT INTO credit_replenishment_cycle (
                    id, plan_id, plan_version_id, local_cycle_key, scheduled_at,
                    balance_before_picos, balance_after_picos,
                    granted_amount_picos, created_at
                 ) VALUES
                    (22, 20, 21, 'DAILY:2026-08-25', 200, 0, {max}, {max}, 200),
                    (23, 20, 21, 'DAILY:2026-08-26', 201, {max}, {min}, 1, 201);
                 INSERT INTO credit_transaction (
                    id, credit_account_id, kind, amount_picos,
                    replenishment_cycle_id, created_at
                 ) VALUES
                    (24, 10, 'PERIODIC_GRANT', {max}, 22, 200),
                    (25, 10, 'PERIODIC_GRANT', 1, 23, 201);",
            max = i64::MAX,
            min = i64::MIN,
        ))
        .await;
    assert!(matches!(
        CreditAccountRepository::rebuild_projection(database.runtime().as_ref(), 10).await,
        Err(CreditAccountRepositoryError::Amount(
            CreditAmountError::ArithmeticOverflow
        ))
    ));
    let account = CreditAccountRepository::load(database.runtime().as_ref(), 10)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.projection.revision, 0);
    assert_eq!(account.projection.available_amount_picos, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn sqlite_fifty_concurrent_adjustments_and_settlement_replays_have_no_lost_update() {
    let database = TestDatabase::new_sqlite(
        "credit-concurrency.sqlite",
        64,
        DatabaseIoConfig {
            operation_deadline_seconds: 60,
            sqlite_busy_timeout_seconds: 30,
            ..DatabaseIoConfig::default()
        },
    )
    .await;
    insert_api_key(&database, 1).await;
    create_account(&database, 10, 1, AccountCurrency::Cny, 100_000_000).await;
    let runtime = database.runtime();
    let adjustments = (1_u128..=50)
        .map(|operation_id| {
            let runtime = Arc::clone(&runtime);
            tokio::spawn(async move {
                CreditAccountRepository::adjust(
                    runtime.as_ref(),
                    adjustment(10, operation_id, CreditAdjustmentOperation::Add, 1, 200),
                )
                .await
            })
        })
        .collect::<Vec<_>>();
    for result in join_all(adjustments).await {
        assert!(result.unwrap().unwrap().created);
    }
    let after_adjustments = CreditAccountRepository::load(runtime.as_ref(), 10)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_adjustments.projection.revision, 51);
    assert_eq!(
        after_adjustments.projection.available_amount_picos,
        150_000_000
    );

    insert_settlement_sources(&database, 61, 62, 10_000_000, "RATED", 63, 64).await;
    let settlement = settled_input(61, 62, 10, 64, 10_000_000, 5_000_000, 300);
    let settlements = (0..50)
        .map(|_| {
            let runtime = Arc::clone(&runtime);
            let settlement = settlement.clone();
            tokio::spawn(async move {
                CreditAccountRepository::settle(runtime.as_ref(), settlement).await
            })
        })
        .collect::<Vec<_>>();
    let mut created = 0;
    let mut settlement_ids = std::collections::BTreeSet::new();
    for result in join_all(settlements).await {
        let result = result.unwrap().unwrap();
        created += usize::from(result.created);
        settlement_ids.insert(result.settlement.id);
    }
    assert_eq!(created, 1);
    assert_eq!(settlement_ids.len(), 1);
    let final_account = CreditAccountRepository::load(runtime.as_ref(), 10)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(final_account.projection.revision, 52);
    assert_eq!(final_account.projection.available_amount_picos, 145_000_000);
    assert_eq!(final_account.projection.consumed_amount_picos, 5_000_000);
    assert!(
        CreditAccountRepository::audit_projection(runtime.as_ref(), 10)
            .await
            .unwrap()
            .consistent
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_failpoints_and_append_only_guards_preserve_the_ledger() {
    let database = sqlite_database("credit-rollback.sqlite", 8).await;
    insert_api_key(&database, 1).await;
    create_account(&database, 10, 1, AccountCurrency::Usd, 0).await;
    let failed = CreditAccountRepository::adjust_with_failpoint(
        database.runtime().as_ref(),
        adjustment(10, 1, CreditAdjustmentOperation::Add, 1, 200),
        CreditRepositoryFailpoint::AfterTransactionInsert,
    )
    .await;
    assert!(matches!(
        failed,
        Err(CreditAccountRepositoryError::InjectedFailure)
    ));
    let account = CreditAccountRepository::load(database.runtime().as_ref(), 10)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.projection.revision, 0);
    assert!(
        CreditAccountRepository::list_transactions(database.runtime().as_ref(), 10, None, 50,)
            .await
            .unwrap()
            .items
            .is_empty()
    );

    let created = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(10, 1, CreditAdjustmentOperation::Add, 1, 200),
    )
    .await
    .unwrap();
    let transaction_id = created.transaction.unwrap().id;
    assert!(
        execute_startup(
            &database,
            &format!("UPDATE credit_transaction SET amount_picos = 2 WHERE id = {transaction_id}"),
        )
        .is_err()
    );
    assert!(
        execute_startup(
            &database,
            &format!("DELETE FROM credit_transaction WHERE id = {transaction_id}"),
        )
        .is_err()
    );
    assert!(
        execute_startup(
            &database,
            "UPDATE credit_operation_receipt SET reason = 'changed'",
        )
        .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires dedicated PostgreSQL 17 database; executed by Task 21"]
async fn postgres17_credit_repository_parity_boundary() {
    let database_url = std::env::var("CYDER_R76_POSTGRES_MIGRATION_TEST_URL").expect(
        "CYDER_R76_POSTGRES_MIGRATION_TEST_URL must target the dedicated PG17 test database",
    );
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r76_migration_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    insert_api_key(&database, 1).await;
    create_account(&database, 10, 1, AccountCurrency::Usd, 1_000_000).await;
    let adjusted = CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        adjustment(10, 1, CreditAdjustmentOperation::Deduct, 2, 200),
    )
    .await
    .unwrap();
    assert_eq!(adjusted.projection.available_amount_picos, -1_000_000);
    assert!(
        CreditAccountRepository::audit_projection(database.runtime().as_ref(), 10)
            .await
            .unwrap()
            .consistent
    );
}
