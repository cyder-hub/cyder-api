use super::*;
use cyder_database::user_auth::{UserSecurityMutationInput, UserTotpRepository};
use cyder_domain::user::ExpectedUserRevisions;

fn current_user_wallets(database: &TestDatabase) -> Vec<String> {
    rows(
        database,
        "SELECT u.username || ':' || a.currency_code || ':' || CAST(a.available_amount_picos AS TEXT) || ':' || CAST(a.consumed_amount_picos AS TEXT) || ':' || CAST(a.revision AS TEXT) AS value FROM users u JOIN credit_account a ON a.user_id=u.id ORDER BY u.username",
    )
}

struct Actor {
    username: String,
    password: String,
    tokens: UserAuthTokenPair,
}

async fn setup(database: &TestDatabase) -> (AuthService, Arc<AtomicI64>) {
    seed_options(
        database,
        fixture::Seed {
            totp: fixture::TotpSeed::Disabled,
            ..fixture::Seed::default()
        },
    )
    .await;
    let clock = Arc::new(AtomicI64::new(NOW));
    (service_with_time(database, clock.clone()), clock)
}
async fn actor(
    database: &TestDatabase,
    service: &AuthService,
    role: UserRole,
    name: &str,
    now: i64,
) -> Actor {
    let password = if role == UserRole::Admin {
        "synthetic manager password".to_owned()
    } else {
        let issued = service
            .create_user(CreateLoginUser {
                username: name.into(),
                nickname: name.into(),
                currency: Some(AccountCurrency::Usd),
                opening_balance_micros: 25,
            })
            .await
            .unwrap();
        if role == UserRole::Manager {
            UserAuthRepository::change_user_role(
                database,
                UserSecurityMutationInput {
                    user_id: issued.user_id,
                    expected: ExpectedUserRevisions {
                        revision: 0,
                        credential_revision: 1,
                    },
                    new_epoch: Uuid::new_v4().to_string(),
                    now_ms: now * 1000,
                },
                role,
            )
            .await
            .unwrap();
        }
        issued.password.expose().to_owned()
    };
    let username = if role == UserRole::Admin {
        "admin"
    } else {
        name
    }
    .to_owned();
    let PasswordLoginResult::Authenticated(tokens) = service
        .login_user_password(SOURCE, &username, &password)
        .await
        .unwrap()
    else {
        panic!("initial account is unbound")
    };
    Actor {
        username,
        password,
        tokens,
    }
}
fn code(secret: &str, clock: &AtomicI64) -> zeroize::Zeroizing<String> {
    let now = clock.fetch_add(30, Ordering::SeqCst) + 30;
    cyder_domain::auth::generate_totp_code(secret, now).unwrap()
}
async fn proof(
    service: &AuthService,
    actor: &Actor,
    scope: UserReauthScope,
    factor: Option<&str>,
    clock: &AtomicI64,
) -> UserReauthEvidence {
    let code = factor.map(|secret| code(secret, clock));
    let credential = match code.as_deref() {
        Some(code) => UserReauthCredential::Totp(code),
        None => UserReauthCredential::Password(&actor.password),
    };
    let ticket = service
        .reauthenticate_user_ticket(SOURCE, &actor.tokens.access_token, scope, credential)
        .await
        .unwrap();
    service
        .consume_user_approval(&actor.tokens.access_token, scope, ticket)
        .await
        .unwrap()
}
async fn login_bound(
    service: &AuthService,
    actor: &Actor,
    secret: &str,
    clock: &AtomicI64,
) -> UserAuthTokenPair {
    let PasswordLoginResult::SecondFactorRequired(challenge) = service
        .login_user_password(SOURCE, &actor.username, &actor.password)
        .await
        .unwrap()
    else {
        panic!("bound accounts always require TOTP")
    };
    assert_eq!(challenge.expires_in, 300);
    assert!(matches!(
        service
            .verify_user_totp_challenge(SOURCE, challenge.challenge, "bad-code")
            .await,
        Err(UserSessionError::Invalid)
    ));
    let code = code(secret, clock);
    let tokens = service
        .verify_user_totp_challenge(SOURCE, challenge.challenge, &code)
        .await
        .unwrap();
    assert!(matches!(
        service
            .verify_user_totp_challenge(SOURCE, challenge.challenge, &code)
            .await,
        Err(UserSessionError::Invalid)
    ));
    let PasswordLoginResult::SecondFactorRequired(replay) = service
        .login_user_password(SOURCE, &actor.username, &actor.password)
        .await
        .unwrap()
    else {
        panic!("replay challenge")
    };
    assert!(matches!(
        service
            .verify_user_totp_challenge(SOURCE, replay.challenge, &code)
            .await,
        Err(UserSessionError::Invalid)
    ));
    tokens
}

async fn lifecycle(database: &TestDatabase) {
    let (service, clock) = setup(database).await;
    // Record storage is unavailable throughout the complete three-identity
    // lifecycle. Approval, session, epoch, recovery-code and TOTP safeguards
    // still decide each business result.
    database.execute_batch(if database.database_url().starts_with("postgres") {
        "CREATE FUNCTION self_security_log_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic record failure'; END $$; CREATE TRIGGER self_security_log_fault BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION self_security_log_fault();"
    } else {
        "CREATE TRIGGER self_security_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic record failure'); END;"
    }).await.unwrap();
    for role in [UserRole::Admin, UserRole::Manager, UserRole::User] {
        let mut actor = actor(
            database,
            &service,
            role,
            &format!("totp_{}", role.as_str()),
            clock.load(Ordering::SeqCst),
        )
        .await;
        let id = service
            .validate_access(&actor.tokens.access_token)
            .await
            .unwrap()
            .user_id;
        let wallet = current_user_wallets(database);
        assert!(
            !service
                .user_totp_status(&actor.tokens.access_token)
                .await
                .unwrap()
        );
        for scope in [
            UserReauthScope::LogoutAll,
            UserReauthScope::ChangePassword,
            UserReauthScope::TotpManage,
        ] {
            proof(&service, &actor, scope, None, &clock).await;
        }
        if role != UserRole::Admin {
            for scope in [
                UserReauthScope::UserCreate,
                UserReauthScope::UserPasswordReset,
                UserReauthScope::UserRoleChange,
                UserReauthScope::UserTotpClear,
            ] {
                assert!(matches!(
                    service
                        .reauthenticate_user_ticket(
                            SOURCE,
                            &actor.tokens.access_token,
                            scope,
                            UserReauthCredential::Password(&actor.password)
                        )
                        .await,
                    Err(UserSessionError::Forbidden)
                ));
            }
        }
        if role == UserRole::User {
            assert!(matches!(
                service
                    .reauthenticate_user_ticket(
                        SOURCE,
                        &actor.tokens.access_token,
                        UserReauthScope::SecretGovernance,
                        UserReauthCredential::Password(&actor.password)
                    )
                    .await,
                Err(UserSessionError::Forbidden)
            ));
        }
        if role != UserRole::User {
            proof(
                &service,
                &actor,
                UserReauthScope::SecretGovernance,
                None,
                &clock,
            )
            .await;
        }
        let approval = proof(&service, &actor, UserReauthScope::TotpManage, None, &clock).await;
        let setup = service
            .begin_user_totp_setup(SOURCE, &actor.tokens.access_token, &approval)
            .await
            .unwrap();
        assert!(
            setup
                .otpauth_uri
                .expose()
                .starts_with(&format!("otpauth://totp/Cyder:{}?", actor.username))
        );
        let secret = setup.manual_secret.expose().to_owned();
        let enrolled = service
            .confirm_user_totp_setup(SOURCE, setup.challenge, &code(&secret, &clock))
            .await
            .unwrap();
        assert_eq!(enrolled.recovery_codes.len(), 10);
        assert!(matches!(
            service.validate_access(&actor.tokens.access_token).await,
            Err(UserSessionError::Invalid)
        ));
        actor.tokens = enrolled.tokens;
        assert!(
            service
                .user_totp_status(&actor.tokens.access_token)
                .await
                .unwrap()
        );
        assert_eq!(
            UserTotpRepository::load_enabled(database, id)
                .await
                .unwrap()
                .unwrap()
                .user_id,
            id
        );
        assert!(matches!(
            service
                .reauthenticate_user_ticket(
                    SOURCE,
                    &actor.tokens.access_token,
                    UserReauthScope::TotpManage,
                    UserReauthCredential::Password(&actor.password)
                )
                .await,
            Err(UserSessionError::SecondFactorRequired)
        ));
        let PasswordLoginResult::SecondFactorRequired(expired) = service
            .login_user_password(SOURCE, &actor.username, &actor.password)
            .await
            .unwrap()
        else {
            panic!("expiring login challenge")
        };
        clock.fetch_add(301, Ordering::SeqCst);
        assert!(matches!(
            service
                .verify_user_totp_challenge(SOURCE, expired.challenge, &code(&secret, &clock))
                .await,
            Err(UserSessionError::Invalid)
        ));
        actor.tokens = login_bound(&service, &actor, &secret, &clock).await;
        assert_eq!(
            service
                .validate_access(&actor.tokens.access_token)
                .await
                .unwrap()
                .role,
            role
        );
        let next_password = format!("new synthetic {} password 123", role.as_str());
        assert!(matches!(
            service
                .change_own_password(&actor.tokens.access_token, &actor.password, &next_password)
                .await,
            Err(UserSessionError::SecondFactorRequired)
        ));
        let approval = proof(
            &service,
            &actor,
            UserReauthScope::ChangePassword,
            Some(&secret),
            &clock,
        )
        .await;
        actor.tokens = service
            .change_own_password_after_reauth(
                &actor.tokens.access_token,
                &actor.password,
                &next_password,
                Some(approval),
            )
            .await
            .unwrap();
        actor.password = next_password;
        let approval = proof(
            &service,
            &actor,
            UserReauthScope::TotpManage,
            Some(&secret),
            &clock,
        )
        .await;
        let expired_setup = service
            .begin_user_totp_setup(SOURCE, &actor.tokens.access_token, &approval)
            .await
            .unwrap();
        clock.fetch_add(301, Ordering::SeqCst);
        assert!(matches!(
            service
                .confirm_user_totp_setup(
                    SOURCE,
                    expired_setup.challenge,
                    &code(expired_setup.manual_secret.expose(), &clock)
                )
                .await,
            Err(UserSessionError::Invalid)
        ));
        assert!(
            service
                .user_totp_status(&actor.tokens.access_token)
                .await
                .unwrap()
        );
        let approval = proof(
            &service,
            &actor,
            UserReauthScope::TotpManage,
            Some(&secret),
            &clock,
        )
        .await;
        let replacement = service
            .begin_user_totp_setup(SOURCE, &actor.tokens.access_token, &approval)
            .await
            .unwrap();
        let new_secret = replacement.manual_secret.expose().to_owned();
        let replaced = service
            .confirm_user_totp_setup(SOURCE, replacement.challenge, &code(&new_secret, &clock))
            .await
            .unwrap();
        actor.tokens = replaced.tokens;
        assert_eq!(replaced.recovery_codes.len(), 10);
        let recovery_code = replaced.recovery_codes[0].expose().to_owned();
        assert!(matches!(
            service
                .start_user_totp_recovery(
                    SOURCE,
                    "unknown_account",
                    &actor.password,
                    &recovery_code
                )
                .await,
            Err(UserSessionError::Invalid)
        ));
        let recovery = service
            .start_user_totp_recovery(SOURCE, &actor.username, &actor.password, &recovery_code)
            .await
            .unwrap();
        assert!(matches!(
            service.validate_access(&actor.tokens.access_token).await,
            Err(UserSessionError::Invalid)
        ));
        assert_eq!(
            UserTotpRepository::recovery_codes(database, id)
                .await
                .unwrap()
                .len(),
            9
        );
        assert!(matches!(
            service
                .start_user_totp_recovery(SOURCE, &actor.username, &actor.password, &recovery_code)
                .await,
            Err(UserSessionError::Invalid)
        ));
        let recovered_secret = recovery.manual_secret.expose().to_owned();
        let recovered = service
            .confirm_user_totp_setup(SOURCE, recovery.challenge, &code(&recovered_secret, &clock))
            .await
            .unwrap();
        actor.tokens = recovered.tokens;
        assert_eq!(recovered.recovery_codes.len(), 10);
        actor.tokens = login_bound(&service, &actor, &recovered_secret, &clock).await;
        let approval = proof(
            &service,
            &actor,
            UserReauthScope::TotpManage,
            Some(&recovered_secret),
            &clock,
        )
        .await;
        actor.tokens = service
            .disable_user_totp(&actor.tokens.access_token, &approval)
            .await
            .unwrap();
        assert!(
            !service
                .user_totp_status(&actor.tokens.access_token)
                .await
                .unwrap()
        );
        assert!(
            UserTotpRepository::load_enabled(database, id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            UserTotpRepository::recovery_codes(database, id)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(current_user_wallets(database), wallet);
        let approval = proof(&service, &actor, UserReauthScope::LogoutAll, None, &clock).await;
        assert!(
            service
                .logout_all_user_after_reauth(&actor.tokens.access_token, &approval)
                .await
                .unwrap()
                > 0
        );
        assert!(matches!(
            service.validate_access(&actor.tokens.access_token).await,
            Err(UserSessionError::Invalid)
        ));
        let PasswordLoginResult::Authenticated(tokens) = service
            .login_user_password(SOURCE, &actor.username, &actor.password)
            .await
            .unwrap()
        else {
            panic!("disabled TOTP returns ordinary password login")
        };
        assert_eq!(
            service
                .validate_access(&tokens.access_token)
                .await
                .unwrap()
                .role,
            role
        );
    }
}

#[tokio::test]
async fn sqlite_three_roles_self_totp_full_lifecycle_and_scope_matrix() {
    let database = TestDatabase::new_sqlite_default("three-role-totp.sqlite").await;
    lifecycle(&database).await;
    database.runtime().close_and_drain().await;
}

async fn interleavings(database: &TestDatabase) {
    let (service, clock) = setup(database).await;
    for role in [UserRole::Manager, UserRole::User] {
        let mut actor = actor(
            database,
            &service,
            role,
            &format!("interleave_{}", role.as_str()),
            clock.load(Ordering::SeqCst),
        )
        .await;
        let id = service
            .validate_access(&actor.tokens.access_token)
            .await
            .unwrap()
            .user_id;
        let approval = proof(&service, &actor, UserReauthScope::TotpManage, None, &clock).await;
        let setup = service
            .begin_user_totp_setup(SOURCE, &actor.tokens.access_token, &approval)
            .await
            .unwrap();
        let secret = setup.manual_secret.expose().to_owned();
        let enrolled = service
            .confirm_user_totp_setup(SOURCE, setup.challenge, &code(&secret, &clock))
            .await
            .unwrap();
        actor.tokens = enrolled.tokens;
        let PasswordLoginResult::SecondFactorRequired(before_reset) = service
            .login_user_password(SOURCE, &actor.username, &actor.password)
            .await
            .unwrap()
        else {
            panic!("bound login before reset")
        };
        let credential = UserAuthRepository::load(database, id).await.unwrap();
        let binding = UserTotpRepository::load_enabled(database, id)
            .await
            .unwrap();
        let reset = service
            .reset_user_password(ResetUserPassword {
                user_id: id,
                expected_credential_revision: credential.credential_revision(),
            })
            .await
            .unwrap();
        assert_eq!(
            UserTotpRepository::load_enabled(database, id)
                .await
                .unwrap(),
            binding,
            "administrator reset retains the binding"
        );
        actor.password = reset.password.expose().to_owned();
        let unused = code(&secret, &clock);
        assert!(matches!(
            service
                .verify_user_totp_challenge(SOURCE, before_reset.challenge, &unused)
                .await,
            Err(UserSessionError::Invalid)
        ));
        let PasswordLoginResult::SecondFactorRequired(after_reset) = service
            .login_user_password(SOURCE, &actor.username, &actor.password)
            .await
            .unwrap()
        else {
            panic!("new password still requires TOTP")
        };
        actor.tokens = service
            .verify_user_totp_challenge(SOURCE, after_reset.challenge, &unused)
            .await
            .unwrap();
        let approval = proof(
            &service,
            &actor,
            UserReauthScope::TotpManage,
            Some(&secret),
            &clock,
        )
        .await;
        let pending_setup = service
            .begin_user_totp_setup(SOURCE, &actor.tokens.access_token, &approval)
            .await
            .unwrap();
        let PasswordLoginResult::SecondFactorRequired(pending_login) = service
            .login_user_password(SOURCE, &actor.username, &actor.password)
            .await
            .unwrap()
        else {
            panic!("pending login")
        };
        let pending_recovery = service
            .start_user_totp_recovery(
                SOURCE,
                &actor.username,
                &actor.password,
                enrolled.recovery_codes[0].expose(),
            )
            .await
            .unwrap();
        let credential = UserAuthRepository::load(database, id).await.unwrap();
        let revision = rows(
            database,
            &format!("SELECT CAST(revision AS TEXT) AS value FROM users WHERE id={id}"),
        )[0]
        .parse()
        .unwrap();
        let next = if role == UserRole::Manager {
            UserRole::User
        } else {
            UserRole::Manager
        };
        let retained = UserTotpRepository::load_enabled(database, id)
            .await
            .unwrap();
        let now = clock.load(Ordering::SeqCst);
        UserAuthRepository::change_user_role(
            database,
            UserSecurityMutationInput {
                user_id: id,
                expected: ExpectedUserRevisions {
                    revision,
                    credential_revision: credential.credential_revision(),
                },
                new_epoch: Uuid::new_v4().to_string(),
                now_ms: now * 1000,
            },
            next,
        )
        .await
        .unwrap();
        assert_eq!(
            UserTotpRepository::load_enabled(database, id)
                .await
                .unwrap(),
            retained
        );
        assert!(matches!(
            service
                .verify_user_totp_challenge(SOURCE, pending_login.challenge, &code(&secret, &clock))
                .await,
            Err(UserSessionError::Invalid)
        ));
        for challenge in [pending_setup, pending_recovery] {
            assert!(matches!(
                service
                    .confirm_user_totp_setup(
                        SOURCE,
                        challenge.challenge,
                        &code(challenge.manual_secret.expose(), &clock)
                    )
                    .await,
                Err(UserSessionError::Invalid)
            ));
        }
        actor.tokens = login_bound(&service, &actor, &secret, &clock).await;
        assert_eq!(
            service
                .validate_access(&actor.tokens.access_token)
                .await
                .unwrap()
                .role,
            next
        );
        let approval = proof(
            &service,
            &actor,
            UserReauthScope::TotpManage,
            Some(&secret),
            &clock,
        )
        .await;
        let pending_setup = service
            .begin_user_totp_setup(SOURCE, &actor.tokens.access_token, &approval)
            .await
            .unwrap();
        let PasswordLoginResult::SecondFactorRequired(pending_login) = service
            .login_user_password(SOURCE, &actor.username, &actor.password)
            .await
            .unwrap()
        else {
            panic!("pending disabled login")
        };
        database.execute_batch(format!("UPDATE users SET is_enabled=FALSE,revision=revision+1,updated_at=updated_at+1,credential_epoch='{}' WHERE id={id}",Uuid::new_v4())).await.unwrap();
        assert!(
            UserTotpRepository::load_enabled(database, id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            service
                .login_user_password(SOURCE, &actor.username, &actor.password)
                .await,
            Err(UserSessionError::Invalid)
        ));
        assert!(matches!(
            service
                .verify_user_totp_challenge(SOURCE, pending_login.challenge, &code(&secret, &clock))
                .await,
            Err(UserSessionError::Invalid)
        ));
        assert!(matches!(
            service
                .confirm_user_totp_setup(
                    SOURCE,
                    pending_setup.challenge,
                    &code(pending_setup.manual_secret.expose(), &clock)
                )
                .await,
            Err(UserSessionError::Invalid)
        ));
        assert!(matches!(
            service
                .start_user_totp_recovery(
                    SOURCE,
                    &actor.username,
                    &actor.password,
                    enrolled.recovery_codes[1].expose()
                )
                .await,
            Err(UserSessionError::Invalid)
        ));
        assert_eq!(
            rows(
                database,
                &format!(
                    "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp_recovery_code WHERE user_id={id}"
                )
            ),
            ["9"]
        );
    }
}

async fn recovery_races(database: &TestDatabase) {
    let (service, clock) = setup(database).await;
    for role in [UserRole::Manager, UserRole::User] {
        let mut actor = actor(
            database,
            &service,
            role,
            &format!("recovery_race_{}", role.as_str()),
            clock.load(Ordering::SeqCst),
        )
        .await;
        let id = service
            .validate_access(&actor.tokens.access_token)
            .await
            .unwrap()
            .user_id;
        let approval = proof(&service, &actor, UserReauthScope::TotpManage, None, &clock).await;
        let setup = service
            .begin_user_totp_setup(SOURCE, &actor.tokens.access_token, &approval)
            .await
            .unwrap();
        let enrolled = service
            .confirm_user_totp_setup(
                SOURCE,
                setup.challenge,
                &code(setup.manual_secret.expose(), &clock),
            )
            .await
            .unwrap();
        actor.tokens = enrolled.tokens;
        let recovery_code = enrolled.recovery_codes[0].expose();
        let (one, two) = tokio::join!(
            service.start_user_totp_recovery(
                source(111),
                &actor.username,
                &actor.password,
                recovery_code
            ),
            service.start_user_totp_recovery(
                source(112),
                &actor.username,
                &actor.password,
                recovery_code
            )
        );
        assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
        assert_eq!(
            UserTotpRepository::recovery_codes(database, id)
                .await
                .unwrap()
                .len(),
            9
        );
        let (winning_source, setup) = match (one, two) {
            (Ok(setup), Err(UserSessionError::Invalid | UserSessionError::Busy)) => {
                (source(111), setup)
            }
            (Err(UserSessionError::Invalid | UserSessionError::Busy), Ok(setup)) => {
                (source(112), setup)
            }
            (one, two) => panic!(
                "recovery results: {:?} / {:?}",
                one.as_ref().err(),
                two.as_ref().err()
            ),
        };
        // One password worker may reject concurrent verification before SQL.
        // Exercise the atomic consumption race independently with an unused
        // code already verified from this User's controlled enrollment.
        let credential = UserAuthRepository::load(database, id).await.unwrap();
        let (code_id, _) =
            cyder_domain::auth::normalize_totp_recovery_code(enrolled.recovery_codes[1].expose())
                .unwrap();
        let row = UserTotpRepository::recovery_codes(database, id)
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.code_id == code_id)
            .unwrap();
        let (first, second) = tokio::join!(
            cyder_database::user_auth::UserRecoveryRepository::consume_and_revoke(
                database,
                id,
                credential.credential_epoch(),
                &row.code_id,
                &row.code_verifier,
                clock.load(Ordering::SeqCst)
            ),
            cyder_database::user_auth::UserRecoveryRepository::consume_and_revoke(
                database,
                id,
                credential.credential_epoch(),
                &row.code_id,
                &row.code_verifier,
                clock.load(Ordering::SeqCst)
            )
        );
        assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
        for error in [first.err(), second.err()].into_iter().flatten() {
            assert!(
                matches!(
                    error,
                    cyder_database::user_auth::UserRecoveryRepositoryError::CodeConflict
                ),
                "{error}"
            );
        }
        assert_eq!(
            UserTotpRepository::recovery_codes(database, id)
                .await
                .unwrap()
                .len(),
            8
        );
        assert!(matches!(
            service.validate_access(&actor.tokens.access_token).await,
            Err(UserSessionError::Invalid)
        ));
        let recovered = service
            .confirm_user_totp_setup(
                winning_source,
                setup.challenge,
                &code(setup.manual_secret.expose(), &clock),
            )
            .await
            .unwrap();
        assert_eq!(
            service
                .validate_access(&recovered.tokens.access_token)
                .await
                .unwrap()
                .user_id,
            id
        );
        assert_eq!(
            service
                .validate_access(&recovered.tokens.access_token)
                .await
                .unwrap()
                .role,
            role
        );
        assert_eq!(
            UserTotpRepository::recovery_codes(database, id)
                .await
                .unwrap()
                .len(),
            10
        );
    }
}

macro_rules! case {
    ($sqlite:ident,$pg:ident,$body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let database =
                TestDatabase::new_sqlite_default(concat!(stringify!($sqlite), ".sqlite")).await;
            $body(&database).await;
            database.runtime().close_and_drain().await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL resource; run serially"]
        async fn $pg() {
            let _resource = OwnedPostgres::new();
            let database = TestDatabase::new_postgres(_resource.url()).await;
            $body(&database).await;
            database.runtime().close_and_drain().await;
        }
    };
}
case!(
    sqlite_totp_password_reset_role_change_disable_reject_stale_challenges,
    postgres17_totp_password_reset_role_change_disable_reject_stale_challenges,
    interleavings
);
case!(
    sqlite_totp_recovery_code_concurrency_has_one_winner,
    postgres17_totp_recovery_code_concurrency_has_one_winner,
    recovery_races
);
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL resource; run serially"]
async fn postgres17_three_roles_self_totp_full_lifecycle_and_scope_matrix() {
    let _resource = OwnedPostgres::new();
    let database = TestDatabase::new_postgres(_resource.url()).await;
    lifecycle(&database).await;
    database.runtime().close_and_drain().await;
}

async fn startup_rotation_authenticates_all_roles(database: &TestDatabase) {
    let (auth, clock) = setup(database).await;
    let mut actors = Vec::new();
    for role in [UserRole::Admin, UserRole::Manager, UserRole::User] {
        let mut actor = actor(
            database,
            &auth,
            role,
            &format!("rotation_{}", role.as_str()),
            clock.load(Ordering::SeqCst),
        )
        .await;
        let approval = proof(&auth, &actor, UserReauthScope::TotpManage, None, &clock).await;
        let draft = auth
            .begin_user_totp_setup(SOURCE, &actor.tokens.access_token, &approval)
            .await
            .unwrap();
        let secret = draft.manual_secret.expose().to_owned();
        let completed = auth
            .confirm_user_totp_setup(SOURCE, draft.challenge, &code(&secret, &clock))
            .await
            .unwrap();
        actor.tokens = completed.tokens;
        actors.push((actor, secret, role));
    }
    let before = snapshot(database);
    let cfg:crate::config::SecretEncryptionConfig=serde_yaml::from_str(&format!("encryption_key: '101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f'\nprevious_encryption_key: '{ENCRYPTION_KEY}'\n")).unwrap();
    let summary = crate::service::secret_encryption::prepare_secrets_before_startup(
        &cfg,
        &mut database.startup_connection(),
    )
    .unwrap();
    assert_eq!(
        summary.user_totp.state,
        crate::service::secret_encryption::UserTotpPreparationState::Rotated
    );
    assert!(!cfg.has_previous_encryption_key());
    let after = snapshot(database);
    for (table, old) in before {
        if table != "user_totp" {
            assert_eq!(after[&table], old, "{table}");
        }
    }
    let login_clock = Arc::clone(&clock);
    let current = AuthService::with_clock(
        database.runtime(),
        AccountCurrency::Usd,
        Arc::new(|_| Box::pin(async { Ok(()) })),
        JWT_ROOT,
        Arc::new(SecretEncryptionService::from_config(&cfg)),
        Arc::new(move || login_clock.load(Ordering::SeqCst)),
    );
    for (actor, secret, role) in actors {
        let old_context = current
            .validate_access(&actor.tokens.access_token)
            .await
            .unwrap();
        let tokens = login_bound(&current, &actor, &secret, &clock).await;
        let context = current.validate_access(&tokens.access_token).await.unwrap();
        assert_eq!(context.user_id, old_context.user_id);
        assert_eq!(context.role, role);
        assert_eq!(context.credential_epoch, old_context.credential_epoch);
        let PasswordLoginResult::SecondFactorRequired(challenge) = auth
            .login_user_password(SOURCE, &actor.username, &actor.password)
            .await
            .unwrap()
        else {
            panic!("TOTP required")
        };
        assert_eq!(
            auth.verify_user_totp_challenge(SOURCE, challenge.challenge, &code(&secret, &clock))
                .await
                .err(),
            Some(UserSessionError::Unavailable)
        );
    }
}
case!(
    sqlite_rotation_authenticates_all_roles,
    postgres_rotation_authenticates_all_roles,
    startup_rotation_authenticates_all_roles
);
