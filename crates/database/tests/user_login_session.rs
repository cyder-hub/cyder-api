#[path = "fixtures/user_login_baseline/mod.rs"]
mod fixture;

use cyder_database::{
    CandidateFailure, TestDatabase,
    startup::StartupDatabaseConnection,
    user_auth::{
        CreateAuthenticatedUserInput, NewUserSession, RecoveryFailurePoint, RefreshRotation,
        UserAuthRepository, UserRecoveryRepository, UserSessionRepository,
    },
};
use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
use std::time::Duration;

use fixture::foundation::accounting::snapshot::rows;

const EPOCH: &str = "018fa7d8-6a00-7c9a-8f7e-111111111111";
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";
const NOW: i64 = 1_800_000_000_000;

fn user_input(name: &str) -> CreateAuthenticatedUserInput {
    CreateAuthenticatedUserInput {
        username: name.into(),
        nickname: name.into(),
        currency: AccountCurrency::Usd,
        opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
        password_verifier: VERIFIER.into(),
        credential_epoch: EPOCH.into(),
        now_ms: NOW,
    }
}

fn seed(jti: &str, idle: i64) -> NewUserSession {
    NewUserSession {
        refresh_jti: jti.into(),
        signing_key_id: "login-key-v1".into(),
        idle_expires_at: idle,
        absolute_expires_at: NOW + 10_000,
    }
}

async fn prepared(database: &TestDatabase) -> (i64, i64) {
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
        .expect("session fixture should advance to the current group schema"),
    );
    let a = UserAuthRepository::create_user(database, user_input("session_alice"))
        .await
        .unwrap();
    let b = UserAuthRepository::create_user(database, user_input("session_bob"))
        .await
        .unwrap();
    (a.user_id, b.user_id)
}

async fn assert_owner_and_refresh(database: &TestDatabase) {
    let (alice, bob) = prepared(database).await;
    let historical_user_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE password_verifier IS NULL LIMIT 1",
    )[0]
    .parse::<i64>()
    .unwrap();
    assert!(
        UserSessionRepository::create(
            database,
            historical_user_id,
            "00000000-0000-0000-0000-000000000000".into(),
            NOW,
            seed("historical-no-password", NOW + 500),
        )
        .await
        .unwrap()
        .is_none()
    );
    let a = UserSessionRepository::create(
        database,
        alice,
        EPOCH.into(),
        NOW,
        seed("alice-refresh", NOW + 500),
    )
    .await
    .unwrap()
    .unwrap();
    let b = UserSessionRepository::create(
        database,
        bob,
        EPOCH.into(),
        NOW,
        seed("bob-refresh", NOW + 500),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        UserSessionRepository::get_owned(database, bob, a.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        UserSessionRepository::validate_context(
            database,
            bob,
            a.id,
            EPOCH,
            "login-key-v1",
            NOW + 1
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        UserSessionRepository::validate_context(database, alice, a.id, EPOCH, "wrong-key", NOW + 1)
            .await
            .unwrap()
            .is_none()
    );
    let context = UserSessionRepository::validate_context(
        database,
        alice,
        a.id,
        EPOCH,
        "login-key-v1",
        NOW + 1,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(context.user_id, alice);
    assert_eq!(context.username.as_str(), "session_alice");
    assert_eq!(context.role, cyder_domain::user::UserRole::User);
    assert!(
        !UserSessionRepository::revoke_one(database, bob, a.id, EPOCH, NOW + 1, "logout")
            .await
            .unwrap()
    );

    let rotated = UserSessionRepository::rotate_refresh(
        database,
        alice,
        a.id,
        "alice-refresh",
        1,
        EPOCH,
        "login-key-v1",
        "alice-next".into(),
        NOW + 1,
        NOW + 501,
    )
    .await
    .unwrap();
    let RefreshRotation::Rotated(rotated) = rotated else {
        panic!("first refresh should rotate");
    };
    assert_eq!(rotated.refresh_generation, 2);
    assert_eq!(rotated.current_refresh_jti, "alice-next");
    assert_eq!(
        UserSessionRepository::rotate_refresh(
            database,
            bob,
            a.id,
            "alice-refresh",
            1,
            EPOCH,
            "login-key-v1",
            "forged".into(),
            NOW + 2,
            NOW + 502
        )
        .await
        .unwrap(),
        RefreshRotation::Invalid
    );
    assert_eq!(
        UserSessionRepository::rotate_refresh(
            database,
            alice,
            a.id,
            "alice-refresh",
            1,
            EPOCH,
            "login-key-v1",
            "replay".into(),
            NOW + 2,
            NOW + 502
        )
        .await
        .unwrap(),
        RefreshRotation::ReplayRevoked
    );
    assert!(
        UserSessionRepository::validate_context(
            database,
            alice,
            a.id,
            EPOCH,
            "login-key-v1",
            NOW + 2
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        UserSessionRepository::validate_context(
            database,
            bob,
            b.id,
            EPOCH,
            "login-key-v1",
            NOW + 2
        )
        .await
        .unwrap()
        .is_some()
    );
    assert_eq!(
        UserSessionRepository::revoke_all(database, bob, NOW + 3, "logout-all")
            .await
            .unwrap(),
        1
    );
    assert!(
        UserSessionRepository::validate_context(
            database,
            bob,
            b.id,
            EPOCH,
            "login-key-v1",
            NOW + 3
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session WHERE user_id=(SELECT id FROM users WHERE username='session_alice') AND revoked_reason='refresh-replay'"
        ),
        ["1"]
    );
    database.runtime().close_and_drain().await;
}

async fn assert_concurrent_refresh_and_cleanup(database: &TestDatabase) {
    let (alice, bob) = prepared(database).await;
    let a = UserSessionRepository::create(
        database,
        alice,
        EPOCH.into(),
        NOW,
        seed("race-start", NOW + 100),
    )
    .await
    .unwrap()
    .unwrap();
    let b = UserSessionRepository::create(
        database,
        bob,
        EPOCH.into(),
        NOW,
        seed("bob-long", NOW + 500),
    )
    .await
    .unwrap()
    .unwrap();
    let (left, right) = tokio::join!(
        UserSessionRepository::rotate_refresh(
            database,
            alice,
            a.id,
            "race-start",
            1,
            EPOCH,
            "login-key-v1",
            "race-left".into(),
            NOW + 1,
            NOW + 101
        ),
        UserSessionRepository::rotate_refresh(
            database,
            alice,
            a.id,
            "race-start",
            1,
            EPOCH,
            "login-key-v1",
            "race-right".into(),
            NOW + 1,
            NOW + 101
        ),
    );
    let results = [left.unwrap(), right.unwrap()];
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, RefreshRotation::Rotated(_)))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, RefreshRotation::ReplayRevoked))
            .count(),
        1
    );
    assert!(
        UserSessionRepository::validate_context(
            database,
            alice,
            a.id,
            EPOCH,
            "login-key-v1",
            NOW + 2
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        UserSessionRepository::validate_context(
            database,
            bob,
            b.id,
            EPOCH,
            "login-key-v1",
            NOW + 2
        )
        .await
        .unwrap()
        .is_some()
    );

    let short = UserSessionRepository::create(
        database,
        alice,
        EPOCH.into(),
        NOW + 2,
        seed("short", NOW + 4),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        UserSessionRepository::validate_context(
            database,
            alice,
            short.id,
            EPOCH,
            "login-key-v1",
            NOW + 4
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(
        UserSessionRepository::cleanup_expired(database, NOW + 4)
            .await
            .unwrap(),
        1
    );
    assert!(
        UserSessionRepository::get_owned(database, alice, short.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        UserSessionRepository::get_owned(database, bob, b.id)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        UserSessionRepository::create(
            database,
            alice,
            "018fa7d8-6a00-7c9a-8f7e-222222222222".into(),
            NOW + 5,
            seed("stale-epoch", NOW + 500)
        )
        .await
        .unwrap()
        .is_none()
    );

    let newer_epoch = "018fa7d8-6a00-7c9a-8f7e-333333333333";
    database
        .execute_batch(&format!(
            "UPDATE users SET credential_epoch='{newer_epoch}' WHERE id={bob}"
        ))
        .await
        .unwrap();
    assert!(
        UserSessionRepository::validate_context(
            database,
            bob,
            b.id,
            EPOCH,
            "login-key-v1",
            NOW + 5,
        )
        .await
        .unwrap()
        .is_none(),
        "old epoch must fail even while its session and JWT can remain live"
    );
    let fresh = UserSessionRepository::create(
        database,
        bob,
        newer_epoch.into(),
        NOW + 5,
        seed("bob-fresh", NOW + 500),
    )
    .await
    .unwrap()
    .unwrap();
    database
        .execute_batch(&format!(
            "UPDATE users SET is_enabled=FALSE,credential_epoch='018fa7d8-6a00-7c9a-8f7e-444444444444' WHERE id={bob}"
        ))
        .await
        .unwrap();
    assert!(
        UserSessionRepository::validate_context(
            database,
            bob,
            fresh.id,
            newer_epoch,
            "login-key-v1",
            NOW + 6,
        )
        .await
        .unwrap()
        .is_none()
    );
    database.runtime().close_and_drain().await;
}

async fn assert_recovery_is_owner_scoped_atomic_and_single_use(database: &TestDatabase) {
    let (alice, _) = prepared(database).await;
    let admin_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'",
    )[0]
    .parse::<i64>()
    .unwrap();
    let admin_epoch = "00000000-0000-4000-8000-000000000102";
    let first = UserSessionRepository::create(
        database,
        admin_id,
        admin_epoch.into(),
        NOW,
        seed("admin-one", NOW + 500),
    )
    .await
    .unwrap()
    .unwrap();
    let second = UserSessionRepository::create(
        database,
        admin_id,
        admin_epoch.into(),
        NOW,
        seed("admin-two", NOW + 500),
    )
    .await
    .unwrap()
    .unwrap();
    let user = UserSessionRepository::create(
        database,
        alice,
        EPOCH.into(),
        NOW,
        seed("user-untouched", NOW + 500),
    )
    .await
    .unwrap()
    .unwrap();
    let before = fixture::source_graph(database);
    assert!(
        UserRecoveryRepository::consume_and_revoke(
            database,
            alice,
            EPOCH,
            "AB10",
            VERIFIER,
            NOW + 1
        )
        .await
        .is_err()
    );
    assert_eq!(fixture::source_graph(database), before);
    for failure in [
        RecoveryFailurePoint::AfterCodeDelete,
        RecoveryFailurePoint::AfterSessionRevoke,
    ] {
        assert!(
            UserRecoveryRepository::consume_with_failure(
                database,
                admin_id,
                admin_epoch,
                "AB10",
                VERIFIER,
                NOW + 1,
                failure,
            )
            .await
            .is_err()
        );
        assert_eq!(fixture::source_graph(database), before);
    }
    assert_eq!(
        UserRecoveryRepository::consume_and_revoke(
            database,
            admin_id,
            admin_epoch,
            "AB10",
            VERIFIER,
            NOW + 1,
        )
        .await
        .unwrap(),
        2
    );
    assert!(
        rows(
            database,
            "SELECT code_id AS value FROM user_totp_recovery_code"
        )
        .is_empty()
    );
    assert!(
        UserRecoveryRepository::consume_and_revoke(
            database,
            admin_id,
            admin_epoch,
            "AB10",
            VERIFIER,
            NOW + 2,
        )
        .await
        .is_err()
    );
    assert!(
        UserRecoveryRepository::consume_and_revoke(
            database,
            admin_id,
            admin_epoch,
            "CD20",
            VERIFIER,
            NOW + 2,
        )
        .await
        .is_err()
    );
    for session in [first, second] {
        assert!(
            UserSessionRepository::validate_context(
                database,
                admin_id,
                session.id,
                admin_epoch,
                "login-key-v1",
                NOW + 2,
            )
            .await
            .unwrap()
            .is_none()
        );
    }
    assert!(
        UserSessionRepository::validate_context(
            database,
            alice,
            user.id,
            EPOCH,
            "login-key-v1",
            NOW + 2,
        )
        .await
        .unwrap()
        .is_some()
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_sessions_are_owned_and_refresh_replay_revokes_only_one_user() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-login-session-owner.sqlite").await;
    assert_owner_and_refresh(&database).await;
}

#[tokio::test]
async fn sqlite_concurrent_refresh_and_cleanup_keep_other_user_live() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-login-session-race.sqlite").await;
    assert_concurrent_refresh_and_cleanup(&database).await;
}

#[tokio::test]
async fn sqlite_recovery_is_owner_scoped_atomic_and_single_use() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-login-session-recovery.sqlite").await;
    assert_recovery_is_owner_scoped_atomic_and_single_use(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_sessions_are_owned_and_refresh_replay_revokes_only_one_user() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_owner_and_refresh(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_concurrent_refresh_and_cleanup_keep_other_user_live() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_concurrent_refresh_and_cleanup(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_recovery_is_owner_scoped_atomic_and_single_use() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_recovery_is_owner_scoped_atomic_and_single_use(&database).await;
}
