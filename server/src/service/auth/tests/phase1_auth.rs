use super::*;
use crate::service::secret_encryption::{EncryptedSecret, SecretDomain, SensitiveSecret};
use cyder_database::user_auth::{UserSessionRepository, UserTotpRepository};
#[path = "../../../../../crates/database/tests/fixtures/database_refactor_phase1/mod.rs"]
mod migration;

#[tokio::test]
async fn phase1_auth_bootstrap_creates_policy_wallet_and_millisecond_session() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-auth-bootstrap.sqlite").await;
    db.apply_phase1_sqlite_for_test(NOW * 1000, cyder_database::Phase1MigrationFailure::None)
        .unwrap();
    cyder_database::test_support::source28::assert_boundary(&db);
    // Current authentication creates native wallets only after the real29 upgrade.
    // The separate upgrade test below still exercises token/TOTP retention at28.
    db.upgrade_to_current_boundary_for_test().unwrap();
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
        migration::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_admission_policy WHERE revision=1 AND rate_limit_rpm IS NULL AND max_concurrent_requests IS NULL"
        ),
        ["1"]
    );
    assert_eq!(
        migration::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account w JOIN users u ON u.id=w.user_id WHERE u.role='admin' AND u.is_enabled=TRUE AND w.currency_code='USD' AND w.available_amount_picos=0 AND w.consumed_amount_picos=0 AND w.unknown_exposure_count=0 AND w.revision=0"
        ),
        ["1"]
    );
    let rotated = auth.refresh_with_token(&token.refresh_token).await.unwrap();
    assert!(auth.validate_access(&rotated.access_token).await.is_ok());
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn phase1_auth_upgrade_keeps_old_refresh_identity_and_totp_bytes() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-auth-upgrade.sqlite").await;
    migration::seed_source27(&db).await;
    let auth = service(&db);
    let admin = migration::rows(
        &db,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'",
    )[0]
    .parse::<i64>()
    .unwrap();
    let epoch = migration::rows(
        &db,
        "SELECT credential_epoch AS value FROM users WHERE role='admin'",
    )[0]
    .clone();
    let encryption = test_encryption();
    let secret = SensitiveSecret::new("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP".into());
    let encrypted = encryption
        .encrypt_current(SecretDomain::UserTotp(admin), &secret)
        .unwrap();
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    db.execute_batch(format!(
        "UPDATE user_totp SET secret_ciphertext=X'{}',secret_nonce=X'{}',secret_format_version={},secret_key_fingerprint='{}' WHERE user_id={admin}",
        hex(encrypted.ciphertext()), hex(encrypted.nonce()), encrypted.format_version(), encrypted.key_fingerprint().as_str()
    ))
    .await
    .unwrap();
    // Synthetic source session gets the same real signing-key ID as its token.
    db.execute_batch(format!(
        "UPDATE user_auth_session SET signing_key_id='{}' WHERE id=9502",
        auth.tokens.key_id()
    ))
    .await
    .unwrap();
    let old = auth
        .tokens
        .issue_refresh(
            admin,
            9502,
            "phase1-active-refresh",
            2,
            &epoch,
            1_700_000_100,
            1_950_000_000,
        )
        .unwrap();
    let totp = migration::rows(
        &db,
        "SELECT hex(secret_ciphertext)||':'||hex(secret_nonce)||':'||secret_key_fingerprint AS value FROM user_totp",
    );
    db.apply_phase1_sqlite_for_test(NOW * 1000, cyder_database::Phase1MigrationFailure::None)
        .unwrap();
    assert_eq!(
        migration::rows(
            &db,
            "SELECT hex(secret_ciphertext)||':'||hex(secret_nonce)||':'||secret_key_fingerprint AS value FROM user_totp"
        ),
        totp
    );
    assert_eq!(
        migration::rows(
            &db,
            "SELECT CAST(enabled_at AS TEXT)||':'||CAST(last_accepted_step AS TEXT) AS value FROM user_totp"
        ),
        ["1600000000000:123456"]
    );
    let record = UserTotpRepository::load_enabled(&db.runtime(), admin)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.binding_version, "USER_V1");
    let retained = EncryptedSecret::from_parts(
        record.secret_ciphertext,
        record.secret_nonce,
        record.secret_format_version,
        record.secret_key_fingerprint,
    )
    .unwrap();
    assert_eq!(retained, encrypted);
    assert_eq!(
        encryption
            .decrypt_current(SecretDomain::UserTotp(admin), &retained)
            .unwrap()
            .expose(),
        secret.expose()
    );
    assert!(
        encryption
            .decrypt_current(SecretDomain::UserTotp(admin + 1), &retained)
            .is_err()
    );
    let rotated = auth.refresh_with_token(&old).await.unwrap();
    let context = auth.validate_access(&rotated.access_token).await.unwrap();
    assert_eq!(context.user_id, admin);
    assert_eq!(context.session_id, 9502);
    assert_eq!(context.credential_epoch, epoch);
    let session = UserSessionRepository::get_owned(&db.runtime(), admin, 9502)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session.refresh_generation, 3);
    assert_eq!(session.created_at, 1_700_000_000_000);
    assert_eq!(session.last_rotated_at, NOW * 1000);
    assert!(matches!(
        auth.refresh_with_token(&old).await,
        Err(UserSessionError::Replay)
    ));
    assert!(auth.validate_access(&rotated.access_token).await.is_err());
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn phase1_auth_preserves_subsecond_writes_and_exact_expiry_boundary() {
    let db = TestDatabase::new_sqlite_phase1_for_test("phase1-auth-clock.sqlite", NOW * 1000).await;
    cyder_database::test_support::source28::assert_boundary(&db);
    db.upgrade_to_current_boundary_for_test().unwrap();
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
        migration::rows(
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
