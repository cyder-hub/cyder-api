use super::*;
use crate::service::auth::{UserSecurityCommand, UserSecurityMutationError};
use cyder_database::user_auth::UserSecurityMutationInput;
use cyder_domain::user::ExpectedUserRevisions;
use std::sync::atomic::AtomicUsize;

async fn setup(database: &TestDatabase) -> (AuthService, UserAuthTokenPair, Arc<AtomicI64>) {
    candidate_with_case(
        database,
        fixture::Case {
            totp: fixture::TotpCase::Disabled,
            ..fixture::Case::retained()
        },
    )
    .await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let service = service_with_time(database, clock.clone());
    let PasswordLoginResult::Authenticated(admin) = service
        .login_user_password(SOURCE, "admin", "r103 synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("admin plain login")
    };
    (service, admin, clock)
}

async fn target(service: &AuthService, name: &str) -> (IssuedUserPassword, UserAuthTokenPair) {
    let issued = service
        .create_user(CreateLoginUser {
            username: name.into(),
            nickname: name.into(),
            currency: Some(AccountCurrency::Usd),
            opening_balance_micros: 25,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(tokens) = service
        .login_user_password(SOURCE, name, issued.password.expose())
        .await
        .unwrap()
    else {
        panic!("target login")
    };
    (issued, tokens)
}
async fn ticket(service: &AuthService, admin: &UserAuthTokenPair, scope: UserReauthScope) -> Uuid {
    service
        .reauthenticate_user_ticket(
            SOURCE,
            &admin.access_token,
            scope,
            UserReauthCredential::Password("r103 synthetic manager password"),
        )
        .await
        .unwrap()
}
fn expected(revision: i64, credential_revision: i64) -> ExpectedUserRevisions {
    ExpectedUserRevisions {
        revision,
        credential_revision,
    }
}
fn input(id: i64, revision: i64, credential_revision: i64) -> UserSecurityMutationInput {
    UserSecurityMutationInput {
        user_id: id,
        expected: expected(revision, credential_revision),
        new_epoch: Uuid::new_v4().to_string(),
        now_ms: NOW * 1000,
    }
}

async fn commands(database: &TestDatabase) {
    let (service, admin, _) = setup(database).await;
    let (issued, old) = target(&service, "security_commands").await;
    let original_verifier = UserAuthRepository::load(database, issued.user_id)
        .await
        .unwrap()
        .password_verifier()
        .unwrap()
        .to_owned();
    let old_context = service.validate_access(&old.access_token).await.unwrap();
    let old_approval = UserReauthEvidence::after_verified_secondary_factor(
        &old_context,
        UserReauthScope::TotpManage,
        NOW,
    )
    .unwrap();
    let approval_id = Uuid::new_v4();
    service
        .reauth_approvals
        .lock()
        .unwrap()
        .insert(approval_id, old_approval);
    let login_id = Uuid::new_v4();
    service.totp_challenges.lock().unwrap().insert(
        login_id,
        UserTotpChallenge {
            verified: PasswordAuthenticatedUser {
                user_id: issued.user_id,
                role: UserRole::User,
                credential_epoch: old_context.credential_epoch.clone(),
                credential_revision: 1,
            },
            source: SOURCE,
            expires_at: NOW + 300,
            attempts: 0,
        },
    );
    let setup_challenge = service
        .insert_totp_setup_challenge(
            issued.user_id,
            &old_context.username,
            old_context.credential_epoch.clone(),
            None,
            Some(old_context.session_id),
            SOURCE,
        )
        .unwrap();
    let recovery_challenge = service
        .insert_totp_setup_challenge(
            issued.user_id,
            &old_context.username,
            old_context.credential_epoch.clone(),
            None,
            None,
            SOURCE,
        )
        .unwrap();
    let wrong_scope = ticket(&service, &admin, UserReauthScope::UserTotpClear).await;
    assert!(matches!(
        service
            .mutate_user_security(
                &admin.access_token,
                wrong_scope,
                issued.user_id,
                expected(0, 1),
                UserSecurityCommand::ChangeRole(UserRole::Manager)
            )
            .await,
        Err(UserSecurityMutationError::Authorization(
            UserSessionError::Forbidden
        ))
    ));
    let denied = service
        .mutate_user_security(
            &old.access_token,
            Uuid::new_v4(),
            issued.user_id,
            expected(0, 1),
            UserSecurityCommand::ChangeRole(UserRole::Manager),
        )
        .await;
    assert!(matches!(
        denied,
        Err(UserSecurityMutationError::Authorization(
            UserSessionError::Forbidden
        ))
    ));
    let promoted = service
        .mutate_user_security(
            &admin.access_token,
            ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
            issued.user_id,
            expected(0, 1),
            UserSecurityCommand::ChangeRole(UserRole::Manager),
        )
        .await
        .unwrap();
    assert_eq!(
        (
            promoted.changed,
            promoted.revision,
            promoted.credential_revision,
            promoted.revoked_sessions
        ),
        (true, 1, 2, 1)
    );
    assert!(matches!(
        service.validate_access(&old.access_token).await,
        Err(UserSessionError::Invalid)
    ));
    assert!(matches!(
        service.access_for_mediator(&old.mediator_token).await,
        Err(UserSessionError::Invalid)
    ));
    assert!(matches!(
        service.refresh_with_token(&old.refresh_token).await,
        Err(UserSessionError::Invalid)
    ));
    assert!(
        !service
            .reauth_approvals
            .lock()
            .unwrap()
            .contains_key(&approval_id)
    );
    assert!(
        !service
            .totp_challenges
            .lock()
            .unwrap()
            .contains_key(&login_id)
    );
    for challenge in [setup_challenge.challenge, recovery_challenge.challenge] {
        assert!(
            !service
                .totp_setup_challenges
                .lock()
                .unwrap()
                .contains_key(&challenge)
        );
    }
    assert!(matches!(
        service
            .verify_user_totp_challenge(SOURCE, login_id, "123456")
            .await,
        Err(UserSessionError::Invalid)
    ));
    for challenge in [setup_challenge.challenge, recovery_challenge.challenge] {
        assert!(matches!(
            service
                .confirm_user_totp_setup(SOURCE, challenge, "123456")
                .await,
            Err(UserSessionError::Invalid)
        ));
    }
    let PasswordLoginResult::Authenticated(fresh) = service
        .login_user_password(SOURCE, "security_commands", issued.password.expose())
        .await
        .unwrap()
    else {
        panic!("fresh manager login")
    };
    assert_eq!(
        service
            .validate_access(&fresh.access_token)
            .await
            .unwrap()
            .role,
        UserRole::Manager
    );
    let no_op = service
        .mutate_user_security(
            &admin.access_token,
            ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
            issued.user_id,
            expected(1, 2),
            UserSecurityCommand::ChangeRole(UserRole::Manager),
        )
        .await
        .unwrap();
    assert!(!no_op.changed);
    assert_eq!(no_op.revoked_sessions, 0);
    service.validate_access(&fresh.access_token).await.unwrap();
    for versions in [expected(0, 2), expected(1, 1)] {
        assert!(matches!(
            service
                .mutate_user_security(
                    &admin.access_token,
                    ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
                    issued.user_id,
                    versions,
                    UserSecurityCommand::ChangeRole(UserRole::Manager)
                )
                .await,
            Err(UserSecurityMutationError::Repository(
                UserAuthRepositoryError::UserRevisionConflict
                    | UserAuthRepositoryError::CredentialRevisionConflict
            ))
        ));
    }
    assert!(matches!(
        service
            .mutate_user_security(
                &fresh.access_token,
                Uuid::new_v4(),
                issued.user_id,
                expected(1, 2),
                UserSecurityCommand::ClearTotp
            )
            .await,
        Err(UserSecurityMutationError::Authorization(
            UserSessionError::Forbidden
        ))
    ));
    let demoted = service
        .mutate_user_security(
            &admin.access_token,
            ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
            issued.user_id,
            expected(1, 2),
            UserSecurityCommand::ChangeRole(UserRole::User),
        )
        .await
        .unwrap();
    assert_eq!((demoted.revision, demoted.credential_revision), (2, 3));
    assert!(matches!(
        service.validate_access(&fresh.access_token).await,
        Err(UserSessionError::Invalid)
    ));
    assert_eq!(
        UserAuthRepository::load(database, issued.user_id)
            .await
            .unwrap()
            .password_verifier(),
        Some(original_verifier.as_str())
    );
}

async fn epoch_completion(database: &TestDatabase) {
    let (mut service, admin, _) = setup(database).await;
    let actor_user_id = service
        .validate_access(&admin.access_token)
        .await
        .unwrap()
        .user_id;
    let (issued, _) = target(&service, "security_epoch").await;
    let first = UserAuthRepository::change_user_role(
        database,
        input(issued.user_id, 0, 1),
        UserRole::Manager,
    )
    .await
    .unwrap();
    let intermediate = UserAuthRepository::load(database, issued.user_id)
        .await
        .unwrap();
    let setup_intermediate = service
        .insert_totp_setup_challenge(
            issued.user_id,
            &cyder_domain::user::Username::parse("security_epoch").unwrap(),
            intermediate.credential_epoch().into(),
            None,
            None,
            SOURCE,
        )
        .unwrap();
    let second =
        UserAuthRepository::change_user_role(database, input(issued.user_id, 1, 2), UserRole::User)
            .await
            .unwrap();
    let newest = UserAuthRepository::load(database, issued.user_id)
        .await
        .unwrap();
    let setup_new = service
        .insert_totp_setup_challenge(
            issued.user_id,
            &cyder_domain::user::Username::parse("security_epoch").unwrap(),
            newest.credential_epoch().into(),
            None,
            None,
            SOURCE,
        )
        .unwrap();
    service
        .complete_user_security_mutation(
            actor_user_id,
            UserSecurityCommand::ChangeRole(UserRole::Manager),
            first,
        )
        .await
        .unwrap();
    assert!(
        service
            .totp_setup_challenges
            .lock()
            .unwrap()
            .contains_key(&setup_new.challenge)
    );
    assert!(
        service
            .totp_setup_challenges
            .lock()
            .unwrap()
            .contains_key(&setup_intermediate.challenge)
    );
    service
        .complete_user_security_mutation(
            actor_user_id,
            UserSecurityCommand::ChangeRole(UserRole::User),
            second,
        )
        .await
        .unwrap();
    assert!(
        service
            .totp_setup_challenges
            .lock()
            .unwrap()
            .contains_key(&setup_new.challenge)
    );
    assert!(
        !service
            .totp_setup_challenges
            .lock()
            .unwrap()
            .contains_key(&setup_intermediate.challenge)
    );
    let publish_calls = Arc::new(AtomicUsize::new(0));
    let counted = publish_calls.clone();
    service.publish_user = Arc::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err("synthetic publication fault".into()) })
    });
    let committed = service
        .mutate_user_security(
            &admin.access_token,
            ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
            issued.user_id,
            expected(2, 3),
            UserSecurityCommand::ChangeRole(UserRole::Manager),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(committed,UserSecurityMutationError::CommittedButUnpublished { result } if result.changed && result.revision==3 && result.credential_revision==4)
    );
    assert_eq!(publish_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        UserAuthRepository::load(database, issued.user_id)
            .await
            .unwrap()
            .role(),
        UserRole::Manager
    );
    let no_op = service
        .mutate_user_security(
            &admin.access_token,
            ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
            issued.user_id,
            expected(3, 4),
            UserSecurityCommand::ChangeRole(UserRole::Manager),
        )
        .await
        .unwrap();
    assert!(!no_op.changed);
    assert_eq!(publish_calls.load(Ordering::SeqCst), 1);
    assert!(
        service
            .mutate_user_security(
                &admin.access_token,
                ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
                issued.user_id,
                expected(2, 3),
                UserSecurityCommand::ChangeRole(UserRole::Manager)
            )
            .await
            .is_err()
    );
    // Millisecond business updates inside a credential second remain valid.
    database.execute_batch(format!("UPDATE users SET nickname='millisecond update',revision=revision+1,updated_at={} WHERE id={}",NOW*1000+501,issued.user_id)).await.unwrap();
    service.now_ms = Arc::new(|| NOW * 1000 + 502);
    service.publish_user = Arc::new(|_| Box::pin(async { Ok(()) }));
    let changed = service
        .mutate_user_security(
            &admin.access_token,
            ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
            issued.user_id,
            expected(4, 4),
            UserSecurityCommand::ChangeRole(UserRole::User),
        )
        .await
        .unwrap();
    assert_eq!(changed.revision, 5);
}

async fn seed_totp(database: &TestDatabase, user_id: i64) {
    use cyder_database::runtime::DatabaseBackendKind;
    let (cipher, nonce) = match database.backend() {
        DatabaseBackendKind::Sqlite => ("zeroblob(20)", "zeroblob(24)"),
        DatabaseBackendKind::Postgres => (
            "decode(repeat('00',20),'hex')",
            "decode(repeat('00',24),'hex')",
        ),
    };
    database.execute_batch(format!("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,binding_version) VALUES({user_id},{cipher},{nonce},1,'{}',10,{NOW},'USER_V1'); INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier) VALUES({user_id},'ABCD','{}');", "a".repeat(64), DUMMY_VERIFIER)).await.unwrap();
}

async fn clear_rollback(database: &TestDatabase) {
    use cyder_database::runtime::DatabaseBackendKind;
    let (mut service, admin, _) = setup(database).await;
    let (issued, old) = target(&service, "security_rollback").await;
    seed_totp(database, issued.user_id).await;
    let publishes = Arc::new(AtomicUsize::new(0));
    let counted = publishes.clone();
    service.publish_user = Arc::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    });
    let trigger = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER security_test_abort BEFORE UPDATE OF revoked_at ON user_auth_session WHEN NEW.revoked_at IS NOT NULL BEGIN SELECT RAISE(ABORT,'synthetic session revocation failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION security_test_abort_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.revoked_at IS NOT NULL THEN RAISE EXCEPTION 'synthetic session revocation failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER security_test_abort BEFORE UPDATE OF revoked_at ON user_auth_session FOR EACH ROW EXECUTE FUNCTION security_test_abort_fn();"
        }
    };
    database.execute_batch(trigger.to_owned()).await.unwrap();
    let snapshot = fixture::source_graph(database);
    let error = service
        .mutate_user_security(
            &admin.access_token,
            ticket(&service, &admin, UserReauthScope::UserTotpClear).await,
            issued.user_id,
            expected(0, 1),
            UserSecurityCommand::ClearTotp,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error,UserSecurityMutationError::OutcomeUnknown{user_id} if user_id==issued.user_id)
    );
    assert_eq!(
        fixture::source_graph(database),
        snapshot,
        "binding, codes, User and sessions roll back together"
    );
    assert_eq!(publishes.load(Ordering::SeqCst), 0);
    service.validate_access(&old.access_token).await.unwrap();
    let drop_trigger = match database.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER security_test_abort;",
        DatabaseBackendKind::Postgres => {
            "DROP TRIGGER security_test_abort ON user_auth_session; DROP FUNCTION security_test_abort_fn();"
        }
    };
    database
        .execute_batch(drop_trigger.to_owned())
        .await
        .unwrap();
    let cleared = service
        .mutate_user_security(
            &admin.access_token,
            ticket(&service, &admin, UserReauthScope::UserTotpClear).await,
            issued.user_id,
            expected(0, 1),
            UserSecurityCommand::ClearTotp,
        )
        .await
        .unwrap();
    assert_eq!(
        (
            cleared.changed,
            cleared.revision,
            cleared.credential_revision,
            cleared.revoked_sessions
        ),
        (true, 1, 2, 1)
    );
    for table in ["user_totp", "user_totp_recovery_code"] {
        assert_eq!(
            rows(
                database,
                &format!(
                    "SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table} WHERE user_id={}",
                    issued.user_id
                )
            ),
            ["0"]
        );
    }
    assert_eq!(publishes.load(Ordering::SeqCst), 1);
    assert!(matches!(
        service.access_for_mediator(&old.mediator_token).await,
        Err(UserSessionError::Invalid)
    ));
}

async fn concurrent_commands(database: &TestDatabase) {
    let (service, admin, _) = setup(database).await;
    let (issued, old) = target(&service, "security_race").await;
    seed_totp(database, issued.user_id).await;
    let role_ticket = ticket(&service, &admin, UserReauthScope::UserRoleChange).await;
    let clear_ticket = ticket(&service, &admin, UserReauthScope::UserTotpClear).await;
    let reset_ticket = ticket(&service, &admin, UserReauthScope::UserPasswordReset).await;
    service
        .consume_user_approval(
            &admin.access_token,
            UserReauthScope::UserPasswordReset,
            reset_ticket,
        )
        .await
        .unwrap();
    let (role, clear, password) = tokio::join!(
        service.mutate_user_security(
            &admin.access_token,
            role_ticket,
            issued.user_id,
            expected(0, 1),
            UserSecurityCommand::ChangeRole(UserRole::Manager)
        ),
        service.mutate_user_security(
            &admin.access_token,
            clear_ticket,
            issued.user_id,
            expected(0, 1),
            UserSecurityCommand::ClearTotp
        ),
        service.reset_user_password(ResetUserPassword {
            user_id: issued.user_id,
            expected_credential_revision: 1
        })
    );
    assert_eq!(
        usize::from(role.is_ok()) + usize::from(clear.is_ok()) + usize::from(password.is_ok()),
        1
    );
    for error in [role.err(), clear.err()].into_iter().flatten() {
        assert!(
            matches!(
                error,
                UserSecurityMutationError::Repository(
                    UserAuthRepositoryError::UserRevisionConflict
                        | UserAuthRepositoryError::CredentialRevisionConflict
                )
            ),
            "{error}"
        );
    }
    if let Err(error) = password {
        assert!(
            matches!(
                error,
                CredentialMutationError::Repository(
                    UserAuthRepositoryError::CredentialRevisionConflict
                )
            ),
            "{error}"
        );
    }
    assert_eq!(
        UserAuthRepository::load(database, issued.user_id)
            .await
            .unwrap()
            .credential_revision(),
        2
    );
    assert!(matches!(
        service.validate_access(&old.access_token).await,
        Err(UserSessionError::Invalid)
    ));
    assert!(matches!(
        service.refresh_with_token(&old.refresh_token).await,
        Err(UserSessionError::Invalid)
    ));
}

async fn cancellation_boundaries(database: &TestDatabase) {
    use tokio::sync::Notify;
    let (mut service, admin, _) = setup(database).await;
    let (issued, old) = target(&service, "security_cancellation").await;
    let role_ticket = ticket(&service, &admin, UserReauthScope::UserRoleChange).await;
    let before = fixture::source_graph(database);
    let not_admitted = service.mutate_user_security(
        &admin.access_token,
        role_ticket,
        issued.user_id,
        expected(0, 1),
        UserSecurityCommand::ChangeRole(UserRole::Manager),
    );
    drop(not_admitted);
    assert_eq!(fixture::source_graph(database), before);
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let completed = Arc::new(Notify::new());
    let (signal, gate, finished) = (entered.clone(), release.clone(), completed.clone());
    service.publish_user = Arc::new(move |_| {
        let (signal, gate, finished) = (signal.clone(), gate.clone(), finished.clone());
        Box::pin(async move {
            signal.notify_one();
            gate.notified().await;
            finished.notify_one();
            Ok(())
        })
    });
    let task_service = service.clone();
    let access = admin.access_token.clone();
    let id = issued.user_id;
    let response = tokio::spawn(async move {
        task_service
            .mutate_user_security(
                &access,
                role_ticket,
                id,
                expected(0, 1),
                UserSecurityCommand::ChangeRole(UserRole::Manager),
            )
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    assert_eq!(
        UserAuthRepository::load(database, id).await.unwrap().role(),
        UserRole::Manager
    );
    assert!(matches!(
        service.validate_access(&old.access_token).await,
        Err(UserSessionError::Invalid)
    ));
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(10), completed.notified())
        .await
        .unwrap();
    // A lost response cannot justify replaying the now-stale command.
    assert!(matches!(
        service
            .mutate_user_security(
                &admin.access_token,
                ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
                id,
                expected(0, 1),
                UserSecurityCommand::ChangeRole(UserRole::Manager)
            )
            .await,
        Err(UserSecurityMutationError::Repository(
            UserAuthRepositoryError::UserRevisionConflict
        ))
    ));
    // A task failure after commit reports an unknown outcome and still cuts
    // off old credentials. The caller must inspect the persisted User.
    service.publish_user =
        Arc::new(|_| Box::pin(async { panic!("synthetic response/publication task failure") }));
    let error = service
        .mutate_user_security(
            &admin.access_token,
            ticket(&service, &admin, UserReauthScope::UserRoleChange).await,
            id,
            expected(1, 2),
            UserSecurityCommand::ChangeRole(UserRole::User),
        )
        .await
        .unwrap_err();
    assert!(matches!(error,UserSecurityMutationError::OutcomeUnknown{user_id} if user_id==id));
    let current = UserAuthRepository::load(database, id).await.unwrap();
    assert_eq!(
        (current.role(), current.credential_revision()),
        (UserRole::User, 3)
    );
}

#[tokio::test]
async fn sqlite_security_commands_bound_scopes_invalidate_old_state_and_preserve_noop() {
    let database =
        TestDatabase::new_sqlite_source16_default("security-service-commands.sqlite").await;
    commands(&database).await;
    database.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_security_delayed_completion_preserves_new_epoch_and_reports_commit_failure() {
    let database =
        TestDatabase::new_sqlite_source16_default("security-service-completion.sqlite").await;
    epoch_completion(&database).await;
    database.runtime().close_and_drain().await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_security_commands_bound_scopes_invalidate_old_state_and_preserve_noop() {
    let url = fixture::foundation::accounting::dedicated_postgres_url("cyder_user_login_test");
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_user_login_test", "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    commands(&database).await;
    database.runtime().close_and_drain().await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_security_delayed_completion_preserves_new_epoch_and_reports_commit_failure() {
    let url = fixture::foundation::accounting::dedicated_postgres_url("cyder_user_login_test");
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_user_login_test", "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    epoch_completion(&database).await;
    database.runtime().close_and_drain().await;
}

macro_rules! security_case {
    ($sqlite:ident,$pg:ident,$test:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let database =
                TestDatabase::new_sqlite_source16_default(concat!(stringify!($sqlite), ".sqlite"))
                    .await;
            $test(&database).await;
            database.runtime().close_and_drain().await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
        async fn $pg() {
            let url =
                fixture::foundation::accounting::dedicated_postgres_url("cyder_user_login_test");
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_user_login_test",
                "postgres",
            );
            let database = TestDatabase::new_postgres_source16(&url).await;
            $test(&database).await;
            database.runtime().close_and_drain().await;
        }
    };
}
security_case!(
    sqlite_security_clear_atomic_rollback,
    postgres17_security_clear_atomic_rollback,
    clear_rollback
);
security_case!(
    sqlite_security_role_clear_password_have_one_winner,
    postgres17_security_role_clear_password_have_one_winner,
    concurrent_commands
);
security_case!(
    sqlite_security_cancellation_and_lost_response,
    postgres17_security_cancellation_and_lost_response,
    cancellation_boundaries
);

#[tokio::test]
async fn selected_role_and_totp_commands_record_actual_commit_after_current_secondary_authorization()
 {
    use crate::service::operation_audit::VerifiedOperationActor;
    use cyder_domain::user::UserOperation;
    let database = TestDatabase::new_sqlite_source16_default("selected-auth-security.sqlite").await;
    let (mut service, admin, _) = setup(&database).await;
    let (issued, old) = target(&service, "selected_security_owner").await;
    assert!(super::audit::selected_records(&database).is_empty());
    let context = service.validate_access(&admin.access_token).await.unwrap();
    let actor =
        VerifiedOperationActor::from_test_context(&context, UserOperation::UserRoleChange).unwrap();
    assert!(
        service
            .mutate_user_security_audited(
                &actor,
                &admin.access_token,
                Uuid::new_v4(),
                issued.user_id,
                expected(0, 1),
                UserSecurityCommand::ChangeRole(UserRole::Manager)
            )
            .await
            .is_err()
    );
    assert!(super::audit::selected_records(&database).is_empty());
    let approval = ticket(&service, &admin, UserReauthScope::UserRoleChange).await;
    let result = service
        .mutate_user_security_audited(
            &actor,
            &admin.access_token,
            approval,
            issued.user_id,
            expected(0, 1),
            UserSecurityCommand::ChangeRole(UserRole::Manager),
        )
        .await
        .unwrap();
    assert!(result.changed);
    assert!(service.validate_access(&old.access_token).await.is_err());
    let records = super::audit::selected_records(&database);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["kind"], "USER_ROLE_CHANGE");
    assert_eq!(
        records[0]["detail"]["content"]["changes"]["fields"][0],
        serde_json::json!({"field":"ROLE","change":{"before":"user","after":"manager"}})
    );
    let approval = ticket(&service, &admin, UserReauthScope::UserRoleChange).await;
    let noop = service
        .mutate_user_security_audited(
            &actor,
            &admin.access_token,
            approval,
            issued.user_id,
            expected(1, 2),
            UserSecurityCommand::ChangeRole(UserRole::Manager),
        )
        .await
        .unwrap();
    assert!(!noop.changed);
    assert_eq!(super::audit::selected_records(&database).len(), 1);
    seed_totp(&database, issued.user_id).await;
    let actor =
        VerifiedOperationActor::from_test_context(&context, UserOperation::UserTotpClear).unwrap();
    let approval = ticket(&service, &admin, UserReauthScope::UserTotpClear).await;
    service.publish_user =
        Arc::new(|_| Box::pin(async { Err("private user publication detail".into()) }));
    assert!(matches!(
        service
            .mutate_user_security_audited(
                &actor,
                &admin.access_token,
                approval,
                issued.user_id,
                expected(1, 2),
                UserSecurityCommand::ClearTotp
            )
            .await,
        Err(UserSecurityMutationError::CommittedButUnpublished { .. })
    ));
    let records = super::audit::selected_records(&database);
    assert_eq!(records.len(), 2);
    assert_eq!(records[1]["kind"], "USER_TOTP_CLEAR");
    assert_eq!(records[1]["result"], "SUCCESS");
    assert_eq!(
        records[1]["detail"]["content"]["post_commit_failure"],
        "CACHE_SYNCHRONIZATION_FAILED"
    );
    assert_eq!(
        rows(
            &database,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp WHERE user_id={}",
                issued.user_id
            )
        ),
        ["0"]
    );
    let approval = ticket(&service, &admin, UserReauthScope::UserTotpClear).await;
    assert!(
        !service
            .mutate_user_security_audited(
                &actor,
                &admin.access_token,
                approval,
                issued.user_id,
                expected(2, 3),
                UserSecurityCommand::ClearTotp
            )
            .await
            .unwrap()
            .changed
    );
    assert_eq!(super::audit::selected_records(&database).len(), 2);
    let graph = fixture::source_graph(&database);
    assert!(
        !serde_json::to_string(&records)
            .unwrap()
            .contains("private user publication detail")
    );
    assert!(!graph.is_empty());
    database.runtime().close_and_drain().await;
}
