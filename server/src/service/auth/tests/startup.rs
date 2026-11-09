use super::*;
use crate::service::secret_encryption::{EncryptedSecret, SecretDomain};
use cyder_database::user_auth::{UserSessionRepository, UserTotpRepository};

#[tokio::test]
async fn native_auth_bootstrap_creates_policy_wallet_and_millisecond_session() {
    let db = TestDatabase::new_sqlite_default("auth-bootstrap.sqlite").await;
    let auth = service(&db);
    assert_eq!(auth.bootstrap_status().await, Ok(false));
    let token = auth
        .bootstrap_admin("a sufficiently long admin password 123")
        .await
        .unwrap();
    let context = auth.validate_access(&token.access_token).await.unwrap();
    let session =
        UserSessionRepository::get_owned(&db.runtime(), context.user_id, context.session_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(session.created_at, NOW * 1000);
    assert_eq!(session.last_rotated_at, NOW * 1000);
    assert_eq!(
        session.idle_expires_at,
        (NOW + tokens::REFRESH_IDLE_SEC) * 1000
    );
    assert_eq!(
        session.absolute_expires_at,
        (NOW + tokens::REFRESH_ABSOLUTE_SEC) * 1000
    );
    assert_eq!(
        rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_admission_policy WHERE revision=1 AND rate_limit_rpm IS NULL AND max_concurrent_requests IS NULL"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account w JOIN users u ON u.id=w.user_id WHERE u.role='admin' AND u.is_enabled=TRUE AND w.currency_code='USD' AND w.available_amount_picos=0 AND w.consumed_amount_picos=0 AND w.revision=0"
        ),
        ["1"]
    );
    let rotated = auth.refresh_with_token(&token.refresh_token).await.unwrap();
    assert!(auth.validate_access(&rotated.access_token).await.is_ok());
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn native_restart_preserves_refresh_identity_and_totp_bytes() {
    let db = TestDatabase::new_sqlite_default("auth-restart.sqlite").await;
    seed(&db).await;
    let auth = service(&db);
    let first = admin_totp_login(&auth, SOURCE, NOW).await;
    let active = auth.refresh_with_token(&first.refresh_token).await.unwrap();
    let before_context = auth.validate_access(&active.access_token).await.unwrap();
    let record = UserTotpRepository::load_enabled(&db, before_context.user_id)
        .await
        .unwrap()
        .unwrap();
    let encrypted = EncryptedSecret::from_parts(
        record.secret_ciphertext.clone(),
        record.secret_nonce.clone(),
        record.secret_key_fingerprint.clone(),
    )
    .unwrap();
    let before = snapshot(&db);
    drop(db.startup_connection());
    assert_eq!(snapshot(&db), before);
    assert_eq!(
        UserTotpRepository::load_enabled(&db, before_context.user_id)
            .await
            .unwrap()
            .unwrap(),
        record
    );
    assert_eq!(
        test_encryption()
            .decrypt_current(SecretDomain::UserTotp(before_context.user_id), &encrypted)
            .unwrap()
            .expose(),
        "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"
    );
    assert!(
        test_encryption()
            .decrypt_current(
                SecretDomain::UserTotp(before_context.user_id + 1),
                &encrypted
            )
            .is_err()
    );
    let rotated = auth
        .refresh_with_token(&active.refresh_token)
        .await
        .unwrap();
    let context = auth.validate_access(&rotated.access_token).await.unwrap();
    assert_eq!(context.user_id, before_context.user_id);
    assert_eq!(context.session_id, before_context.session_id);
    assert_eq!(context.credential_epoch, before_context.credential_epoch);
    let session = UserSessionRepository::get_owned(&db, context.user_id, context.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session.refresh_generation, 3);
    assert_eq!(session.created_at, NOW * 1000);
    assert_eq!(session.last_rotated_at, NOW * 1000);
    assert!(matches!(
        auth.refresh_with_token(&active.refresh_token).await,
        Err(UserSessionError::Replay)
    ));
    assert!(auth.validate_access(&rotated.access_token).await.is_err());
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn native_auth_preserves_subsecond_writes_and_exact_expiry_boundary() {
    let db = TestDatabase::new_sqlite_default("auth-clock.sqlite").await;
    let mut auth = service(&db);
    let clock = Arc::new(AtomicI64::new(NOW * 1000 + 123));
    let database_clock = clock.clone();
    auth.now_ms = Arc::new(move || database_clock.load(Ordering::SeqCst));
    let issued = auth
        .create_user(CreateLoginUser {
            username: "precise_clock".into(),
            nickname: "Clock".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(login) = auth
        .login_user_password(SOURCE, "precise_clock", issued.password.expose())
        .await
        .unwrap()
    else {
        panic!("unbound ordinary User has password login");
    };
    clock.store(NOW * 1000 + 234, Ordering::SeqCst);
    let changed = auth
        .change_own_password(
            &login.access_token,
            issued.password.expose(),
            "a different sufficiently long password 123",
        )
        .await
        .unwrap();
    assert!(auth.validate_access(&login.access_token).await.is_err());
    let context = auth.validate_access(&changed.access_token).await.unwrap();
    let session =
        UserSessionRepository::get_owned(&db.runtime(), context.user_id, context.session_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(session.created_at, NOW * 1000 + 234);
    assert_eq!(
        rows(
            &db,
            &format!(
                "SELECT CAST(updated_at AS TEXT) AS value FROM users WHERE id={}",
                issued.user_id
            )
        ),
        [(NOW * 1000 + 234).to_string()]
    );
    assert!(
        UserSessionRepository::validate_context(
            &db.runtime(),
            context.user_id,
            context.session_id,
            &context.credential_epoch,
            auth.tokens.key_id(),
            session.idle_expires_at - 1
        )
        .await
        .unwrap()
        .is_some()
    );
    assert!(
        UserSessionRepository::validate_context(
            &db.runtime(),
            context.user_id,
            context.session_id,
            &context.credential_epoch,
            auth.tokens.key_id(),
            session.idle_expires_at
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(
        auth.session_times(i64::MAX),
        Err(UserSessionError::Unavailable)
    );
    assert_eq!(auth.session_times(-1), Err(UserSessionError::Unavailable));
    db.runtime().close_and_drain().await;
}

fn pause_publication(
    auth: &mut AuthService,
) -> (
    Arc<tokio::sync::Notify>,
    Arc<tokio::sync::Notify>,
    Arc<tokio::sync::Notify>,
) {
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let completed = Arc::new(tokio::sync::Notify::new());
    let (signal, gate, done) = (entered.clone(), release.clone(), completed.clone());
    auth.publish_user = Arc::new(move |_| {
        let (signal, gate, done) = (signal.clone(), gate.clone(), done.clone());
        Box::pin(async move {
            signal.notify_one();
            gate.notified().await;
            done.notify_one();
            Ok(())
        })
    });
    (entered, release, completed)
}
#[tokio::test]
async fn cancelled_bootstrap_commits_and_publishes_without_the_caller() {
    let db = TestDatabase::new_sqlite_default("cancelled-user-bootstrap.sqlite").await;
    let mut auth = service(&db);
    let (entered, release, completed) = pause_publication(&mut auth);
    let owner = auth.clone();
    let caller = tokio::spawn(async move {
        owner
            .bootstrap_admin("a sufficiently long bootstrap password 123")
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(30), entered.notified())
        .await
        .unwrap();
    assert_eq!(auth.bootstrap_status().await, Ok(true));
    assert_eq!(
        rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session"
        ),
        ["1"]
    );
    let committed = snapshot(&db);
    caller.abort();
    let _ = caller.await;
    release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(10), completed.notified())
        .await
        .unwrap();
    assert_eq!(snapshot(&db), committed);
    assert_eq!(
        auth.bootstrap_admin("another sufficiently long password 123")
            .await
            .err(),
        Some(BootstrapError::AlreadyInitialized)
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn cancelled_user_password_change_keeps_epoch_and_revocation() {
    let db = TestDatabase::new_sqlite_default("cancelled-user-password.sqlite").await;
    let mut auth = service(&db);
    let user = auth
        .create_user(CreateLoginUser {
            username: "cancel_password".into(),
            nickname: "Cancel".into(),
            currency: None,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let PasswordLoginResult::Authenticated(old) = auth
        .login_user_password(SOURCE, "cancel_password", user.password.expose())
        .await
        .unwrap()
    else {
        panic!("unbound User")
    };
    let before = UserAuthRepository::load(&db, user.user_id).await.unwrap();
    let wallet = snapshot(&db)["credit_account"].clone();
    let (entered, release, completed) = pause_publication(&mut auth);
    let owner = auth.clone();
    let access = old.access_token.clone();
    let password = user.password.expose().to_owned();
    let caller = tokio::spawn(async move {
        owner
            .change_own_password(&access, &password, "a new sufficiently long password 123")
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(30), entered.notified())
        .await
        .unwrap();
    let committed = UserAuthRepository::load(&db, user.user_id).await.unwrap();
    assert_eq!(
        committed.credential_revision(),
        before.credential_revision() + 1
    );
    assert_ne!(committed.credential_epoch(), before.credential_epoch());
    assert!(auth.validate_access(&old.access_token).await.is_err());
    caller.abort();
    let _ = caller.await;
    release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(10), completed.notified())
        .await
        .unwrap();
    assert_eq!(
        UserAuthRepository::load(&db, user.user_id).await.unwrap(),
        committed
    );
    assert_eq!(snapshot(&db)["credit_account"], wallet);
    assert_eq!(
        auth.verify_password(
            SOURCE,
            "cancel_password",
            "a new sufficiently long password 123"
        )
        .await
        .unwrap()
        .user_id,
        user.user_id
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn future_totp_step_remains_a_watermark_until_the_next_fresh_step() {
    let db = TestDatabase::new_sqlite_default("totp-future-watermark.sqlite").await;
    seed(&db).await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let auth = service_with_time(&db, clock.clone());
    let PasswordLoginResult::SecondFactorRequired(first) = auth
        .login_user_password(SOURCE, "admin", "synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("TOTP required")
    };
    let secret = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
    let future = cyder_domain::auth::generate_totp_code(secret, NOW + 30).unwrap();
    auth.verify_user_totp_challenge(SOURCE, first.challenge, &future)
        .await
        .unwrap();
    let PasswordLoginResult::SecondFactorRequired(next) = auth
        .login_user_password(SOURCE, "admin", "synthetic manager password")
        .await
        .unwrap()
    else {
        panic!("TOTP required")
    };
    let current = cyder_domain::auth::generate_totp_code(secret, NOW).unwrap();
    assert_eq!(
        auth.verify_user_totp_challenge(SOURCE, next.challenge, &current)
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    clock.store(NOW + 30, Ordering::SeqCst);
    assert_eq!(
        auth.verify_user_totp_challenge(SOURCE, next.challenge, &future)
            .await
            .err(),
        Some(UserSessionError::Invalid)
    );
    clock.store(NOW + 60, Ordering::SeqCst);
    let fresh = cyder_domain::auth::generate_totp_code(secret, NOW + 60).unwrap();
    auth.verify_user_totp_challenge(SOURCE, next.challenge, &fresh)
        .await
        .unwrap();
    db.runtime().close_and_drain().await;
}
