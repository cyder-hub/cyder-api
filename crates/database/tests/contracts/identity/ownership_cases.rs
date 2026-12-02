use crate::support::rows;
use cyder_database::{
    StoredSecretEnvelope, TestDatabase,
    api_key::{ApiKeyIssuance, ApiKeyRepository},
    user::{
        CreateUserKeyInput, UserKeyRepository, UserRepository, UserRepositoryError, UserSearch,
    },
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository, UserAuthRepositoryError},
};
use cyder_domain::{
    api_key::hash_api_key,
    credit::{AccountCurrency, ManagerAmountMicros},
    user::UserUpdateDraft,
};
async fn assert_create_and_update(database: &TestDatabase) {
    let input = || CreateAuthenticatedUserInput {
        username: "operator_1".to_owned(),
        nickname: "First operator".to_owned(),
        currency: AccountCurrency::Usd,
        opening_balance: ManagerAmountMicros::try_new(7).unwrap(),
        now_ms: 1_700_000_000_000,
        password_verifier: "$argon2id$synthetic-owner-verifier".into(),
        credential_epoch: uuid::Uuid::new_v4().to_string(),
    };
    let identity = UserAuthRepository::create_user(database.runtime().as_ref(), input())
        .await
        .unwrap();
    let created = UserRepository::get(database, identity.user_id)
        .await
        .unwrap();
    assert_eq!(created.wallet.amounts().available(), 7_000_000);
    assert_eq!(created.wallet.revision(), 1);
    assert_eq!(created.user.revision(), 0);
    assert_eq!(created.user.state().username, "operator_1");
    assert_eq!(created.user.id(), created.wallet.user_id());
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
        UserAuthRepository::create_user(database.runtime().as_ref(), input()).await,
        Err(UserAuthRepositoryError::UsernameConflict)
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
            .wallet
            .user_id(),
        created.wallet.user_id()
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account"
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
            "a".repeat(64),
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
    assert_eq!(first.user_id, id);
    assert_eq!(second.user_id, id);
    assert_eq!(
        ApiKeyRepository::secret_tuple_for_test(database.runtime().as_ref(), first.id)
            .await
            .unwrap(),
        (Some(vec![1, 2, 3]), Some(vec![4; 24]), Some("a".repeat(64)))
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
            .user_id,
        created.user.id()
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
        "SELECT CAST(available_amount_picos AS TEXT) AS value FROM credit_account",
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
            "SELECT CAST(available_amount_picos AS TEXT) AS value FROM credit_account"
        ),
        wallet_before
    );
    let still_owned = UserRepository::get(database.runtime().as_ref(), id)
        .await
        .unwrap();
    assert_eq!(still_owned.wallet.user_id(), id);
    assert_eq!(still_owned.wallet.currency(), AccountCurrency::Usd);
    let race = || CreateAuthenticatedUserInput {
        username: "race".to_owned(),
        nickname: "Race winner".to_owned(),
        opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
        ..input()
    };
    let runtime = database.runtime();
    let (left, right) = tokio::join!(
        UserAuthRepository::create_user(runtime.as_ref(), race()),
        UserAuthRepository::create_user(runtime.as_ref(), race())
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    assert!(
        matches!(left, Err(UserAuthRepositoryError::UsernameConflict))
            || matches!(right, Err(UserAuthRepositoryError::UsernameConflict))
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
    let mut resource = crate::bootstrap::Fixture::new(false);
    let database = resource.repository().await;
    assert_create_and_update(&database).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_user_and_account_are_atomic_and_cas_update_preserves_account() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    let database = resource.repository().await;
    assert_create_and_update(&database).await;
}
