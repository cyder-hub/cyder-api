use super::bootstrap::Fixture;
use cyder_database::{
    runtime::DatabaseRuntime,
    user::UserRepository,
    user_auth::{
        BootstrapAdminInput, CompleteTotpSetupInput, CreateAuthenticatedUserInput,
        CreateFailurePoint, NewRecoveryCode, NewUserSession, RecoveryFailurePoint,
        UserAuthRepository, UserAuthRepositoryError, UserRecoveryRepository,
        UserSecurityMutationInput, UserSessionRepository, UserTotpRepository,
    },
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    user::{ExpectedUserRevisions, UserRole},
};

fn epoch(n: u8) -> String {
    format!("{n:08x}-1111-4111-8111-111111111111")
}
fn verifier() -> String {
    "$argon2id$synthetic-test-verifier".into()
}
fn session(name: &str) -> NewUserSession {
    NewUserSession {
        refresh_jti: name.into(),
        signing_key_id: "test-signing-key".into(),
        idle_expires_at: 10000,
        absolute_expires_at: 20000,
    }
}
fn input(name: &str, initial: i64) -> CreateAuthenticatedUserInput {
    CreateAuthenticatedUserInput {
        username: name.into(),
        nickname: "Synthetic User".into(),
        currency: AccountCurrency::Usd,
        opening_balance: ManagerAmountMicros::try_new(initial).unwrap(),
        password_verifier: verifier(),
        credential_epoch: epoch(1),
        now_ms: 100,
    }
}
pub(super) async fn user(db: &DatabaseRuntime, name: &str) -> i64 {
    UserAuthRepository::create_user(db, input(name, 0))
        .await
        .unwrap()
        .user_id
}
fn codes(generation: u8) -> Vec<NewRecoveryCode> {
    (0..10)
        .map(|id| NewRecoveryCode {
            code_id: format!("{id:04}"),
            code_verifier: format!("$argon2id$synthetic-recovery-verifier-{generation}-{id}"),
        })
        .collect()
}
macro_rules! both {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $body(false).await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $postgres() {
            $body(true).await;
        }
    };
}

both!(
    sqlite_admin_bootstrap_is_a_zero_wallet_business_transaction,
    postgres_admin_bootstrap_is_a_zero_wallet_business_transaction,
    admin_bootstrap
);
async fn admin_bootstrap(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let result = UserAuthRepository::bootstrap_admin(
        &db,
        BootstrapAdminInput {
            nickname: "Administrator".into(),
            currency: AccountCurrency::Cny,
            password_verifier: verifier(),
            credential_epoch: epoch(1),
            now_ms: 100,
            session: session("bootstrap"),
        },
    )
    .await
    .unwrap();
    let snapshot = UserRepository::get(&db, result.user_id).await.unwrap();
    assert_eq!(snapshot.user.role(), UserRole::Admin);
    assert_eq!(snapshot.credential_revision, 1);
    assert_eq!(snapshot.admission_policy.revision(), 1);
    assert_eq!(
        snapshot.admission_policy.governance().rate_limit_rpm(),
        None
    );
    assert_eq!(
        snapshot
            .admission_policy
            .governance()
            .max_concurrent_requests(),
        None
    );
    assert_eq!(snapshot.wallet.currency(), AccountCurrency::Cny);
    assert_eq!(snapshot.wallet.amounts().available(), 0);
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM credit_transaction"),
        "0"
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM credit_replenishment_plan"),
        "0"
    );
    let browser = UserSessionRepository::get_owned(&db, result.user_id, result.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(browser.refresh_generation, 1);
    assert!(
        UserSessionRepository::validate_context(
            &db,
            result.user_id,
            result.session_id,
            &epoch(1),
            "test-signing-key",
            101
        )
        .await
        .unwrap()
        .is_some()
    );
    assert!(matches!(
        UserAuthRepository::bootstrap_admin(
            &db,
            BootstrapAdminInput {
                nickname: "Again".into(),
                currency: AccountCurrency::Usd,
                password_verifier: verifier(),
                credential_epoch: epoch(2),
                now_ms: 101,
                session: session("bootstrap-again"),
            }
        )
        .await,
        Err(UserAuthRepositoryError::AlreadyInitialized)
    ));
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM users"),
        "1"
    );
}

both!(
    sqlite_user_creation_rolls_back_each_current_owner,
    postgres_user_creation_rolls_back_each_current_owner,
    creation_atomicity
);
async fn creation_atomicity(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    fixture.db.execute("INSERT INTO user_group VALUES(1,'Default',NULL,'DENY',TRUE,0,1,1,NULL); UPDATE system_setting SET value_json='1',revision=1 WHERE setting_key='user.default_group_id'");
    for failure in [
        CreateFailurePoint::AfterUser,
        CreateFailurePoint::AfterWallet,
        CreateFailurePoint::AfterLedger,
        CreateFailurePoint::AfterDefaultMembership,
    ] {
        assert!(
            UserAuthRepository::create_user_with_failure(&db, input("atomic", 1), failure)
                .await
                .is_err()
        );
        for table in [
            "users",
            "user_admission_policy",
            "credit_account",
            "credit_transaction",
            "user_group_member",
        ] {
            assert_eq!(
                fixture.db.text(&format!(
                    "SELECT CAST(count(*) AS TEXT) AS value FROM {table}"
                )),
                "0",
                "{failure:?}: {table}"
            );
        }
    }
    let created = UserAuthRepository::create_user(&db, input("atomic", 1))
        .await
        .unwrap();
    assert_eq!(created.default_group_id, Some(1));
    let snapshot = UserRepository::get(&db, created.user_id).await.unwrap();
    assert_eq!(snapshot.wallet.amounts().available(), 1_000_000);
    assert_eq!(snapshot.wallet.amounts().consumed(), 0);
    assert_eq!(snapshot.credential_revision, 1);
    assert_eq!(fixture.db.text("SELECT CAST(count(*) AS TEXT) AS value FROM credit_transaction WHERE kind='OPENING_GRANT'"),"1");
    assert!(matches!(
        UserAuthRepository::create_user(&db, input("atomic", 0)).await,
        Err(UserAuthRepositoryError::UsernameConflict)
    ));
    let mut invalid = input("passwordless", 0);
    invalid.password_verifier.clear();
    assert!(UserAuthRepository::create_user(&db, invalid).await.is_err());
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM users"),
        "1"
    );
}

both!(
    sqlite_password_reset_revokes_only_its_user_sessions,
    postgres_password_reset_revokes_only_its_user_sessions,
    password_reset
);
async fn password_reset(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let first = user(&db, "first").await;
    let other = user(&db, "other").await;
    let a = UserSessionRepository::create(&db, first, epoch(1), 101, session("first-browser"))
        .await
        .unwrap()
        .unwrap();
    let b = UserSessionRepository::create(&db, other, epoch(1), 101, session("other-browser"))
        .await
        .unwrap()
        .unwrap();
    let result = UserAuthRepository::reset_user_password_with_commit(
        &db,
        first,
        1,
        verifier(),
        epoch(2),
        102,
    )
    .await
    .unwrap();
    assert_eq!(result.credential_revision, 2);
    let credential = UserAuthRepository::load(&db, first).await.unwrap();
    assert_eq!(credential.credential_epoch(), epoch(2));
    assert_eq!(credential.password_verifier(), verifier());
    assert!(
        UserSessionRepository::validate_context(
            &db,
            first,
            a.id,
            &epoch(1),
            "test-signing-key",
            103
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        UserSessionRepository::validate_context(
            &db,
            other,
            b.id,
            &epoch(1),
            "test-signing-key",
            103
        )
        .await
        .unwrap()
        .is_some()
    );
    assert!(matches!(
        UserAuthRepository::reset_user_password_with_commit(
            &db,
            first,
            1,
            verifier(),
            epoch(3),
            104
        )
        .await,
        Err(UserAuthRepositoryError::CredentialRevisionConflict)
    ));
    assert_eq!(
        UserAuthRepository::load(&db, first)
            .await
            .unwrap()
            .credential_epoch(),
        epoch(2)
    );
    assert!(
        UserSessionRepository::get_owned(&db, other, a.id)
            .await
            .unwrap()
            .is_none()
    );
}

both!(
    sqlite_totp_replay_and_recovery_require_confirmed_rebinding,
    postgres_totp_replay_and_recovery_require_confirmed_rebinding,
    totp_recovery
);
async fn totp_recovery(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let id = user(&db, "totp").await;
    let browser = UserSessionRepository::create(&db, id, epoch(1), 101, session("before-totp"))
        .await
        .unwrap()
        .unwrap();
    let session_id = UserTotpRepository::complete_setup(
        &db,
        CompleteTotpSetupInput {
            user_id: id,
            expected_epoch: epoch(1),
            expected_step: None,
            current_session_id: Some(browser.id),
            new_epoch: epoch(2),
            secret_ciphertext: vec![1; 32],
            secret_nonce: vec![2; 24],
            secret_key_fingerprint: "a".repeat(64),
            accepted_step: 100,
            recovery_codes: codes(1),
            now_ms: 102,
            session: session("after-totp"),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        UserTotpRepository::load_enabled(&db, id)
            .await
            .unwrap()
            .unwrap()
            .last_accepted_step,
        100
    );
    assert!(
        UserTotpRepository::accept_step(&db, id, &epoch(2), 100, 101)
            .await
            .unwrap()
    );
    assert!(
        !UserTotpRepository::accept_step(&db, id, &epoch(2), 100, 101)
            .await
            .unwrap()
    );
    let recovery = UserTotpRepository::recovery_codes(&db, id).await.unwrap();
    assert_eq!(recovery.len(), 10);
    for failure in [
        RecoveryFailurePoint::AfterCodeDelete,
        RecoveryFailurePoint::AfterSessionRevoke,
    ] {
        assert!(
            UserRecoveryRepository::consume_with_failure(
                &db,
                id,
                &epoch(2),
                &recovery[0].code_id,
                &recovery[0].code_verifier,
                103,
                failure
            )
            .await
            .is_err()
        );
        assert_eq!(
            UserTotpRepository::recovery_codes(&db, id)
                .await
                .unwrap()
                .len(),
            10
        );
        assert!(
            UserSessionRepository::validate_context(
                &db,
                id,
                session_id,
                &epoch(2),
                "test-signing-key",
                103
            )
            .await
            .unwrap()
            .is_some()
        );
    }
    assert_eq!(
        UserRecoveryRepository::consume_and_revoke(
            &db,
            id,
            &epoch(2),
            &recovery[0].code_id,
            &recovery[0].code_verifier,
            104
        )
        .await
        .unwrap(),
        1
    );
    assert!(
        UserRecoveryRepository::consume_and_revoke(
            &db,
            id,
            &epoch(2),
            &recovery[0].code_id,
            &recovery[0].code_verifier,
            104
        )
        .await
        .is_err()
    );
    assert_eq!(
        UserTotpRepository::recovery_codes(&db, id)
            .await
            .unwrap()
            .len(),
        9
    );
    assert!(
        UserSessionRepository::validate_context(
            &db,
            id,
            session_id,
            &epoch(2),
            "test-signing-key",
            105
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(
        UserTotpRepository::load_enabled(&db, id)
            .await
            .unwrap()
            .unwrap()
            .last_accepted_step,
        101
    );
    let new_session = UserTotpRepository::complete_setup(
        &db,
        CompleteTotpSetupInput {
            user_id: id,
            expected_epoch: epoch(2),
            expected_step: Some(101),
            current_session_id: None,
            new_epoch: epoch(3),
            secret_ciphertext: vec![3; 32],
            secret_nonce: vec![4; 24],
            secret_key_fingerprint: "b".repeat(64),
            accepted_step: 102,
            recovery_codes: codes(2),
            now_ms: 106,
            session: session("recovery-confirmed"),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        UserTotpRepository::recovery_codes(&db, id)
            .await
            .unwrap()
            .len(),
        10
    );
    assert!(
        UserSessionRepository::validate_context(
            &db,
            id,
            new_session,
            &epoch(3),
            "test-signing-key",
            107
        )
        .await
        .unwrap()
        .is_some()
    );
}

both!(
    sqlite_role_conversion_preserves_owned_resources,
    postgres_role_conversion_preserves_owned_resources,
    role_conversion
);
async fn role_conversion(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let id = user(&db, "convert").await;
    let browser = UserSessionRepository::create(&db, id, epoch(1), 101, session("convert-browser"))
        .await
        .unwrap()
        .unwrap();
    let ct = fixture.db.bytes(32);
    let nonce = fixture.db.bytes(24);
    fixture.db.execute(&format!("INSERT INTO user_totp VALUES({id},{ct},{nonce},'{}',100,101); INSERT INTO user_group VALUES(1,'Group',NULL,'DENY',TRUE,0,1,1,NULL); INSERT INTO user_group_member VALUES({id},1); INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(1,{id},'Key',TRUE,0,100,100); INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(2,1,'synthetic','mask',100)","a".repeat(64)));
    let before = UserRepository::get(&db, id).await.unwrap();
    let result = UserAuthRepository::change_user_role(
        &db,
        UserSecurityMutationInput {
            user_id: id,
            expected: ExpectedUserRevisions {
                revision: 0,
                credential_revision: 1,
            },
            new_epoch: epoch(2),
            now_ms: 102,
        },
        UserRole::Manager,
    )
    .await
    .unwrap();
    assert_eq!(
        (
            result.revision,
            result.credential_revision,
            result.revoked_sessions
        ),
        (1, 2, 1)
    );
    let after = UserRepository::get(&db, id).await.unwrap();
    assert_eq!(after.user.role(), UserRole::Manager);
    assert_eq!(after.wallet, before.wallet);
    assert_eq!(after.admission_policy, before.admission_policy);
    for table in ["user_totp", "user_group_member", "api_key"] {
        assert_eq!(
            fixture.db.text(&format!(
                "SELECT CAST(count(*) AS TEXT) AS value FROM {table} WHERE user_id={id}"
            )),
            "1"
        );
    }
    assert!(
        UserSessionRepository::validate_context(
            &db,
            id,
            browser.id,
            &epoch(1),
            "test-signing-key",
            103
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        UserAuthRepository::change_user_role(
            &db,
            UserSecurityMutationInput {
                user_id: id,
                expected: ExpectedUserRevisions {
                    revision: 1,
                    credential_revision: 2
                },
                new_epoch: epoch(3),
                now_ms: 104,
            },
            UserRole::Admin
        )
        .await
        .is_err()
    );
}

both!(
    sqlite_key_credentials_preserve_user_wallet_and_ownership,
    postgres_key_credentials_preserve_user_wallet_and_ownership,
    key_credentials
);
async fn key_credentials(postgres: bool) {
    use cyder_database::{
        StoredSecretEnvelope,
        api_key::{ApiKeyIssuance, ApiKeyRepository},
        user::{CreateUserKeyInput, UserKeyRepository},
    };
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let id = user(&db, "keys").await;
    let other = user(&db, "otherkeys").await;
    let before = UserRepository::get(&db, id).await.unwrap().wallet;
    let draft = |name: &str| CreateUserKeyInput {
        user_id: id,
        name: name.into(),
        description: None,
        is_enabled: true,
        expires_at: None,
        created_at: 100,
    };
    let one_time = ApiKeyIssuance::new(1000, "synthetic-one-time-credential", None);
    let first = UserKeyRepository::issue(&db, draft("OneTime"), &one_time)
        .await
        .unwrap();
    assert!(!first.secret_tuple_complete);
    assert!(
        !ApiKeyRepository::get_reveal_metadata(&db, 1000)
            .await
            .unwrap()
            .secret_tuple_complete
    );
    assert!(
        ApiKeyRepository::get_stored_secret(&db, 1000)
            .await
            .is_err()
    );
    assert!(
        UserKeyRepository::get_for_user(&db, other, 1000)
            .await
            .is_err()
    );
    let original = StoredSecretEnvelope::new(vec![1; 32], vec![2; 24], "a".repeat(64));
    let recoverable = ApiKeyIssuance::new(
        1001,
        "synthetic-recoverable-credential",
        Some(original.clone()),
    );
    let second = UserKeyRepository::issue(&db, draft("Recoverable"), &recoverable)
        .await
        .unwrap();
    assert!(second.secret_tuple_complete);
    assert_eq!(
        ApiKeyRepository::get_stored_secret(&db, 1001)
            .await
            .unwrap()
            .envelope,
        original
    );
    assert_eq!(
        ApiKeyRepository::list_reveal_metadata(&db)
            .await
            .unwrap()
            .len(),
        2
    );
    let rotated = UserKeyRepository::rotate_credential_for_user(
        &db,
        id,
        1000,
        0,
        &ApiKeyIssuance::new(1002, "synthetic-rotated-credential", Some(original.clone())),
        101,
    )
    .await
    .unwrap();
    assert_eq!(
        (rotated.id, rotated.credential_id, rotated.revision),
        (1000, 1002, 1)
    );
    assert!(rotated.secret_tuple_complete);
    assert_eq!(
        ApiKeyRepository::get_stored_secret(&db, 1000)
            .await
            .unwrap()
            .envelope,
        original
    );
    assert!(
        ApiKeyRepository::get_by_hash(
            &db,
            &cyder_domain::api_key::hash_api_key("synthetic-one-time-credential")
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(fixture.db.text("SELECT CAST(count(*) AS TEXT) AS value FROM api_key_credential WHERE id=1000 AND revoked_at IS NOT NULL AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_key_fingerprint IS NULL"),"1");
    assert!(
        UserKeyRepository::rotate_credential_for_user(
            &db,
            id,
            1000,
            0,
            &ApiKeyIssuance::new(1003, "stale", None),
            102
        )
        .await
        .is_err()
    );
    UserKeyRepository::revoke(&db, 1000, 1, 102).await.unwrap();
    assert_eq!(fixture.db.text("SELECT CAST(count(*) AS TEXT) AS value FROM api_key WHERE id=1000 AND is_enabled=TRUE AND revoked_at IS NOT NULL"),"1");
    assert_eq!(fixture.db.text("SELECT CAST(count(*) AS TEXT) AS value FROM api_key_credential WHERE id=1002 AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_key_fingerprint IS NULL"),"1");
    assert_eq!(UserRepository::get(&db, id).await.unwrap().wallet, before);
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM credit_transaction"),
        "0"
    );
}

both!(
    sqlite_key_capacity_counts_disabled_expired_roots_and_allows_revocation,
    postgres_key_capacity_counts_disabled_expired_roots_and_allows_revocation,
    key_capacity
);
async fn key_capacity(postgres: bool) {
    use cyder_database::{
        api_key::ApiKeyIssuance,
        user::{CreateUserKeyInput, UserKeyRepository, UserRepositoryError},
    };
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let id = user(&db, "capacity").await;
    fixture.db.execute("UPDATE system_setting SET value_json='2',revision=1 WHERE setting_key='user.max_keys_per_user'");
    let draft = || CreateUserKeyInput {
        user_id: id,
        name: "disabled past key".into(),
        description: None,
        is_enabled: false,
        expires_at: Some(0),
        created_at: 100,
    };
    for key in [1000, 1001] {
        UserKeyRepository::issue(
            &db,
            draft(),
            &ApiKeyIssuance::new(key, &format!("synthetic-{key}"), None),
        )
        .await
        .unwrap();
    }
    assert!(matches!(
        UserKeyRepository::issue(&db, draft(), &ApiKeyIssuance::new(1002, "over-limit", None))
            .await,
        Err(UserRepositoryError::KeyLimitExceeded { .. })
    ));
    let rotated = UserKeyRepository::rotate_credential_for_user(
        &db,
        id,
        1000,
        0,
        &ApiKeyIssuance::new(1003, "at-limit-rotation", None),
        101,
    )
    .await
    .unwrap();
    assert_eq!(rotated.revision, 1);
    fixture.db.execute("UPDATE system_setting SET value_json='1',revision=2 WHERE setting_key='user.max_keys_per_user'");
    assert!(matches!(
        UserKeyRepository::rotate_credential_for_user(
            &db,
            id,
            1001,
            0,
            &ApiKeyIssuance::new(1004, "over-limit-rotation", None),
            102
        )
        .await,
        Err(UserRepositoryError::KeyLimitExceeded { .. })
    ));
    UserKeyRepository::revoke(&db, 1000, 1, 102).await.unwrap();
    assert!(
        UserKeyRepository::rotate_credential_for_user(
            &db,
            id,
            1001,
            0,
            &ApiKeyIssuance::new(1005, "remaining-root", None),
            103
        )
        .await
        .is_ok()
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM api_key WHERE revoked_at IS NULL"),
        "1"
    );
}

both!(
    sqlite_admission_policy_cas_is_separate_from_identity_and_never_repairs_missing_rows,
    postgres_admission_policy_cas_is_separate_from_identity_and_never_repairs_missing_rows,
    admission_policy
);
async fn admission_policy(postgres: bool) {
    use cyder_database::user_admission_policy::{
        UserAdmissionPolicyRepository as Policies, UserAdmissionPolicyRepositoryError,
    };
    use cyder_domain::user::UserAdmissionPolicyDraft;
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let id = user(&db, "admission").await;
    let before = Policies::get(&db, id).await.unwrap();
    let noop = Policies::update(
        &db,
        id,
        1,
        101,
        UserAdmissionPolicyDraft {
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(noop, before);
    let changed = Policies::update(
        &db,
        id,
        1,
        102,
        UserAdmissionPolicyDraft {
            rate_limit_rpm: Some(60),
            max_concurrent_requests: Some(2),
        },
    )
    .await
    .unwrap();
    assert_eq!(changed.revision(), 2);
    assert_eq!(
        UserRepository::get_root(&db, id).await.unwrap().revision(),
        0
    );
    assert!(matches!(
        Policies::update(
            &db,
            id,
            1,
            103,
            UserAdmissionPolicyDraft {
                rate_limit_rpm: None,
                max_concurrent_requests: None
            }
        )
        .await,
        Err(UserAdmissionPolicyRepositoryError::RevisionConflict)
    ));
    assert!(
        Policies::update(
            &db,
            id,
            2,
            103,
            UserAdmissionPolicyDraft {
                rate_limit_rpm: Some(0),
                max_concurrent_requests: None
            }
        )
        .await
        .is_err()
    );
    fixture.db.execute(&format!(
        "DELETE FROM user_admission_policy WHERE user_id={id}"
    ));
    assert!(matches!(
        Policies::get(&db, id).await,
        Err(UserAdmissionPolicyRepositoryError::Inconsistent(_))
    ));
    assert!(UserRepository::get(&db, id).await.is_err());
    assert_eq!(
        fixture.db.text(&format!(
            "SELECT CAST(count(*) AS TEXT) AS value FROM user_admission_policy WHERE user_id={id}"
        )),
        "0"
    );
}

#[path = "identity/key_cases.rs"]
mod key_cases;

#[path = "identity/setting_cases.rs"]
mod setting_cases;

#[path = "identity/auth_cases.rs"]
mod auth_cases;

#[path = "identity/session_cases.rs"]
mod session_cases;

#[path = "identity/key_policy_cases.rs"]
mod key_policy_cases;

#[path = "identity/admission_cases.rs"]
mod admission_cases;

#[path = "identity/user_read_cases.rs"]
mod user_read_cases;

#[path = "identity/role_cases.rs"]
mod role_cases;

#[path = "identity/ownership_cases.rs"]
mod ownership_cases;
