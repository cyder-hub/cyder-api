#[path = "fixtures/user_login_baseline/mod.rs"]
mod fixture;

use std::time::Duration;

use cyder_database::{
    CandidateFailure, TestDatabase,
    api_key::ApiKeyIssuance,
    startup::StartupDatabaseConnection,
    user::{CreateUserKeyInput, UserKeyRepository, UserRepositoryError},
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
    user_key_policy::{UserKeyPolicyRepository, UserKeyPolicyRepositoryError},
};
use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};

const NOW: i64 = 1_800_000_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";
const EPOCH: &str = "018fa7d8-6a00-7c9a-8f7e-111111111111";

async fn install(database: &TestDatabase) -> i64 {
    fixture::install_current_upgrade_source(database, fixture::Case::retained()).await;
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW, CandidateFailure::None)
            .unwrap()
    );
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    UserAuthRepository::create_user(
        database.runtime().as_ref(),
        CreateAuthenticatedUserInput {
            username: "policy_user".into(),
            nickname: "Policy User".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: VERIFIER.into(),
            credential_epoch: EPOCH.into(),
            now_ms: NOW,
        },
    )
    .await
    .unwrap()
    .user_id
}

async fn issue(
    database: &TestDatabase,
    user_id: i64,
    index: i64,
) -> Result<i64, UserRepositoryError> {
    let id = database.runtime().id_generator().generate_id();
    let secret = format!("cyder-policy-test-{index}-{id}");
    let key = UserKeyRepository::issue(
        database.runtime().as_ref(),
        CreateUserKeyInput {
            user_id,
            name: format!("policy-key-{index}"),
            description: None,
            is_enabled: index % 2 == 0,
            expires_at: if index % 2 == 0 { None } else { Some(NOW - 1) },
            created_at: NOW,
        },
        &ApiKeyIssuance::new(id, &secret, None),
    )
    .await?;
    Ok(key.id)
}

async fn assert_capacity_and_cas(database: &TestDatabase) {
    let user_id = install(database).await;
    let repo = database.runtime();
    let initial = UserKeyPolicyRepository::get(repo.as_ref()).await.unwrap();
    assert_eq!(initial.max_keys_per_user(), 5);
    assert_eq!(initial.revision(), 0);
    assert!(matches!(
        UserKeyPolicyRepository::update(repo.as_ref(), 0, 0, NOW).await,
        Err(UserKeyPolicyRepositoryError::Invalid(_))
    ));

    let mut keys = Vec::new();
    for index in 0..5 {
        keys.push(issue(database, user_id, index).await.unwrap());
    }
    assert!(matches!(
        issue(database, user_id, 6).await,
        Err(UserRepositoryError::KeyLimitExceeded {
            active_key_roots: 5,
            max_keys_per_user: 5
        })
    ));
    let original = UserKeyRepository::get_for_user(repo.as_ref(), user_id, keys[0])
        .await
        .unwrap();
    let replacement_id = repo.id_generator().generate_id();
    UserKeyRepository::rotate_credential_for_user(
        repo.as_ref(),
        user_id,
        keys[0],
        original.revision,
        &ApiKeyIssuance::new(replacement_id, "cyder-policy-replacement-1", None),
        NOW + 1,
    )
    .await
    .unwrap();
    assert_eq!(
        UserKeyRepository::list_for_user(repo.as_ref(), user_id, 100, 0)
            .await
            .unwrap()
            .total,
        5
    );

    let reduced = UserKeyPolicyRepository::update(repo.as_ref(), 0, 4, NOW + 2)
        .await
        .unwrap();
    assert_eq!(reduced.revision(), 1);
    assert!(matches!(
        UserKeyPolicyRepository::update(repo.as_ref(), 0, 6, NOW + 3).await,
        Err(UserKeyPolicyRepositoryError::RevisionConflict)
    ));
    let current = UserKeyRepository::get_for_user(repo.as_ref(), user_id, keys[0])
        .await
        .unwrap();
    assert!(matches!(
        UserKeyRepository::rotate_credential_for_user(
            repo.as_ref(),
            user_id,
            keys[0],
            current.revision,
            &ApiKeyIssuance::new(
                repo.id_generator().generate_id(),
                "cyder-policy-replacement-2",
                None
            ),
            NOW + 3,
        )
        .await,
        Err(UserRepositoryError::KeyLimitExceeded {
            active_key_roots: 5,
            max_keys_per_user: 4
        })
    ));
    let second = UserKeyRepository::get_for_user(repo.as_ref(), user_id, keys[1])
        .await
        .unwrap();
    UserKeyRepository::revoke(repo.as_ref(), keys[1], second.revision, NOW + 4)
        .await
        .unwrap();
    assert_eq!(
        UserKeyRepository::list_for_user(repo.as_ref(), user_id, 100, 0)
            .await
            .unwrap()
            .total,
        4
    );
    let current = UserKeyRepository::get_for_user(repo.as_ref(), user_id, keys[0])
        .await
        .unwrap();
    UserKeyRepository::rotate_credential_for_user(
        repo.as_ref(),
        user_id,
        keys[0],
        current.revision,
        &ApiKeyIssuance::new(
            repo.id_generator().generate_id(),
            "cyder-policy-replacement-3",
            None,
        ),
        NOW + 5,
    )
    .await
    .unwrap();
    assert!(matches!(
        issue(database, user_id, 7).await,
        Err(UserRepositoryError::KeyLimitExceeded { .. })
    ));
    let third = UserKeyRepository::get_for_user(repo.as_ref(), user_id, keys[2])
        .await
        .unwrap();
    UserKeyRepository::revoke(repo.as_ref(), keys[2], third.revision, NOW + 6)
        .await
        .unwrap();
    issue(database, user_id, 8).await.unwrap();
    assert_eq!(
        UserKeyRepository::list_for_user(repo.as_ref(), user_id, 100, 0)
            .await
            .unwrap()
            .total,
        4
    );
    repo.close_and_drain().await;
}

async fn assert_concurrent_issue_and_policy_change(database: &TestDatabase) {
    let user_id = install(database).await;
    let runtime = database.runtime();
    for index in 0..4 {
        issue(database, user_id, index).await.unwrap();
    }
    let (first, second) = tokio::join!(issue(database, user_id, 10), issue(database, user_id, 11),);
    assert_eq!(u8::from(first.is_ok()) + u8::from(second.is_ok()), 1);
    assert_eq!(
        UserKeyRepository::list_for_user(database.runtime().as_ref(), user_id, 100, 0)
            .await
            .unwrap()
            .total,
        5
    );
    let policy = UserKeyPolicyRepository::get(runtime.as_ref())
        .await
        .unwrap();
    let (lowered, attempted) = tokio::join!(
        UserKeyPolicyRepository::update(runtime.as_ref(), policy.revision(), 4, NOW + 1),
        issue(database, user_id, 12),
    );
    assert!(lowered.is_ok());
    assert!(attempted.is_err());
    assert_eq!(
        UserKeyRepository::list_for_user(database.runtime().as_ref(), user_id, 100, 0)
            .await
            .unwrap()
            .total,
        5
    );
    database.runtime().close_and_drain().await;
}

async fn assert_replace_revoke_race(database: &TestDatabase) {
    let user_id = install(database).await;
    let key_id = issue(database, user_id, 1).await.unwrap();
    let runtime = database.runtime();
    let key = UserKeyRepository::get_for_user(runtime.as_ref(), user_id, key_id)
        .await
        .unwrap();
    let replacement = ApiKeyIssuance::new(
        runtime.id_generator().generate_id(),
        "cyder-policy-racing-replacement",
        None,
    );
    let (rotated, revoked) = tokio::join!(
        UserKeyRepository::rotate_credential_for_user(
            runtime.as_ref(),
            user_id,
            key_id,
            key.revision,
            &replacement,
            NOW + 1,
        ),
        UserKeyRepository::revoke(runtime.as_ref(), key_id, key.revision, NOW + 1),
    );
    assert_eq!(u8::from(rotated.is_ok()) + u8::from(revoked.is_ok()), 1);
    let active = UserKeyRepository::list_for_user(runtime.as_ref(), user_id, 100, 0)
        .await
        .unwrap()
        .total;
    assert_eq!(active, if rotated.is_ok() { 1 } else { 0 });
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn sqlite_capacity_and_cas() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-key-policy-capacity.sqlite").await;
    assert_capacity_and_cas(&database).await;
}

#[tokio::test]
async fn sqlite_concurrent_issue_and_policy_change() {
    let database = TestDatabase::new_sqlite_source16_default("user-key-policy-race.sqlite").await;
    assert_concurrent_issue_and_policy_change(&database).await;
}

#[tokio::test]
async fn sqlite_replace_and_revoke_commit_in_one_order() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-key-policy-replace-revoke.sqlite").await;
    assert_replace_revoke_race(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_capacity_and_cas() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_capacity_and_cas(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_concurrent_issue_and_policy_change() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_concurrent_issue_and_policy_change(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_replace_and_revoke_commit_in_one_order() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_replace_revoke_race(&database).await;
}
