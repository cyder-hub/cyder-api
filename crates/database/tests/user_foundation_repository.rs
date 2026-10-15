#[path = "fixtures/user_foundation_baseline/mod.rs"]
mod baseline;
#[path = "fixtures/accounting_transition/mod.rs"]
#[allow(dead_code)]
mod older_source;
#[path = "fixtures/user_foundation_transition/mod.rs"]
mod transition;

use baseline::accounting::snapshot::rows;
use cyder_database::{
    StoredSecretEnvelope, TestDatabase,
    api_key::{ApiKeyIssuance, ApiKeyRepository},
    credit_account::CreditAccountRepository,
    user::{
        CreateUserInput, CreateUserKeyInput, UserKeyRepository, UserRepository,
        UserRepositoryError, UserSearch, UserWalletAdjustmentInput, UserWalletRepository,
    },
};
use cyder_domain::{
    api_key::hash_api_key,
    credit::{AccountCurrency, CreditAdjustmentOperation, ManagerAmountMicros},
    user::UserUpdateDraft,
};
use uuid::Uuid;

async fn upgrade_current(database: &TestDatabase) {
    // This current-repository fixture has a valid synthetic credential before
    // crossing the frozen User-login boundary; the source17 baseline is intact.
    database.execute_batch("UPDATE manager_credential SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture',credential_epoch='00000000-0000-4000-8000-000000000001'").await.unwrap();
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
        database.database_url(), std::time::Duration::from_secs(5), database.runtime().id_generator().as_ref(), AccountCurrency::Usd,
    ).expect("owned current-repository fixture should upgrade successfully"));
}

async fn assert_user_wallet_adjustments(database: &TestDatabase) {
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    let first = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "wallet_owner".into(),
            nickname: "Wallet Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(7).unwrap(),
            created_at: 1_700_000_000_000,
        },
    )
    .await
    .unwrap();
    let second = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "other_wallet".into(),
            nickname: "Other Wallet".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: 1_700_000_000_000,
        },
    )
    .await
    .unwrap();
    let add = UserWalletAdjustmentInput {
        user_id: first.user.id(),
        operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040711").unwrap(),
        operation: CreditAdjustmentOperation::Add,
        amount: ManagerAmountMicros::try_new(3).unwrap(),
        reason: "first add".into(),
        created_at: 1_700_000_000_001,
    };
    let result = UserWalletRepository::adjust(database, add.clone())
        .await
        .unwrap();
    assert!(result.created);
    assert_eq!(result.receipt.resulting_available_amount_picos, 10_000_000);
    assert!(
        !UserWalletRepository::adjust(database, add.clone())
            .await
            .unwrap()
            .created
    );
    assert!(matches!(
        UserWalletRepository::adjust(
            database,
            UserWalletAdjustmentInput {
                user_id: second.user.id(),
                ..add.clone()
            }
        )
        .await,
        Err(UserRepositoryError::AdjustmentConflict)
    ));
    assert!(matches!(
        UserWalletRepository::adjust(
            database,
            UserWalletAdjustmentInput {
                amount: ManagerAmountMicros::try_new(4).unwrap(),
                ..add
            }
        )
        .await,
        Err(UserRepositoryError::AdjustmentConflict)
    ));
    let deduct = UserWalletRepository::adjust(
        database,
        UserWalletAdjustmentInput {
            user_id: first.user.id(),
            operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040712").unwrap(),
            operation: CreditAdjustmentOperation::Deduct,
            amount: ManagerAmountMicros::try_new(12).unwrap(),
            reason: "can go negative".into(),
            created_at: 1_700_000_000_002,
        },
    )
    .await
    .unwrap();
    assert_eq!(deduct.receipt.resulting_available_amount_picos, -2_000_000);
    let set = UserWalletRepository::adjust(
        database,
        UserWalletAdjustmentInput {
            user_id: first.user.id(),
            operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040713").unwrap(),
            operation: CreditAdjustmentOperation::SetTo,
            amount: ManagerAmountMicros::try_new(0).unwrap(),
            reason: "set zero".into(),
            created_at: 1_700_000_000_003,
        },
    )
    .await
    .unwrap();
    assert_eq!(set.receipt.resulting_available_amount_picos, 0);
    let no_delta = UserWalletRepository::adjust(
        database,
        UserWalletAdjustmentInput {
            user_id: first.user.id(),
            operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040714").unwrap(),
            operation: CreditAdjustmentOperation::SetTo,
            amount: ManagerAmountMicros::try_new(0).unwrap(),
            reason: "already zero".into(),
            created_at: 1_700_000_000_004,
        },
    )
    .await
    .unwrap();
    assert_eq!(no_delta.receipt.applied_delta_picos, 0);
    assert_eq!(
        UserRepository::get(database, first.user.id())
            .await
            .unwrap()
            .balance_revision,
        4
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        ["4"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_adjustment_receipt"
        ),
        ["4"]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_user_wallet_adjustment_is_idempotent_and_owned() {
    let database = TestDatabase::new_sqlite_default("user_foundation_wallet_adjust.sqlite").await;
    assert_user_wallet_adjustments(&database).await;
}

#[tokio::test]
async fn sqlite_user_wallet_adjustments_serialize_concurrent_writers() {
    let database =
        TestDatabase::new_sqlite_default("user_foundation_wallet_concurrent.sqlite").await;
    assert!(transition::apply(&database, false).unwrap());
    upgrade_current(&database).await;
    let created_at = 1_700_000_000_000;
    let user = UserRepository::create_with_account(
        &database,
        CreateUserInput {
            username: "concurrent_wallet_owner".into(),
            nickname: "Concurrent Wallet Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at,
        },
    )
    .await
    .unwrap();
    for turn in 0..20_u128 {
        let adjustment = |worker: u128| UserWalletAdjustmentInput {
            user_id: user.user.id(),
            operation_id: Uuid::from_u128(0x018f4f52b6a17b5db5a1010203041000 + turn * 2 + worker),
            operation: CreditAdjustmentOperation::Add,
            amount: ManagerAmountMicros::try_new(1).unwrap(),
            reason: "concurrent add".into(),
            created_at: created_at + 1 + turn as i64,
        };
        let (first, second) = tokio::join!(
            UserWalletRepository::adjust(&database, adjustment(0)),
            UserWalletRepository::adjust(&database, adjustment(1)),
        );
        assert!(first.unwrap().created, "first writer failed on turn {turn}");
        assert!(
            second.unwrap().created,
            "second writer failed on turn {turn}"
        );
    }
    let wallet = UserRepository::get(&database, user.user.id())
        .await
        .unwrap();
    assert_eq!(wallet.available_amount_picos, 40_000_000);
    assert_eq!(wallet.balance_revision, 40);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_user_wallet_adjustment_is_idempotent_and_owned() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_user_wallet_adjustments(&database).await;
}

async fn assert_create_and_update(database: &TestDatabase) {
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    transition::install_current_key_policy_for_test(database, 100).await;
    let input = CreateUserInput {
        username: "operator_1".to_owned(),
        nickname: "First operator".to_owned(),
        currency: AccountCurrency::Usd,
        opening_balance: ManagerAmountMicros::try_new(7).unwrap(),
        created_at: 1_700_000_000_000,
    };
    let created = UserRepository::create_with_account(database.runtime().as_ref(), input.clone())
        .await
        .unwrap();
    assert_eq!(created.available_amount_picos, 7_000_000);
    assert_eq!(created.balance_revision, 1);
    assert_eq!(created.account_revision, 0);
    assert_eq!(created.user.state().username, "operator_1");
    assert_ne!(created.user.state().id, created.account_id);
    assert_eq!(
        UserRepository::get(database.runtime().as_ref(), created.user.state().id)
            .await
            .unwrap(),
        created
    );
    assert_eq!(
        rows(database, "SELECT kind AS value FROM credit_transaction"),
        ["OPENING_GRANT"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account"
        ),
        ["1"]
    );
    assert!(matches!(
        UserRepository::create_with_account(database.runtime().as_ref(), input.clone()).await,
        Err(UserRepositoryError::UsernameConflict)
    ));
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        ["1"]
    );

    let id = created.user.state().id;
    let disabled = UserRepository::update(
        database.runtime().as_ref(),
        id,
        0,
        1_700_000_000_001,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "Changed".to_owned(),
            is_enabled: false,
            rate_limit_rpm: Some(5),
            max_concurrent_requests: Some(2),
        },
    )
    .await
    .unwrap();
    assert!(!disabled.reenabled);
    assert!(!disabled.user.state().is_enabled);
    assert_eq!(disabled.user.state().revision, 1);
    assert!(matches!(
        UserRepository::update(
            database.runtime().as_ref(),
            id,
            0,
            1_700_000_000_002,
            UserUpdateDraft {
                expected_policy_revision: 1,
                nickname: "Stale".to_owned(),
                is_enabled: true,
                rate_limit_rpm: None,
                max_concurrent_requests: None
            }
        )
        .await,
        Err(UserRepositoryError::RevisionConflict)
    ));
    let enabled = UserRepository::update(
        database.runtime().as_ref(),
        id,
        1,
        1_700_000_000_003,
        UserUpdateDraft {
            expected_policy_revision: disabled.admission_policy.revision(),
            nickname: "Changed".to_owned(),
            is_enabled: true,
            rate_limit_rpm: Some(5),
            max_concurrent_requests: Some(2),
        },
    )
    .await
    .unwrap();
    assert!(enabled.reenabled);
    assert!(enabled.user.state().is_enabled);
    assert_eq!(
        UserRepository::get(database.runtime().as_ref(), id)
            .await
            .unwrap()
            .account_id,
        created.account_id
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account WHERE status='OPEN'"
        ),
        ["1"]
    );

    let issue = |name: &str, created_at: i64| CreateUserKeyInput {
        user_id: id,
        name: name.to_owned(),
        description: None,
        is_enabled: true,
        expires_at: None,
        created_at,
    };
    let first_secret = "cyder-alpha-long-secret-1111";
    let second_secret = "cyder-alpha-long-secret-2222";
    let first_issuance = ApiKeyIssuance::new(
        database.runtime().id_generator().generate_id(),
        first_secret,
        Some(StoredSecretEnvelope::new(
            vec![1, 2, 3],
            vec![4; 24],
            1,
            "fixture-key".to_owned(),
        )),
    );
    let second_issuance = ApiKeyIssuance::new(
        database.runtime().id_generator().generate_id(),
        second_secret,
        None,
    );
    let first = UserKeyRepository::issue(
        database.runtime().as_ref(),
        issue("first", 1_700_000_000_004),
        &first_issuance,
    )
    .await
    .unwrap();
    let second = UserKeyRepository::issue(
        database.runtime().as_ref(),
        issue("second", 1_700_000_000_004),
        &second_issuance,
    )
    .await
    .unwrap();
    assert_eq!(first.account_id, created.account_id);
    assert_eq!(second.account_id, created.account_id);
    assert_eq!(first.user_id, id);
    assert_eq!(second.user_id, id);
    assert_eq!(
        ApiKeyRepository::secret_tuple_for_test(database.runtime().as_ref(), first.id)
            .await
            .unwrap(),
        (
            Some(vec![1, 2, 3]),
            Some(vec![4; 24]),
            Some(1),
            Some("fixture-key".to_owned())
        )
    );
    let duplicate_issuance = ApiKeyIssuance::new(
        database.runtime().id_generator().generate_id(),
        first_secret,
        None,
    );
    assert!(matches!(
        UserKeyRepository::issue(
            database.runtime().as_ref(),
            issue("duplicate-hash", 1_700_000_000_004),
            &duplicate_issuance
        )
        .await,
        Err(UserRepositoryError::KeyConflict)
    ));
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key"
        ),
        ["2"]
    );
    assert_eq!(
        UserKeyRepository::get_by_hash(database.runtime().as_ref(), &hash_api_key(first_secret))
            .await
            .unwrap(),
        Some(first.clone())
    );
    assert_eq!(
        ApiKeyRepository::get_by_hash(database.runtime().as_ref(), &hash_api_key(second_secret))
            .await
            .unwrap()
            .unwrap()
            .id,
        second.id
    );
    let matches = UserRepository::search(
        database.runtime().as_ref(),
        UserSearch {
            key_mask: Some("cyder-alpha".to_owned()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(matches.total, 1, "multiple Keys must yield one User");
    assert_eq!(matches.users.len(), 1);
    let suffix = UserRepository::search(
        database.runtime().as_ref(),
        UserSearch {
            key_mask: Some("2222".to_owned()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(suffix.total, 1);
    let wildcard = UserRepository::search(
        database.runtime().as_ref(),
        UserSearch {
            key_mask: Some("%".to_owned()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(wildcard.total, 0, "search wildcards must be literal");
    let rotated_secret = cyder_database::api_key::generate_api_key_secret();
    let rotated_at = 1_700_000_000_004;
    let rotated = UserKeyRepository::rotate_credential_for_user(
        database.runtime().as_ref(),
        id,
        second.id,
        second.revision,
        &ApiKeyIssuance::new(
            database.runtime().id_generator().generate_id(),
            &rotated_secret,
            None,
        ),
        rotated_at,
    )
    .await
    .unwrap();
    assert_eq!(rotated.revision, 1);
    assert!(
        UserKeyRepository::get_by_hash(database.runtime().as_ref(), &hash_api_key(second_secret))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        UserKeyRepository::get_by_hash(database.runtime().as_ref(), &hash_api_key(&rotated_secret))
            .await
            .unwrap()
            .unwrap()
            .account_id,
        created.account_id
    );
    assert_eq!(
        UserRepository::search(
            database.runtime().as_ref(),
            UserSearch {
                key_mask: Some("2222".to_owned()),
                limit: 10,
                ..Default::default()
            }
        )
        .await
        .unwrap()
        .total,
        1,
        "rotation keeps searchable historical metadata"
    );
    let wallet_before = rows(
        database,
        "SELECT CAST(available_amount_picos AS TEXT) AS value FROM credit_balance_projection",
    );
    UserKeyRepository::revoke(database.runtime().as_ref(), first.id, 0, 1_700_000_000_005)
        .await
        .unwrap();
    assert!(matches!(
        UserKeyRepository::revoke(database.runtime().as_ref(), second.id, 2, rotated_at + 1).await,
        Err(UserRepositoryError::RevisionConflict)
    ));
    assert!(
        UserKeyRepository::get_by_hash(database.runtime().as_ref(), &hash_api_key(&rotated_secret))
            .await
            .unwrap()
            .is_some()
    );
    UserKeyRepository::revoke(database.runtime().as_ref(), second.id, 1, rotated_at + 1)
        .await
        .unwrap();
    assert!(
        UserKeyRepository::get_by_hash(database.runtime().as_ref(), &hash_api_key(first_secret))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(available_amount_picos AS TEXT) AS value FROM credit_balance_projection"
        ),
        wallet_before
    );
    assert_eq!(
        UserRepository::get(database.runtime().as_ref(), id)
            .await
            .unwrap()
            .account_status,
        cyder_domain::enums::CreditAccountStatus::Open
    );
    let race = CreateUserInput {
        username: "race".to_owned(),
        nickname: "Race winner".to_owned(),
        opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
        ..input
    };
    let runtime = database.runtime();
    let (left, right) = tokio::join!(
        UserRepository::create_with_account(runtime.as_ref(), race.clone()),
        UserRepository::create_with_account(runtime.as_ref(), race)
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    assert!(
        matches!(left, Err(UserRepositoryError::UsernameConflict))
            || matches!(right, Err(UserRepositoryError::UsernameConflict))
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users"
        ),
        ["2"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account"
        ),
        ["2"]
    );
    let second_page = UserRepository::search(
        database.runtime().as_ref(),
        UserSearch {
            limit: 1,
            offset: 1,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(second_page.total, 2);
    assert_eq!(second_page.users[0].user.state().username, "race");
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_user_and_account_are_atomic_and_cas_update_preserves_account() {
    let database = TestDatabase::new_sqlite_default("user_foundation_repository.sqlite").await;
    assert_create_and_update(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_user_and_account_are_atomic_and_cas_update_preserves_account() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_create_and_update(&database).await;
}

async fn assert_legacy_key_auth(database: &TestDatabase) {
    baseline::seed(database).await;
    let provider_credentials_before = rows(
        database,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM provider_credential",
    );
    let manager_credentials_before = rows(
        database,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM manager_credential",
    );
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    transition::install_current_key_policy_for_test(database, 100).await;
    let old_hash = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let old_key = ApiKeyRepository::get_by_hash(database.runtime().as_ref(), old_hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old_key.id, 90);
    let mapped = UserKeyRepository::get_by_hash(database.runtime().as_ref(), old_hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(mapped.id, 90);
    assert_eq!(mapped.username, "chen");
    assert_eq!(mapped.account_id, 91);
    assert!(mapped.user_enabled);
    let child_secret = "cyder-child-credential-9999";
    let issuance = ApiKeyIssuance::new(
        database.runtime().id_generator().generate_id(),
        child_secret,
        None,
    );
    let child = UserKeyRepository::issue(
        database.runtime().as_ref(),
        CreateUserKeyInput {
            user_id: mapped.user_id,
            name: "child".to_owned(),
            description: Some("same wallet".to_owned()),
            is_enabled: true,
            expires_at: None,
            created_at: 1_700_000_000_004,
        },
        &issuance,
    )
    .await
    .unwrap();
    assert_eq!(child.account_id, mapped.account_id);
    let listed =
        UserKeyRepository::list_for_user(database.runtime().as_ref(), mapped.user_id, 10, 0)
            .await
            .unwrap();
    assert!(listed.keys.iter().any(|key| key.id == child.id));
    assert_eq!(
        UserKeyRepository::get_for_user(database.runtime().as_ref(), mapped.user_id, child.id)
            .await
            .unwrap()
            .id,
        child.id
    );
    assert!(
        UserKeyRepository::get_for_user(database.runtime().as_ref(), mapped.user_id + 1, child.id)
            .await
            .is_err()
    );
    assert!(
        cyder_database::user_group::UserGroupRepository::membership(
            database.runtime().as_ref(),
            child.user_id
        )
        .await
        .unwrap()
        .group_ids
        .is_empty(),
        "new User has no model grant without group membership"
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key WHERE user_id IS NULL"
        ),
        ["0"],
        "current credentials inherit model access from their User's groups",
    );
    assert_eq!(
        UserKeyRepository::get_by_hash(database.runtime().as_ref(), &hash_api_key(child_secret))
            .await
            .unwrap()
            .unwrap()
            .user_id,
        mapped.user_id
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM provider_credential"
        ),
        provider_credentials_before
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users WHERE password_verifier IS NOT NULL"
        ),
        manager_credentials_before
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_migrated_key_verifier_still_resolves_with_its_user_account() {
    let database = TestDatabase::new_sqlite_default("user_foundation_old_auth.sqlite").await;
    assert_legacy_key_auth(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_migrated_key_verifier_still_resolves_with_its_user_account() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_legacy_key_auth(&database).await;
}

async fn assert_user_projection_audit_and_rebuild(database: &TestDatabase) {
    baseline::seed(database).await;
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    let user = UserRepository::create_with_account(
        database.runtime().as_ref(),
        CreateUserInput {
            username: "projection_owner".into(),
            nickname: "Projection Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(7).unwrap(),
            created_at: 1_700_000_000_000,
        },
    )
    .await
    .unwrap();
    let by_account =
        UserRepository::get_by_account_id(database.runtime().as_ref(), user.account_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(by_account.user.id(), user.user.id());
    assert!(
        UserRepository::list_account_snapshots_after(
            database.runtime().as_ref(),
            Some(user.account_id - 1),
            10
        )
        .await
        .unwrap()
        .iter()
        .any(|account| account.account_id == user.account_id)
    );
    UserWalletRepository::adjust(
        database.runtime().as_ref(),
        UserWalletAdjustmentInput {
            user_id: user.user.id(),
            operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040713").unwrap(),
            operation: CreditAdjustmentOperation::Add,
            amount: ManagerAmountMicros::try_new(3).unwrap(),
            reason: "projection audit".into(),
            created_at: 1_700_000_000_001,
        },
    )
    .await
    .unwrap();
    let before = CreditAccountRepository::audit_user_projection(
        database.runtime().as_ref(),
        user.account_id,
    )
    .await
    .unwrap();
    assert!(before.consistent);
    assert_eq!(before.expected.available_amount_picos, 10_000_000);
    database.execute_batch(format!(
        "UPDATE credit_balance_projection SET available_amount_picos=available_amount_picos+1 WHERE credit_account_id={}",
        user.account_id,
    )).await.unwrap();
    let tampered = CreditAccountRepository::audit_user_projection(
        database.runtime().as_ref(),
        user.account_id,
    )
    .await
    .unwrap();
    assert!(!tampered.consistent);
    let repair = CreditAccountRepository::rebuild_user_projection(
        database.runtime().as_ref(),
        user.account_id,
    )
    .await
    .unwrap();
    assert!(!repair.consistent);
    let after = CreditAccountRepository::audit_user_projection(
        database.runtime().as_ref(),
        user.account_id,
    )
    .await
    .unwrap();
    assert!(after.consistent);
    assert_eq!(after.stored.available_amount_picos, 10_000_000);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_user_projection_audit_and_rebuild_preserve_ledger() {
    let database = TestDatabase::new_sqlite_default("user_projection_rebuild.sqlite").await;
    assert_user_projection_audit_and_rebuild(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_user_projection_audit_and_rebuild_preserve_ledger() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_user_projection_audit_and_rebuild(&database).await;
}
