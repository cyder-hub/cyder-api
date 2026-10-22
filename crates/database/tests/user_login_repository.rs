#[path = "fixtures/user_login_baseline/mod.rs"]
mod fixture;

use cyder_database::{
    CandidateFailure, TestDatabase,
    startup::StartupDatabaseConnection,
    user::UserRepository,
    user_auth::{BootstrapAdminInput, NewUserSession},
    user_auth::{CreateAuthenticatedUserInput, CreateFailurePoint, UserAuthRepository},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    user::UserUpdateDraft,
};
use std::time::Duration;

use fixture::foundation::accounting::snapshot::rows;

const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";
const EPOCH: &str = "018fa7d8-6a00-7c9a-8f7e-111111111111";
const EPOCH_B: &str = "018fa7d8-6a00-7c9a-8f7e-222222222222";
const EPOCH_C: &str = "018fa7d8-6a00-7c9a-8f7e-333333333333";
const EPOCH_D: &str = "018fa7d8-6a00-7c9a-8f7e-444444444444";

fn input(username: &str, opening_balance: i64) -> CreateAuthenticatedUserInput {
    CreateAuthenticatedUserInput {
        username: username.into(),
        nickname: "New account".into(),
        currency: AccountCurrency::Usd,
        opening_balance: ManagerAmountMicros::try_new(opening_balance).unwrap(),
        password_verifier: VERIFIER.into(),
        credential_epoch: EPOCH.into(),
        now_ms: 1_800_000_000_000,
    }
}

async fn candidate_database(database: &TestDatabase) {
    fixture::install_current_upgrade_source(database, fixture::Case::retained()).await;
    assert!(
        database
            .apply_candidate_user_login(
                AccountCurrency::Usd,
                1_800_000_000_000,
                CandidateFailure::None
            )
            .unwrap()
    );
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .expect("login fixture should advance to the current group schema"),
    );
}

async fn assert_create_and_rollback(database: &TestDatabase) {
    candidate_database(database).await;
    let created = UserAuthRepository::create_user(database, input("new_login_user", 25))
        .await
        .unwrap();
    assert!(created.user_id > 0);
    assert_eq!(created.credential_revision, 1);
    let credential = UserAuthRepository::load(database, created.user_id)
        .await
        .unwrap();
    assert!(credential.can_authenticate());
    assert_eq!(credential.credential_epoch(), EPOCH);
    assert_eq!(credential.role(), cyder_domain::user::UserRole::User);
    assert_eq!(
        rows(
            database,
            "SELECT a.currency_code || ':' || CAST(a.available_amount_picos AS TEXT) AS value FROM credit_account a JOIN users u ON u.id=a.user_id WHERE u.username='new_login_user'"
        ),
        ["USD:25000000"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction t JOIN users u ON u.id=t.user_id WHERE u.username='new_login_user' AND t.kind='OPENING_GRANT'"
        ),
        ["1"]
    );

    for (name, failure) in [
        ("fail_after_user", CreateFailurePoint::AfterUser),
        ("fail_after_wallet", CreateFailurePoint::AfterWallet),
        ("fail_after_ledger", CreateFailurePoint::AfterLedger),
        ("fail_after_projection", CreateFailurePoint::AfterProjection),
    ] {
        let before = fixture::source_graph(database);
        assert!(
            UserAuthRepository::create_user_with_failure(database, input(name, 25), failure)
                .await
                .is_err()
        );
        assert_eq!(
            fixture::source_graph(database),
            before,
            "{name} left a half account"
        );
    }
    let before = fixture::source_graph(database);
    assert!(
        UserAuthRepository::create_user(database, input("new_login_user", 0))
            .await
            .is_err()
    );
    assert_eq!(
        fixture::source_graph(database),
        before,
        "duplicate name must not create a wallet"
    );
    database.runtime().close_and_drain().await;
}

async fn assert_concurrent_bootstrap(database: &TestDatabase) {
    fixture::install_current_upgrade_source(
        database,
        fixture::Case {
            with_users: true,
            initialized: false,
            totp: fixture::TotpCase::Disabled,
            admin_name_collision: false,
        },
    )
    .await;
    assert!(
        database
            .apply_candidate_user_login(
                AccountCurrency::Cny,
                1_800_000_000_000,
                CandidateFailure::None
            )
            .unwrap()
    );
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Cny,
        )
        .expect("bootstrap fixture should use the current authentication schema"),
    );
    let bootstrap = |refresh: &str| BootstrapAdminInput {
        nickname: "Administrator".into(),
        currency: AccountCurrency::Cny,
        password_verifier: VERIFIER.into(),
        credential_epoch: EPOCH.into(),
        now_ms: 1_800_000_000_000,

        session: NewUserSession {
            refresh_jti: refresh.into(),
            signing_key_id: "new-login-signing-key".into(),
            idle_expires_at: 1_800_000_100_000,
            absolute_expires_at: 1_800_001_000_000,
        },
    };
    let (first, second) = tokio::join!(
        UserAuthRepository::bootstrap_admin(database, bootstrap("first-refresh")),
        UserAuthRepository::bootstrap_admin(database, bootstrap("second-refresh")),
    );
    assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users WHERE role='admin'"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account a JOIN users u ON u.id=a.user_id WHERE u.role='admin' AND a.currency_code='CNY'"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session s JOIN users u ON u.id=s.user_id WHERE u.role='admin' AND s.revoked_at IS NULL"
        ),
        ["1"]
    );
    database.runtime().close_and_drain().await;
}

async fn insert_session(
    database: &TestDatabase,
    user_id: i64,
    epoch: &str,
    jti: &str,
    session_id: i64,
) {
    database.execute_batch(format!("INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at) VALUES({session_id},{user_id},'{jti}',1,'test-signing-key','{epoch}',1800000000000,1800000000000,1800001000000,1800010000000)")).await.unwrap();
}

async fn assert_reset_and_disable_are_target_scoped(database: &TestDatabase) {
    candidate_database(database).await;
    let admin_login = UserAuthRepository::load_by_username(database, "admin")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admin_login.role(), cyder_domain::user::UserRole::Admin);
    let historical_login = UserAuthRepository::load_by_username(database, "chen")
        .await
        .unwrap()
        .unwrap();
    assert!(!historical_login.has_password());
    assert!(
        UserAuthRepository::load_by_username(database, "Chen")
            .await
            .unwrap()
            .is_none()
    );
    let summary = UserAuthRepository::summary(database, historical_login.user_id())
        .await
        .unwrap();
    assert_eq!(summary.role, cyder_domain::user::UserRole::User);
    assert!(!summary.has_password);
    assert_eq!(summary.credential_revision, 0);
    let first = UserAuthRepository::create_user(database, input("first_login", 0))
        .await
        .unwrap();
    let second = UserAuthRepository::create_user(database, input("second_login", 0))
        .await
        .unwrap();
    insert_session(database, first.user_id, EPOCH, "first-session", 810001).await;
    insert_session(database, second.user_id, EPOCH, "second-session", 810002).await;
    let admin_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'",
    )[0]
    .parse::<i64>()
    .unwrap();
    insert_session(
        database,
        admin_id,
        "00000000-0000-4000-8000-000000000102",
        "admin-session",
        810003,
    )
    .await;
    let keys_before = rows(
        database,
        "SELECT CAST(id AS TEXT) || ':' || CAST(user_id AS TEXT) || ':' || name AS value FROM api_key ORDER BY id",
    );
    let wallet_before = rows(
        database,
        "SELECT CAST(user_id AS TEXT) || ':' || currency_code AS value FROM credit_account ORDER BY user_id",
    );
    let business_before = fixture::source_graph(database);

    assert_eq!(
        UserAuthRepository::reset_user_password(
            database,
            first.user_id,
            1,
            VERIFIER.into(),
            EPOCH_B.into(),
            1_800_000_100_000
        )
        .await
        .unwrap(),
        2
    );
    assert_eq!(
        rows(
            database,
            "SELECT current_refresh_jti || ':' || COALESCE(revoked_reason,'active') AS value FROM user_auth_session WHERE id IN (810001,810002,810003) ORDER BY id"
        ),
        [
            "first-session:password-reset",
            "second-session:active",
            "admin-session:active"
        ]
    );
    let (left, right) = tokio::join!(
        UserAuthRepository::reset_user_password(
            database,
            first.user_id,
            2,
            VERIFIER.into(),
            EPOCH_C.into(),
            1_800_000_200_000
        ),
        UserAuthRepository::reset_user_password(
            database,
            first.user_id,
            2,
            VERIFIER.into(),
            EPOCH_D.into(),
            1_800_000_200_000
        ),
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    let current = UserAuthRepository::load(database, first.user_id)
        .await
        .unwrap();
    assert_eq!(current.credential_revision(), 3);
    assert!([EPOCH_C, EPOCH_D].contains(&current.credential_epoch()));
    assert!(
        UserAuthRepository::reset_user_password(
            database,
            admin_id,
            1,
            VERIFIER.into(),
            EPOCH_B.into(),
            1_800_000_300_000
        )
        .await
        .is_err()
    );

    assert_eq!(
        UserAuthRepository::disable_user(
            database,
            second.user_id,
            0,
            EPOCH_B.into(),
            1_800_000_000_300,
        )
        .await
        .unwrap(),
        1
    );
    let disabled = UserAuthRepository::load(database, second.user_id)
        .await
        .unwrap();
    assert!(!disabled.is_enabled());
    assert!(!disabled.can_authenticate());
    assert_eq!(disabled.credential_epoch(), EPOCH_B);
    assert_eq!(
        rows(
            database,
            "SELECT current_refresh_jti || ':' || COALESCE(revoked_reason,'active') AS value FROM user_auth_session WHERE id IN (810002,810003) ORDER BY id"
        ),
        ["second-session:user-disabled", "admin-session:active"]
    );
    assert!(
        UserAuthRepository::disable_user(database, admin_id, 0, EPOCH_B.into(), 1_800_000_000_300,)
            .await
            .is_err()
    );
    let second_snapshot = UserRepository::get(database, second.user_id).await.unwrap();
    let state = second_snapshot.user.state();
    UserRepository::update(
        database,
        second.user_id,
        1,
        1_800_000_000_301,
        UserUpdateDraft {
            expected_policy_revision: second_snapshot.admission_policy.revision(),
            nickname: state.nickname,
            is_enabled: true,
            rate_limit_rpm: second_snapshot
                .admission_policy
                .governance()
                .rate_limit_rpm(),
            max_concurrent_requests: second_snapshot
                .admission_policy
                .governance()
                .max_concurrent_requests(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        UserAuthRepository::load(database, second.user_id)
            .await
            .unwrap()
            .credential_epoch(),
        EPOCH_B
    );
    assert_eq!(
        rows(
            database,
            "SELECT COALESCE(revoked_reason,'active') AS value FROM user_auth_session WHERE id=810002"
        ),
        ["user-disabled"]
    );

    let historical_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE username='chen'",
    )[0]
    .parse::<i64>()
    .unwrap();
    assert!(
        !UserAuthRepository::load(database, historical_id)
            .await
            .unwrap()
            .has_password()
    );
    assert_eq!(
        UserAuthRepository::reset_user_password(
            database,
            historical_id,
            0,
            VERIFIER.into(),
            EPOCH_B.into(),
            1_800_000_300_000
        )
        .await
        .unwrap(),
        1
    );
    assert!(
        UserAuthRepository::load(database, historical_id)
            .await
            .unwrap()
            .can_authenticate()
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(id AS TEXT) || ':' || CAST(user_id AS TEXT) || ':' || name AS value FROM api_key ORDER BY id"
        ),
        keys_before
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(user_id AS TEXT) || ':' || currency_code AS value FROM credit_account ORDER BY user_id"
        ),
        wallet_before
    );
    let business_after = fixture::source_graph(database);
    for table in [
        "api_key",
        "api_key_credential",
        "credit_account",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "request_record",
        "request_record_data",
        "request_record_tool",
        "request_artifact",
    ] {
        assert_eq!(
            business_after[table], business_before[table],
            "{table} changed during password/status operations"
        );
    }
    for retired in ["api_key_version", "api_key_version_acl_rule"] {
        assert!(!business_before.contains_key(retired));
        assert!(!business_after.contains_key(retired));
    }
    database.runtime().close_and_drain().await;
}

async fn assert_policy_disable_revokes_auth_atomically(database: &TestDatabase) {
    candidate_database(database).await;
    let created = UserAuthRepository::create_user(database, input("policy_disable", 0))
        .await
        .unwrap();
    insert_session(database, created.user_id, EPOCH, "policy-session", 830001).await;
    let update = UserRepository::update_with_auth_revocation(
        database,
        created.user_id,
        0,
        1_800_000_000_500,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "Disabled by operator".into(),
            is_enabled: false,
            rate_limit_rpm: Some(7),
            max_concurrent_requests: Some(2),
        },
    )
    .await
    .unwrap();
    assert_eq!(update.user.revision(), 1);
    assert!(!update.user.is_enabled());
    assert_eq!(update.user.nickname(), "Disabled by operator");
    let credential = UserAuthRepository::load(database, created.user_id)
        .await
        .unwrap();
    assert!(!credential.can_authenticate());
    assert_ne!(credential.credential_epoch(), EPOCH);
    assert_eq!(
        rows(
            database,
            "SELECT COALESCE(revoked_reason,'active') AS value FROM user_auth_session WHERE id=830001"
        ),
        ["user-disabled"]
    );
    assert!(
        UserRepository::update_with_auth_revocation(
            database,
            created.user_id,
            0,
            1_800_000_000_501,
            UserUpdateDraft {
                expected_policy_revision: 1,
                nickname: "Stale".into(),
                is_enabled: false,
                rate_limit_rpm: None,
                max_concurrent_requests: None,
            },
        )
        .await
        .is_err()
    );
    database.runtime().close_and_drain().await;
}

fn replacement_session(jti: &str, now_sec: i64) -> NewUserSession {
    NewUserSession {
        refresh_jti: jti.into(),
        signing_key_id: "replacement-signing-key".into(),
        idle_expires_at: now_sec + 1000,
        absolute_expires_at: now_sec + 10_000,
    }
}

async fn assert_self_change_replaces_only_own_session_atomically(database: &TestDatabase) {
    candidate_database(database).await;
    let first = UserAuthRepository::create_user(database, input("self_change_first", 0))
        .await
        .unwrap();
    let second = UserAuthRepository::create_user(database, input("self_change_second", 0))
        .await
        .unwrap();
    insert_session(database, first.user_id, EPOCH, "self-first", 820001).await;
    insert_session(database, second.user_id, EPOCH, "self-second", 820002).await;
    let admin_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'",
    )[0]
    .parse::<i64>()
    .unwrap();
    insert_session(
        database,
        admin_id,
        "00000000-0000-4000-8000-000000000102",
        "self-admin",
        820003,
    )
    .await;

    let original = fixture::source_graph(database);
    assert!(
        UserAuthRepository::change_own_password(
            database,
            first.user_id,
            820002,
            1,
            VERIFIER.into(),
            EPOCH_B.into(),
            1_800_000_100_000,
            replacement_session("forged-cross-user", 1_800_000_100_000)
        )
        .await
        .is_err()
    );
    assert_eq!(fixture::source_graph(database), original);
    assert!(
        UserAuthRepository::change_own_password(
            database,
            first.user_id,
            820001,
            1,
            VERIFIER.into(),
            EPOCH_B.into(),
            1_800_000_100_000,
            replacement_session("self-second", 1_800_000_100_000)
        )
        .await
        .is_err()
    );
    assert_eq!(
        fixture::source_graph(database),
        original,
        "failed replacement insert must roll back credential and revocation"
    );

    let changed = UserAuthRepository::change_own_password(
        database,
        first.user_id,
        820001,
        1,
        VERIFIER.into(),
        EPOCH_B.into(),
        1_800_000_100_000,
        replacement_session("self-first-new", 1_800_000_100_000),
    )
    .await
    .unwrap();
    assert_eq!(changed.credential_revision, 2);
    assert_eq!(
        UserAuthRepository::load(database, first.user_id)
            .await
            .unwrap()
            .credential_epoch(),
        EPOCH_B
    );
    assert_eq!(
        rows(
            database,
            "SELECT current_refresh_jti || ':' || COALESCE(revoked_reason,'active') AS value FROM user_auth_session WHERE id IN (820001,820002,820003) ORDER BY id"
        ),
        [
            "self-first:password-changed",
            "self-second:active",
            "self-admin:active"
        ]
    );
    assert_eq!(
        rows(
            database,
            &format!(
                "SELECT current_refresh_jti || ':' || credential_epoch AS value FROM user_auth_session WHERE id={}",
                changed.session_id
            )
        ),
        [format!("self-first-new:{EPOCH_B}")]
    );

    let admin_changed = UserAuthRepository::change_own_password(
        database,
        admin_id,
        820003,
        1,
        VERIFIER.into(),
        EPOCH_B.into(),
        1_800_000_100_000,
        replacement_session("self-admin-new", 1_800_000_100_000),
    )
    .await
    .unwrap();
    assert_eq!(admin_changed.credential_revision, 2);
    assert_eq!(
        UserAuthRepository::load(database, admin_id)
            .await
            .unwrap()
            .credential_epoch(),
        EPOCH_B
    );
    assert_eq!(
        rows(
            database,
            "SELECT current_refresh_jti || ':' || COALESCE(revoked_reason,'active') AS value FROM user_auth_session WHERE id=820002"
        ),
        ["self-second:active"]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_authenticated_user_creation_and_faults_are_one_transaction() {
    let database =
        TestDatabase::new_sqlite_source16_default("login-create-repository.sqlite").await;
    assert_create_and_rollback(&database).await;
}

#[tokio::test]
async fn sqlite_bootstrap_race_creates_one_admin_wallet_and_session() {
    let database =
        TestDatabase::new_sqlite_source16_default("login-bootstrap-repository.sqlite").await;
    assert_concurrent_bootstrap(&database).await;
}

#[tokio::test]
async fn sqlite_reset_cas_and_disable_are_target_scoped() {
    let database = TestDatabase::new_sqlite_source16_default("login-reset-repository.sqlite").await;
    assert_reset_and_disable_are_target_scoped(&database).await;
}

#[tokio::test]
async fn sqlite_self_change_replaces_only_own_session_atomically() {
    let database =
        TestDatabase::new_sqlite_source16_default("login-self-change-repository.sqlite").await;
    assert_self_change_replaces_only_own_session_atomically(&database).await;
}

#[tokio::test]
async fn sqlite_policy_disable_revokes_auth_atomically() {
    let database = TestDatabase::new_sqlite_source16_default("login-policy-disable.sqlite").await;
    assert_policy_disable_revokes_auth_atomically(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_authenticated_user_creation_and_faults_are_one_transaction() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_create_and_rollback(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_bootstrap_race_creates_one_admin_wallet_and_session() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_concurrent_bootstrap(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_reset_cas_and_disable_are_target_scoped() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_reset_and_disable_are_target_scoped(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_self_change_replaces_only_own_session_atomically() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_self_change_replaces_only_own_session_atomically(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_policy_disable_revokes_auth_atomically() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_policy_disable_revokes_auth_atomically(&database).await;
}
