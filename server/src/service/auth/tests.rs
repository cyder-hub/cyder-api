use std::{
    net::{IpAddr, Ipv4Addr},
    sync::atomic::{AtomicI64, Ordering},
};

use cyder_database::{CandidateFailure, TestDatabase, user_auth::UserAuthRepository};
use cyder_domain::{credit::AccountCurrency, user::UserRole};

use super::*;

#[path = "tests/audit.rs"]
mod audit;
#[path = "../../../../crates/database/tests/fixtures/user_login_baseline/mod.rs"]
mod fixture;
mod phase1_auth;
mod phase2_upgrade;
#[path = "tests/security.rs"]
mod security;
#[path = "tests/totp_users.rs"]
mod totp_users;

use fixture::foundation::accounting::snapshot::rows;

const NOW: i64 = 1_800_000_000;
const SOURCE: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1));
const JWT_ROOT: &[u8] = b"candidate-user-jwt-root-secret-must-be-at-least-32-bytes";
const ENCRYPTION_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn test_encryption_config() -> crate::config::SecretEncryptionConfig {
    serde_yaml::from_str(&format!("encryption_key: '{ENCRYPTION_KEY}'\n")).unwrap()
}

fn test_encryption() -> Arc<SecretEncryptionService> {
    Arc::new(SecretEncryptionService::from_config(
        &test_encryption_config(),
    ))
}

fn source(last: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(127, 0, 0, last))
}

fn service(database: &TestDatabase) -> AuthService {
    AuthService::with_clock(
        database.runtime(),
        AccountCurrency::Usd,
        Arc::new(|_| Box::pin(async { Ok(()) })),
        JWT_ROOT,
        test_encryption(),
        Arc::new(|| NOW),
    )
}

fn service_with_time(database: &TestDatabase, clock: Arc<AtomicI64>) -> AuthService {
    AuthService::with_clock(
        database.runtime(),
        AccountCurrency::Usd,
        Arc::new(|_| Box::pin(async { Ok(()) })),
        JWT_ROOT,
        test_encryption(),
        Arc::new(move || clock.load(Ordering::SeqCst)),
    )
}

async fn admin_totp_login(service: &AuthService, source: IpAddr, now: i64) -> UserAuthTokenPair {
    let PasswordLoginResult::SecondFactorRequired(challenge) = service
        .login_user_password(source, "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("admin TOTP must require challenge");
    };
    assert_eq!(challenge.expires_in, 300);
    let code =
        cyder_domain::auth::generate_manager_totp_code("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP", now)
            .unwrap();
    service
        .verify_user_totp_challenge(source, challenge.challenge, &code)
        .await
        .unwrap()
}

async fn candidate(database: &TestDatabase) {
    candidate_with_case(database, fixture::Case::retained()).await;
}

async fn candidate_with_case(database: &TestDatabase, case: fixture::Case) {
    fixture::install_current_upgrade_source(database, case).await;
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW * 1_000, CandidateFailure::None)
            .unwrap()
    );
    let mut startup=cyder_database::startup::StartupDatabaseConnection::establish_user_login_candidate_for_test(database.database_url()).unwrap();
    assert_eq!(
        crate::service::secret_encryption::prepare_user_totp_before_startup(
            &test_encryption_config(),
            &mut startup
        )
        .unwrap()
        .state,
        if matches!(case.totp, fixture::TotpCase::Disabled) {
            crate::service::secret_encryption::ManagerTotpPreparationState::Disabled
        } else {
            crate::service::secret_encryption::ManagerTotpPreparationState::Rotated
        }
    );
    drop(startup);
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .expect("auth command fixture should use the current group schema"),
    );
}

async fn assert_uninitialized_admin_bootstrap_uses_user_wallet_and_session(
    database: &TestDatabase,
) {
    candidate_with_case(
        database,
        fixture::Case {
            with_users: false,
            initialized: false,
            totp: fixture::TotpCase::Disabled,
            admin_name_collision: false,
        },
    )
    .await;
    let service = service(database);
    assert_eq!(service.bootstrap_status().await, Ok(false));
    let (first, second) = tokio::join!(
        service.bootstrap_admin("a sufficiently long admin password 123"),
        service.bootstrap_admin("another sufficiently long admin password 123")
    );
    assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
    let tokens = first.ok().or(second.ok()).unwrap();
    assert_eq!(service.bootstrap_status().await, Ok(true));
    assert_eq!(
        service
            .validate_access(&tokens.access_token)
            .await
            .unwrap()
            .role,
        UserRole::Admin
    );
    assert_eq!(
        rows(
            database,
            "SELECT currency_code AS value FROM credit_account WHERE user_id=(SELECT id FROM users WHERE role='admin')"
        ),
        ["USD"]
    );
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
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session"
        ),
        ["1"]
    );
    let _busy_password_engine = service
        .password_engine
        .semaphore
        .clone()
        .try_acquire_owned()
        .unwrap();
    assert_eq!(
        service
            .bootstrap_admin("yet another long password 123")
            .await
            .err(),
        Some(BootstrapError::AlreadyInitialized),
        "an initialized bootstrap must not use the shared password permit"
    );
    database.runtime().close_and_drain().await;
}

async fn assert_login_and_mutation(database: &TestDatabase) {
    candidate(database).await;
    let service = service(database);
    let alice = service
        .create_user(CreateLoginUser {
            username: "login_alice".into(),
            nickname: "Alice".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    assert_eq!(alice.credential_revision, 1);
    assert!(!format!("{alice:?}").contains(alice.password.expose()));
    assert_eq!(
        rows(
            database,
            "SELECT currency_code AS value FROM credit_account WHERE user_id=(SELECT id FROM users WHERE username='login_alice')"
        ),
        ["USD"]
    );
    let bob = service
        .create_user(CreateLoginUser {
            username: "login_bob".into(),
            nickname: "Bob".into(),
            currency: Some(AccountCurrency::Cny),
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    assert_eq!(
        rows(
            database,
            "SELECT currency_code AS value FROM credit_account WHERE user_id=(SELECT id FROM users WHERE username='login_bob')"
        ),
        ["CNY"]
    );
    let alice_identity = service
        .verify_password(SOURCE, "login_alice", alice.password.expose())
        .await
        .unwrap();
    assert_eq!(alice_identity.user_id, alice.user_id);
    assert_eq!(alice_identity.role, UserRole::User);
    let bob_identity = service
        .verify_password(SOURCE, "login_bob", bob.password.expose())
        .await
        .unwrap();
    assert_eq!(bob_identity.user_id, bob.user_id);
    assert_ne!(
        alice_identity.credential_epoch,
        bob_identity.credential_epoch
    );
    let wrong = "another-password-that-is-long-enough";
    let historical = rows(
        database,
        "SELECT username AS value FROM users WHERE password_verifier IS NULL LIMIT 1",
    )[0]
    .clone();
    for username in ["login_alice", "never_created", historical.as_str()] {
        assert_eq!(
            service.verify_password(source(10), username, wrong).await,
            Err(PasswordLoginError::InvalidCredentials)
        );
    }
    let historical_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE username='debt_fixture'",
    )[0]
    .parse::<i64>()
    .unwrap();
    let historical_reset = service
        .reset_user_password(ResetUserPassword {
            user_id: historical_id,
            expected_credential_revision: 0,
        })
        .await
        .unwrap();
    assert_eq!(historical_reset.credential_revision, 1);
    assert_eq!(
        service
            .verify_password(
                source(16),
                "debt_fixture",
                historical_reset.password.expose()
            )
            .await
            .unwrap()
            .user_id,
        historical_id
    );
    assert_eq!(
        service
            .verify_password(source(11), "login_bob", alice.password.expose())
            .await,
        Err(PasswordLoginError::InvalidCredentials)
    );
    let reset = service
        .reset_user_password(ResetUserPassword {
            user_id: alice.user_id,
            expected_credential_revision: 1,
        })
        .await
        .unwrap();
    assert_eq!(reset.credential_revision, 2);
    assert_eq!(
        service
            .verify_password(source(12), "login_alice", alice.password.expose())
            .await,
        Err(PasswordLoginError::InvalidCredentials)
    );
    assert_eq!(
        service
            .verify_password(source(13), "login_alice", reset.password.expose())
            .await
            .unwrap()
            .credential_revision,
        2
    );
    assert_eq!(
        service
            .verify_password(source(14), "login_bob", bob.password.expose())
            .await
            .unwrap()
            .user_id,
        bob.user_id
    );
    UserAuthRepository::disable_user(
        &database.runtime(),
        bob.user_id,
        0,
        uuid::Uuid::new_v4().to_string(),
        NOW * 1_000 + 1,
    )
    .await
    .unwrap();
    assert_eq!(
        service
            .verify_password(source(15), "login_bob", bob.password.expose())
            .await,
        Err(PasswordLoginError::InvalidCredentials)
    );
    database.runtime().close_and_drain().await;
}

async fn assert_publication_failure_is_recoverable(database: &TestDatabase) {
    candidate(database).await;
    let failed = AuthService::with_clock(
        database.runtime(),
        AccountCurrency::Usd,
        Arc::new(|_| Box::pin(async { Err("simulated runtime publication failure".into()) })),
        JWT_ROOT,
        test_encryption(),
        Arc::new(|| NOW),
    );
    let user_id = match failed
        .create_user(CreateLoginUser {
            username: "publication_failure".into(),
            nickname: "Recoverable".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap_err()
    {
        CredentialMutationError::CommittedButUnpublished { user_id } => user_id,
        other => panic!("expected committed-but-unpublished, got {other:?}"),
    };
    assert_eq!(
        UserAuthRepository::summary(&database.runtime(), user_id)
            .await
            .unwrap()
            .credential_revision,
        1
    );
    let recovered = service(database)
        .reset_user_password(ResetUserPassword {
            user_id,
            expected_credential_revision: 1,
        })
        .await
        .unwrap();
    assert_eq!(recovered.credential_revision, 2);
    assert_eq!(
        service(database)
            .verify_password(
                source(20),
                "publication_failure",
                recovered.password.expose()
            )
            .await
            .unwrap()
            .user_id,
        user_id
    );
    // Losing the one-time response has the same supported recovery path: reset.
    drop(recovered);
    let next = service(database)
        .reset_user_password(ResetUserPassword {
            user_id,
            expected_credential_revision: 2,
        })
        .await
        .unwrap();
    assert_eq!(next.credential_revision, 3);
    database.runtime().close_and_drain().await;
}

async fn assert_session_lifecycle_is_user_scoped(database: &TestDatabase) {
    candidate(database).await;
    let service = service(database);
    let alice = service
        .create_user(CreateLoginUser {
            username: "session_alice".into(),
            nickname: "Alice operator".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let bob = service
        .create_user(CreateLoginUser {
            username: "session_bob".into(),
            nickname: "Bob operator".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(a) = service
        .login_user_password(SOURCE, "session_alice", alice.password.expose())
        .await
        .unwrap()
    else {
        panic!("ordinary User should receive tokens");
    };
    let PasswordLoginResult::Authenticated(b) = service
        .login_user_password(SOURCE, "session_bob", bob.password.expose())
        .await
        .unwrap()
    else {
        panic!("ordinary User should receive tokens");
    };
    assert!(!format!("{a:?}").contains(&a.access_token));
    let me = service.me(&a.access_token).await.unwrap();
    assert_eq!(me.user_id, alice.user_id);
    assert_eq!(me.username, "session_alice");
    assert_eq!(me.nickname, "Alice operator");
    assert_eq!(me.role, UserRole::User);
    assert_eq!(
        service.authorize_admin(&a.access_token).await,
        Err(UserSessionError::Forbidden)
    );
    assert_eq!(
        serde_json::to_value(&me).unwrap(),
        serde_json::json!({
            "user_id": alice.user_id, "username": "session_alice", "nickname": "Alice operator",
            "role": "user", "is_enabled": true,
        })
    );
    let bob_context = service.validate_access(&b.access_token).await.unwrap();
    let forged = service
        .tokens
        .issue_access(
            alice.user_id,
            bob_context.session_id,
            &bob_context.credential_epoch,
            NOW,
        )
        .unwrap();
    assert_eq!(
        service.validate_access(&forged).await,
        Err(UserSessionError::Invalid)
    );
    let other_key = AuthService::with_clock(
        database.runtime(),
        AccountCurrency::Usd,
        Arc::new(|_| Box::pin(async { Ok(()) })),
        b"different-user-jwt-root-secret-that-is-long-enough",
        test_encryption(),
        Arc::new(|| NOW),
    );
    assert_eq!(
        other_key.validate_access(&a.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        other_key.access_for_mediator(&a.mediator_token).await.err(),
        Some(UserSessionError::Invalid)
    );
    let (a_left, a_right) = tokio::join!(
        service.access_for_mediator(&a.mediator_token),
        service.access_for_mediator(&a.mediator_token),
    );
    let a_next = a_left.unwrap();
    let a_other = a_right.unwrap();
    assert_eq!(
        service
            .validate_access(&a_next.access_token)
            .await
            .unwrap()
            .user_id,
        alice.user_id
    );
    assert_eq!(
        service
            .validate_access(&a_other.access_token)
            .await
            .unwrap()
            .user_id,
        alice.user_id
    );
    assert_eq!(
        service.refresh_with_token(&a.refresh_token).await.err(),
        Some(UserSessionError::Replay)
    );
    assert_eq!(
        service.validate_access(&a_next.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .validate_access(&b.access_token)
            .await
            .unwrap()
            .user_id,
        bob.user_id
    );

    let (logout, restored) = tokio::join!(
        service.logout(&b.access_token),
        service.access_for_mediator(&b.mediator_token),
    );
    logout.unwrap();
    assert!(restored.is_ok() || restored.err() == Some(UserSessionError::Invalid));
    assert_eq!(
        service.validate_access(&b.access_token).await,
        Err(UserSessionError::Invalid)
    );
    database.runtime().close_and_drain().await;
}

async fn assert_password_change_and_admin_logout_are_isolated(database: &TestDatabase) {
    candidate(database).await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let service = service_with_time(database, Arc::clone(&clock));
    let alice = service
        .create_user(CreateLoginUser {
            username: "change_alice".into(),
            nickname: "Alice".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let bob = service
        .create_user(CreateLoginUser {
            username: "change_bob".into(),
            nickname: "Bob".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(a) = service
        .login_user_password(SOURCE, "change_alice", alice.password.expose())
        .await
        .unwrap()
    else {
        panic!("ordinary User");
    };
    let PasswordLoginResult::Authenticated(b) = service
        .login_user_password(SOURCE, "change_bob", bob.password.expose())
        .await
        .unwrap()
    else {
        panic!("ordinary User");
    };
    let changed = service
        .change_own_password(
            &a.access_token,
            alice.password.expose(),
            "a different sufficiently long password 123",
        )
        .await
        .unwrap();
    assert_eq!(
        service.validate_access(&a.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .validate_access(&changed.access_token)
            .await
            .unwrap()
            .user_id,
        alice.user_id
    );
    assert_eq!(
        service
            .validate_access(&b.access_token)
            .await
            .unwrap()
            .user_id,
        bob.user_id
    );
    assert_eq!(
        service
            .login_user_password(source(30), "change_alice", alice.password.expose())
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    let PasswordLoginResult::Authenticated(after_change) = service
        .login_user_password(
            source(31),
            "change_alice",
            "a different sufficiently long password 123",
        )
        .await
        .unwrap()
    else {
        panic!("new password");
    };
    assert_eq!(
        service
            .validate_access(&after_change.access_token)
            .await
            .unwrap()
            .user_id,
        alice.user_id
    );

    let admin_one = admin_totp_login(&service, source(40), NOW).await;
    clock.store(NOW + 30, Ordering::SeqCst);
    let admin_two = admin_totp_login(&service, source(40), NOW + 30).await;
    assert_eq!(
        service
            .change_own_password(
                &admin_one.access_token,
                "r103 synthetic manager password",
                "another valid admin password 123"
            )
            .await
            .err(),
        Some(UserSessionError::SecondFactorRequired)
    );
    let admin_context = service
        .validate_access(&admin_one.access_token)
        .await
        .unwrap();
    assert_eq!(
        service
            .authorize_admin(&admin_one.access_token)
            .await
            .unwrap()
            .role,
        UserRole::Admin
    );
    assert_eq!(
        service
            .reauthenticate_user(
                source(41),
                &b.access_token,
                UserReauthScope::UserCreate,
                UserReauthCredential::Password(bob.password.expose())
            )
            .await
            .err(),
        Some(UserSessionError::Forbidden)
    );
    assert_eq!(
        service
            .reauthenticate_user(
                source(40),
                &admin_one.access_token,
                UserReauthScope::LogoutAll,
                UserReauthCredential::Password("r103 synthetic manager password")
            )
            .await
            .err(),
        Some(UserSessionError::SecondFactorRequired)
    );
    assert!(
        UserReauthEvidence::after_verified_secondary_factor(
            &service.validate_access(&b.access_token).await.unwrap(),
            UserReauthScope::UserCreate,
            NOW
        )
        .is_none()
    );
    clock.store(NOW + 60, Ordering::SeqCst);
    let code60 = cyder_domain::auth::generate_manager_totp_code(
        "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
        NOW + 60,
    )
    .unwrap();
    let wrong_scope = service
        .reauthenticate_user(
            source(40),
            &admin_one.access_token,
            UserReauthScope::ChangePassword,
            UserReauthCredential::Totp(&code60),
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .logout_all_user_after_reauth(&admin_one.access_token, &wrong_scope)
            .await,
        Err(UserSessionError::Forbidden)
    );
    let expired = UserReauthEvidence::after_verified_secondary_factor(
        &admin_context,
        UserReauthScope::LogoutAll,
        NOW - 301,
    )
    .unwrap();
    assert_eq!(
        service
            .logout_all_user_after_reauth(&admin_one.access_token, &expired)
            .await,
        Err(UserSessionError::Forbidden)
    );
    clock.store(NOW + 90, Ordering::SeqCst);
    let code90 = cyder_domain::auth::generate_manager_totp_code(
        "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
        NOW + 90,
    )
    .unwrap();
    let approval = service
        .reauthenticate_user(
            source(40),
            &admin_one.access_token,
            UserReauthScope::LogoutAll,
            UserReauthCredential::Totp(&code90),
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .logout_all_user_after_reauth(&admin_two.access_token, &approval)
            .await,
        Err(UserSessionError::Forbidden)
    );
    assert_eq!(
        service
            .logout_all_user_after_reauth(&admin_one.access_token, &approval)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        service.validate_access(&admin_one.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service.validate_access(&admin_two.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .validate_access(&after_change.access_token)
            .await
            .unwrap()
            .user_id,
        alice.user_id
    );
    assert_eq!(
        service
            .validate_access(&b.access_token)
            .await
            .unwrap()
            .user_id,
        bob.user_id
    );

    clock.store(NOW + 120, Ordering::SeqCst);
    let admin_for_change = admin_totp_login(&service, source(40), NOW + 120).await;
    clock.store(NOW + 150, Ordering::SeqCst);
    let code150 = cyder_domain::auth::generate_manager_totp_code(
        "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
        NOW + 150,
    )
    .unwrap();
    let change_approval = service
        .reauthenticate_user(
            source(40),
            &admin_for_change.access_token,
            UserReauthScope::ChangePassword,
            UserReauthCredential::Totp(&code150),
        )
        .await
        .unwrap();
    let changed_admin = service
        .change_own_password_after_reauth(
            &admin_for_change.access_token,
            "r103 synthetic manager password",
            "a new sufficiently long admin password 123",
            Some(change_approval),
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .validate_access(&admin_for_change.access_token)
            .await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .validate_access(&changed_admin.access_token)
            .await
            .unwrap()
            .role,
        UserRole::Admin
    );

    let bob_verifier = UserAuthRepository::load(&database.runtime(), bob.user_id)
        .await
        .unwrap()
        .password_verifier()
        .unwrap()
        .to_owned();
    let runtime = database.runtime();
    let (refresh, reset) = tokio::join!(
        service.access_for_mediator(&b.mediator_token),
        UserAuthRepository::reset_user_password(
            &runtime,
            bob.user_id,
            1,
            bob_verifier,
            uuid::Uuid::new_v4().to_string(),
            (NOW + 1) * 1000,
        ),
    );
    reset.unwrap();
    assert!(refresh.is_ok() || refresh.err() == Some(UserSessionError::Invalid));
    assert_eq!(
        service.validate_access(&b.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .validate_access(&after_change.access_token)
            .await
            .unwrap()
            .user_id,
        alice.user_id
    );
    UserAuthRepository::disable_user(
        &database.runtime(),
        alice.user_id,
        0,
        uuid::Uuid::new_v4().to_string(),
        NOW * 1_000 + 1,
    )
    .await
    .unwrap();
    assert_eq!(
        service.validate_access(&after_change.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .validate_access(&changed_admin.access_token)
            .await
            .unwrap()
            .role,
        UserRole::Admin
    );
    database.runtime().close_and_drain().await;
}

async fn assert_admin_totp_challenges_are_bound_and_single_use(database: &TestDatabase) {
    candidate(database).await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let service = service_with_time(database, Arc::clone(&clock));
    let mut wrong_key_service = service_with_time(database, Arc::clone(&clock));
    let wrong_key_config: crate::config::SecretEncryptionConfig = serde_yaml::from_str(
        "encryption_key: '101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f'",
    )
    .unwrap();
    wrong_key_service.secret_encryption =
        Arc::new(SecretEncryptionService::from_config(&wrong_key_config));
    let PasswordLoginResult::SecondFactorRequired(wrong_key_challenge) = wrong_key_service
        .login_user_password(source(74), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("wrong encryption key must not bypass TOTP");
    };
    let code =
        cyder_domain::auth::generate_manager_totp_code("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP", NOW)
            .unwrap();
    assert_eq!(
        wrong_key_service
            .verify_user_totp_challenge(source(74), wrong_key_challenge.challenge, &code)
            .await
            .err(),
        Some(UserSessionError::Unavailable)
    );
    assert!(
        rows(
            database,
            "SELECT CAST(id AS TEXT) AS value FROM user_auth_session"
        )
        .is_empty()
    );
    let PasswordLoginResult::SecondFactorRequired(challenge) = service
        .login_user_password(source(70), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("TOTP required");
    };
    assert_eq!(
        service
            .verify_user_totp_challenge(source(71), challenge.challenge, &code)
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .verify_user_totp_challenge(source(70), challenge.challenge, &code)
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    let PasswordLoginResult::SecondFactorRequired(expiring) = service
        .login_user_password(source(70), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("TOTP required");
    };
    clock.store(NOW + 301, Ordering::SeqCst);
    assert_eq!(
        service
            .verify_user_totp_challenge(source(70), expiring.challenge, &code)
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    clock.store(NOW + 330, Ordering::SeqCst);
    let PasswordLoginResult::SecondFactorRequired(limited) = service
        .login_user_password(source(70), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("TOTP required");
    };
    for _ in 0..5 {
        assert_eq!(
            service
                .verify_user_totp_challenge(source(70), limited.challenge, "000000")
                .await
                .err(),
            Some(UserSessionError::Invalid)
        );
    }
    let code330 = cyder_domain::auth::generate_manager_totp_code(
        "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
        NOW + 330,
    )
    .unwrap();
    assert_eq!(
        service
            .verify_user_totp_challenge(source(70), limited.challenge, &code330)
            .await
            .err(),
        Some(UserSessionError::Busy)
    );
    clock.store(NOW + 390, Ordering::SeqCst);
    let code390 = cyder_domain::auth::generate_manager_totp_code(
        "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
        NOW + 390,
    )
    .unwrap();
    assert_eq!(
        service
            .verify_user_totp_challenge(source(70), limited.challenge, &code390)
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    let PasswordLoginResult::SecondFactorRequired(race) = service
        .login_user_password(source(70), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("TOTP required");
    };
    let (left, right) = tokio::join!(
        service.verify_user_totp_challenge(source(70), race.challenge, &code390),
        service.verify_user_totp_challenge(source(70), race.challenge, &code390),
    );
    assert_eq!(
        [left.is_ok(), right.is_ok()]
            .into_iter()
            .filter(|value| *value)
            .count(),
        1
    );
    assert_eq!(
        [left.err(), right.err()]
            .into_iter()
            .flatten()
            .filter(|error| *error == UserSessionError::Invalid)
            .count(),
        1
    );
    let PasswordLoginResult::SecondFactorRequired(replay) = service
        .login_user_password(source(70), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("TOTP required");
    };
    assert_eq!(
        service
            .verify_user_totp_challenge(source(70), replay.challenge, &code390)
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    let admin_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'",
    )[0]
    .parse::<i64>()
    .unwrap();
    assert_eq!(
        rows(
            database,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session WHERE user_id={admin_id}"
            )
        ),
        ["1"]
    );
    database.runtime().close_and_drain().await;
}

async fn assert_admin_recovery_replaces_codes_and_only_own_sessions(database: &TestDatabase) {
    candidate(database).await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let service = service_with_time(database, Arc::clone(&clock));
    let admin = admin_totp_login(&service, source(81), NOW).await;
    let admin_context = service.validate_access(&admin.access_token).await.unwrap();
    let prior_totp = cyder_database::user_auth::UserTotpRepository::load_enabled(
        &database.runtime(),
        admin_context.user_id,
    )
    .await
    .unwrap()
    .unwrap();
    let encrypted = service
        .secret_encryption
        .encrypt_current(
            crate::service::secret_encryption::SecretDomain::UserTotp(admin_context.user_id),
            &crate::service::secret_encryption::SensitiveSecret::new(
                "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP".into(),
            ),
        )
        .unwrap();
    let verifier = service
        .password_engine
        .hash(zeroize::Zeroizing::new("ABCD23456789ABCDEFGH".into()))
        .await
        .unwrap();
    let (idle, absolute) = service.session_times(NOW * 1000).unwrap();
    let snapshot = fixture::source_graph(database);
    let rollback = cyder_database::user_auth::UserTotpRepository::complete_setup(
        &database.runtime(),
        cyder_database::user_auth::CompleteTotpSetupInput {
            user_id: admin_context.user_id,
            expected_epoch: admin_context.credential_epoch,
            expected_step: Some(prior_totp.last_accepted_step),
            current_session_id: Some(admin_context.session_id),
            new_epoch: uuid::Uuid::new_v4().to_string(),
            secret_ciphertext: encrypted.ciphertext().to_vec(),
            secret_nonce: encrypted.nonce().to_vec(),
            secret_format_version: encrypted.format_version(),
            secret_key_fingerprint: encrypted.key_fingerprint().as_str().to_owned(),
            accepted_step: prior_totp.last_accepted_step + 1,
            recovery_codes: (0..10)
                .map(|_| cyder_database::user_auth::NewRecoveryCode {
                    code_id: "ABCD".into(),
                    code_verifier: verifier.to_string(),
                })
                .collect(),
            now_ms: (NOW) * 1000,
            session: service.new_session(idle, absolute),
        },
    )
    .await;
    assert!(rollback.is_err());
    assert_eq!(fixture::source_graph(database), snapshot);
    assert!(service.validate_access(&admin.access_token).await.is_ok());
    let bob = service
        .create_user(CreateLoginUser {
            username: "recovery_bob".into(),
            nickname: "Bob".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(b) = service
        .login_user_password(source(82), "recovery_bob", bob.password.expose())
        .await
        .unwrap()
    else {
        panic!("normal User");
    };
    assert_eq!(
        service
            .start_user_totp_recovery(
                source(82),
                "recovery_bob",
                bob.password.expose(),
                "ABCD23456789ABCDEFGH"
            )
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    let normalized = "ABCD23456789ABCDEFGH";
    let verifier = service
        .password_engine
        .hash(zeroize::Zeroizing::new(normalized.to_owned()))
        .await
        .unwrap();
    let admin_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'",
    )[0]
    .parse::<i64>()
    .unwrap();
    database.execute_batch(format!("INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier) VALUES({admin_id},'ABCD','{}')",verifier.as_str())).await.unwrap();
    assert_eq!(
        service
            .start_user_totp_recovery(
                source(81),
                "admin",
                "r103 synthetic manager password",
                "ABCD-0000-0000-0000-0000"
            )
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    let setup = service
        .start_user_totp_recovery(
            source(81),
            "admin",
            "r103 synthetic manager password",
            normalized,
        )
        .await
        .unwrap();
    assert!(!format!("{setup:?}").contains(setup.manual_secret.expose()));
    assert_eq!(
        service.validate_access(&admin.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .validate_access(&b.access_token)
            .await
            .unwrap()
            .user_id,
        bob.user_id
    );
    assert!(
        rows(
            database,
            "SELECT code_id AS value FROM user_totp_recovery_code WHERE code_id='ABCD'"
        )
        .is_empty()
    );
    clock.store(NOW + 30, Ordering::SeqCst);
    let next_code =
        cyder_domain::auth::generate_manager_totp_code(setup.manual_secret.expose(), NOW + 30)
            .unwrap();
    let completed = service
        .confirm_user_totp_setup(source(81), setup.challenge, &next_code)
        .await
        .unwrap();
    assert_eq!(completed.recovery_codes.len(), 10);
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp_recovery_code"
        ),
        ["10"]
    );
    assert!(rows(database,"SELECT code_id AS value FROM user_totp_recovery_code WHERE code_id='AB10' OR code_id='ABCD'").is_empty());
    assert_eq!(
        service
            .validate_access(&completed.tokens.access_token)
            .await
            .unwrap()
            .role,
        UserRole::Admin
    );
    assert_eq!(
        service
            .validate_access(&b.access_token)
            .await
            .unwrap()
            .user_id,
        bob.user_id
    );
    assert_eq!(
        service
            .start_user_totp_recovery(
                source(83),
                "admin",
                "r103 synthetic manager password",
                normalized
            )
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    database.runtime().close_and_drain().await;
}

async fn assert_preserved_legacy_totp_can_recover(database: &TestDatabase) {
    let mut case = fixture::Case::retained();
    case.totp = fixture::TotpCase::Undecryptable;
    fixture::install_current_upgrade_source(database, case).await;
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW * 1_000, CandidateFailure::None)
            .unwrap()
    );
    let mut startup =
        cyder_database::startup::StartupDatabaseConnection::establish_user_login_candidate_for_test(
            database.database_url(),
        )
        .unwrap();
    assert_eq!(
        crate::service::secret_encryption::prepare_user_totp_before_startup(
            &test_encryption_config(),
            &mut startup,
        )
        .unwrap()
        .state,
        crate::service::secret_encryption::ManagerTotpPreparationState::UnavailablePreserved
    );
    drop(startup);
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
        database.database_url(), std::time::Duration::from_secs(5), database.runtime().id_generator().as_ref(), AccountCurrency::Usd,
    ).expect("legacy recovery runs on the current production schema while retaining the old binding"));
    let service = service(database);
    let admin_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'",
    )[0]
    .parse::<i64>()
    .unwrap();
    let before =
        cyder_database::user_auth::UserTotpRepository::load_enabled(&database.runtime(), admin_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(before.binding_version, "LEGACY_MANAGER_V1");
    let normalized = "ABCD23456789ABCDEFGH";
    let verifier = service
        .password_engine
        .hash(zeroize::Zeroizing::new(normalized.to_owned()))
        .await
        .unwrap();
    database.execute_batch(format!("INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier) VALUES({admin_id},'ABCD','{}')",verifier.as_str())).await.unwrap();
    assert_eq!(
        service
            .start_user_totp_recovery(source(84), "admin", "wrong password 12345", normalized)
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .start_user_totp_recovery(
                source(84),
                "admin",
                "r103 synthetic manager password",
                "ABCD-0000-0000-0000-0000"
            )
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    assert_eq!(
        cyder_database::user_auth::UserTotpRepository::load_enabled(&database.runtime(), admin_id)
            .await
            .unwrap()
            .unwrap(),
        before
    );
    let setup = service
        .start_user_totp_recovery(
            source(84),
            "admin",
            "r103 synthetic manager password",
            normalized,
        )
        .await
        .unwrap();
    let code =
        cyder_domain::auth::generate_manager_totp_code(setup.manual_secret.expose(), NOW).unwrap();
    let completed = service
        .confirm_user_totp_setup(source(84), setup.challenge, &code)
        .await
        .unwrap();
    assert_eq!(completed.recovery_codes.len(), 10);
    let after =
        cyder_database::user_auth::UserTotpRepository::load_enabled(&database.runtime(), admin_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(after.binding_version, "USER_V1");
    assert_ne!(after.secret_ciphertext, before.secret_ciphertext);
    assert!(
        rows(
            database,
            "SELECT code_id AS value FROM user_totp_recovery_code WHERE code_id='ABCD'"
        )
        .is_empty()
    );
    assert_eq!(
        service
            .validate_access(&completed.tokens.access_token)
            .await
            .unwrap()
            .role,
        UserRole::Admin
    );
    database.runtime().close_and_drain().await;
}

async fn assert_self_totp_enrollment_keeps_approval_ownership(database: &TestDatabase) {
    let mut case = fixture::Case::retained();
    case.totp = fixture::TotpCase::Disabled;
    candidate_with_case(database, case).await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let service = service_with_time(database, Arc::clone(&clock));
    let PasswordLoginResult::Authenticated(admin) = service
        .login_user_password(source(91), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("disabled admin TOTP allows password login");
    };
    let approval = service
        .reauthenticate_user(
            source(91),
            &admin.access_token,
            UserReauthScope::TotpManage,
            UserReauthCredential::Password("r103 synthetic manager password"),
        )
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(admin_other_session) = service
        .login_user_password(source(95), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("second administrator session");
    };
    let ticket = service
        .reauthenticate_user_ticket(
            source(91),
            &admin.access_token,
            UserReauthScope::TotpManage,
            UserReauthCredential::Password("r103 synthetic manager password"),
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .consume_user_approval(
                &admin_other_session.access_token,
                UserReauthScope::TotpManage,
                ticket,
            )
            .await
            .err(),
        Some(UserSessionError::Forbidden)
    );
    assert!(
        service
            .consume_user_approval(&admin.access_token, UserReauthScope::TotpManage, ticket)
            .await
            .is_ok()
    );
    assert_eq!(
        service
            .consume_user_approval(&admin.access_token, UserReauthScope::TotpManage, ticket)
            .await
            .err(),
        Some(UserSessionError::Forbidden)
    );
    let setup = service
        .begin_user_totp_setup(source(91), &admin.access_token, &approval)
        .await
        .unwrap();
    assert!(!format!("{setup:?}").contains(setup.manual_secret.expose()));
    clock.store(NOW + 30, Ordering::SeqCst);
    let code =
        cyder_domain::auth::generate_manager_totp_code(setup.manual_secret.expose(), NOW + 30)
            .unwrap();
    let enrolled = service
        .confirm_user_totp_setup(source(91), setup.challenge, &code)
        .await
        .unwrap();
    assert_eq!(enrolled.recovery_codes.len(), 10);
    assert_eq!(
        service.validate_access(&admin.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .validate_access(&enrolled.tokens.access_token)
            .await
            .unwrap()
            .role,
        UserRole::Admin
    );
    assert_eq!(
        rows(database, "SELECT binding_version AS value FROM user_totp"),
        ["USER_V1"]
    );
    let PasswordLoginResult::SecondFactorRequired(_) = service
        .login_user_password(source(92), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("enrolled TOTP must require a challenge");
    };
    let ordinary = service
        .create_user(CreateLoginUser {
            username: "no_totp_user".into(),
            nickname: "User".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(user_tokens) = service
        .login_user_password(source(93), "no_totp_user", ordinary.password.expose())
        .await
        .unwrap()
    else {
        panic!("ordinary user");
    };
    assert_eq!(
        service
            .begin_user_totp_setup(source(93), &user_tokens.access_token, &approval)
            .await
            .err(),
        Some(UserSessionError::Forbidden)
    );
    let user_approval = service
        .reauthenticate_user(
            source(93),
            &user_tokens.access_token,
            UserReauthScope::TotpManage,
            UserReauthCredential::Password(ordinary.password.expose()),
        )
        .await
        .unwrap();
    let user_setup = service
        .begin_user_totp_setup(source(93), &user_tokens.access_token, &user_approval)
        .await
        .unwrap();
    assert!(
        user_setup
            .otpauth_uri
            .expose()
            .starts_with("otpauth://totp/Cyder:no_totp_user?")
    );
    assert_eq!(
        service
            .disable_user_totp(&user_tokens.access_token, &approval)
            .await
            .err(),
        Some(UserSessionError::Forbidden)
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp"
        ),
        ["1"]
    );
    clock.store(NOW + 60, Ordering::SeqCst);
    let replacement_approval_code =
        cyder_domain::auth::generate_manager_totp_code(setup.manual_secret.expose(), NOW + 60)
            .unwrap();
    let replacement_approval = service
        .reauthenticate_user(
            source(91),
            &enrolled.tokens.access_token,
            UserReauthScope::TotpManage,
            UserReauthCredential::Totp(&replacement_approval_code),
        )
        .await
        .unwrap();
    let replacement = service
        .begin_user_totp_setup(
            source(91),
            &enrolled.tokens.access_token,
            &replacement_approval,
        )
        .await
        .unwrap();
    clock.store(NOW + 90, Ordering::SeqCst);
    let replacement_code = cyder_domain::auth::generate_manager_totp_code(
        replacement.manual_secret.expose(),
        NOW + 90,
    )
    .unwrap();
    let replaced = service
        .confirm_user_totp_setup(source(91), replacement.challenge, &replacement_code)
        .await
        .unwrap();
    assert_eq!(replaced.recovery_codes.len(), 10);
    assert_eq!(
        service.validate_access(&enrolled.tokens.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp_recovery_code"
        ),
        ["10"]
    );
    clock.store(NOW + 120, Ordering::SeqCst);
    let disable_code = cyder_domain::auth::generate_manager_totp_code(
        replacement.manual_secret.expose(),
        NOW + 120,
    )
    .unwrap();
    let disable_approval = service
        .reauthenticate_user(
            source(91),
            &replaced.tokens.access_token,
            UserReauthScope::TotpManage,
            UserReauthCredential::Totp(&disable_code),
        )
        .await
        .unwrap();
    let disabled = service
        .disable_user_totp(&replaced.tokens.access_token, &disable_approval)
        .await
        .unwrap();
    assert_eq!(
        service.validate_access(&replaced.tokens.access_token).await,
        Err(UserSessionError::Invalid)
    );
    assert_eq!(
        service
            .validate_access(&disabled.access_token)
            .await
            .unwrap()
            .role,
        UserRole::Admin
    );
    assert!(
        rows(
            database,
            "SELECT CAST(user_id AS TEXT) AS value FROM user_totp"
        )
        .is_empty()
    );
    assert!(
        rows(
            database,
            "SELECT code_id AS value FROM user_totp_recovery_code"
        )
        .is_empty()
    );
    let PasswordLoginResult::Authenticated(_) = service
        .login_user_password(source(94), "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("disabled TOTP returns password login");
    };
    assert_eq!(
        service
            .validate_access(&user_tokens.access_token)
            .await
            .unwrap()
            .role,
        UserRole::User
    );
    database.runtime().close_and_drain().await;
}

#[test]
fn login_failure_buckets_are_bounded_and_do_not_share_accounts() {
    let mut protection = LoginProtection::default();
    for index in 1..=ACCOUNT_CAPACITY {
        protection.fail(SOURCE, Some(&format!("account_{index}")), NOW);
    }
    assert_eq!(protection.accounts.len(), ACCOUNT_CAPACITY);
    protection.fail(SOURCE, Some("extra_account"), NOW);
    assert_eq!(protection.accounts.len(), ACCOUNT_CAPACITY);
    assert_eq!(
        protection.check_account("extra_account", NOW),
        Err(PasswordLoginError::Busy)
    );
    assert_eq!(protection.check_account("account_1", NOW), Ok(()));
    for _ in 0..FAILURE_LIMIT - 1 {
        protection.fail(SOURCE, Some("account_1"), NOW);
    }
    assert_eq!(
        protection.check_account("account_1", NOW),
        Err(PasswordLoginError::RateLimited {
            retry_after: LOCK_SEC as u64
        })
    );
    assert_eq!(protection.check_account("account_2", NOW), Ok(()));
    assert_eq!(
        protection.precheck(SOURCE, NOW),
        Err(PasswordLoginError::RateLimited {
            retry_after: LOCK_SEC as u64
        })
    );
    assert_eq!(protection.precheck(source(50), NOW), Ok(()));
    protection.prune(NOW + WINDOW_SEC + LOCK_SEC);
    assert!(protection.accounts.is_empty());
    assert!(protection.sources.is_empty());

    let mut protection = LoginProtection::default();
    for n in 0..SOURCE_CAPACITY {
        let address = IpAddr::V4(Ipv4Addr::from((n as u32) + 1));
        protection.fail(address, None, NOW);
    }
    assert_eq!(protection.sources.len(), SOURCE_CAPACITY);
    assert_eq!(
        protection.precheck(source(100), NOW),
        Err(PasswordLoginError::Busy)
    );
}

#[test]
fn login_global_budget_rejects_overload_without_queueing() {
    let mut protection = LoginProtection::default();
    for _ in 0..GLOBAL_ATTEMPT_LIMIT {
        assert_eq!(protection.precheck(SOURCE, NOW), Ok(()));
    }
    assert_eq!(
        protection.precheck(SOURCE, NOW),
        Err(PasswordLoginError::RateLimited {
            retry_after: WINDOW_SEC as u64
        })
    );
    assert_eq!(protection.global_attempts.len(), GLOBAL_ATTEMPT_LIMIT);
    assert_eq!(protection.precheck(SOURCE, NOW + WINDOW_SEC), Ok(()));
}

#[test]
fn unknown_and_existing_usernames_have_the_same_account_limit() {
    let mut protection = LoginProtection::default();
    for username in ["existing_user", "unknown_user"] {
        for _ in 0..FAILURE_LIMIT {
            protection.fail(source(61), Some(username), NOW);
        }
        assert_eq!(
            protection.check_account(username, NOW),
            Err(PasswordLoginError::RateLimited {
                retry_after: LOCK_SEC as u64
            })
        );
    }
}

#[tokio::test]
async fn sqlite_shared_auth_uses_user_identity_and_password_cas() {
    let database = TestDatabase::new_sqlite_source16_default("shared-auth-login.sqlite").await;
    assert_login_and_mutation(&database).await;
}

#[tokio::test]
async fn sqlite_uninitialized_admin_bootstrap_is_atomic() {
    let database = TestDatabase::new_sqlite_source16_default("shared-auth-bootstrap.sqlite").await;
    assert_uninitialized_admin_bootstrap_uses_user_wallet_and_session(&database).await;
}

#[tokio::test]
async fn sqlite_lost_one_time_password_requires_reset() {
    let database =
        TestDatabase::new_sqlite_source16_default("shared-auth-publication.sqlite").await;
    assert_publication_failure_is_recoverable(&database).await;
}

#[tokio::test]
async fn sqlite_session_lifecycle_and_refresh_replay_are_user_scoped() {
    let database = TestDatabase::new_sqlite_source16_default("shared-auth-sessions.sqlite").await;
    assert_session_lifecycle_is_user_scoped(&database).await;
}

#[tokio::test]
async fn sqlite_password_change_admin_logout_and_reset_are_isolated() {
    let database =
        TestDatabase::new_sqlite_source16_default("shared-auth-session-change.sqlite").await;
    assert_password_change_and_admin_logout_are_isolated(&database).await;
}

#[tokio::test]
async fn sqlite_admin_totp_challenges_are_bound_and_single_use() {
    let database =
        TestDatabase::new_sqlite_source16_default("shared-auth-totp-challenges.sqlite").await;
    assert_admin_totp_challenges_are_bound_and_single_use(&database).await;
}

#[tokio::test]
async fn sqlite_admin_recovery_replaces_codes_and_only_own_sessions() {
    let database =
        TestDatabase::new_sqlite_source16_default("shared-auth-totp-recovery.sqlite").await;
    assert_admin_recovery_replaces_codes_and_only_own_sessions(&database).await;
}

#[tokio::test]
async fn sqlite_preserved_legacy_totp_can_recover() {
    let database =
        TestDatabase::new_sqlite_source16_default("shared-auth-legacy-totp-recovery.sqlite").await;
    assert_preserved_legacy_totp_can_recover(&database).await;
}

#[tokio::test]
async fn sqlite_self_totp_enrollment_keeps_approval_ownership() {
    let database =
        TestDatabase::new_sqlite_source16_default("shared-auth-totp-enroll.sqlite").await;
    assert_self_totp_enrollment_keeps_approval_ownership(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_shared_auth_uses_user_identity_and_password_cas() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_login_and_mutation(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_uninitialized_admin_bootstrap_is_atomic() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_uninitialized_admin_bootstrap_uses_user_wallet_and_session(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_lost_one_time_password_requires_reset() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_publication_failure_is_recoverable(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_session_lifecycle_and_refresh_replay_are_user_scoped() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_session_lifecycle_is_user_scoped(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_password_change_admin_logout_and_reset_are_isolated() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_password_change_and_admin_logout_are_isolated(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_admin_totp_challenges_are_bound_and_single_use() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_admin_totp_challenges_are_bound_and_single_use(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_admin_recovery_replaces_codes_and_only_own_sessions() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_admin_recovery_replaces_codes_and_only_own_sessions(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_preserved_legacy_totp_can_recover() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_preserved_legacy_totp_can_recover(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_self_totp_enrollment_keeps_approval_ownership() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_self_totp_enrollment_keeps_approval_ownership(&database).await;
}
