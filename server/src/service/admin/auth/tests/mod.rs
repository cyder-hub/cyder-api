use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use tokio::sync::Barrier;

use crate::service::admin::auth::totp::{
    generate_manager_totp_code, generate_manager_totp_provisioning,
};
use crate::service::app_state::create_test_app_state;
use crate::service::secret_encryption::{SecretEncryptionService, SensitiveSecret};
use crate::utils::auth::{ACCESS_TOKEN_ISSUE_SEC, decode_access_token, decode_refresh_token};
use cyder_database::TestDatabase;
use cyder_database::manager_auth::ManagerTotpRecoveryCode;
use cyder_database::manager_auth::{INITIAL_SESSION_VERSION, ManagerAuthInstance};
use cyder_database::manager_auth::{ManagerCredential, NewManagerCredential};
use cyder_domain::auth::{
    MANAGER_SUBJECT as SESSION_MANAGER_SUBJECT, SECRET_GOVERNANCE_REAUTH_TTL_SEC,
};
use zeroize::Zeroizing;

use super::{
    AccessCredentialError, AccessTokenError, BootstrapError, BootstrapStatus, BootstrapStatusError,
    DUMMY_RECOVERY_CODE, DUMMY_RECOVERY_CODE_VERIFIER, GLOBAL_LOGIN_VERIFICATION_LIMIT,
    GLOBAL_TOTP_VERIFICATION_LIMIT, LOGIN_FAILURE_LIMIT, LOGIN_SOURCE_CAPACITY,
    LOGIN_TOTP_CHALLENGE_CAPACITY, LOGIN_TOTP_CHALLENGE_TTL_SEC, LoginError, LoginPasswordError,
    LoginPasswordResult, LoginTotpChallenge, MANAGER_TOTP_PERIOD_SEC, ManagerAuthContext,
    ManagerAuthService, ManagerLoginTotpChallenge, ManagerReauthCredential, ManagerReauthEvidence,
    ManagerTotpPublicState, ManagerTotpRecoveryCodes, ManagerTotpSensitiveVerification,
    ManagerTotpSetup, ManagerTotpSetupAction, ManagerTotpVerificationError, PasswordEngine,
    PasswordOperationError, RECOVERY_TOTP_CHALLENGE_CAPACITY, REFRESH_FAMILY_IDLE_SEC,
    RecoveryTotpChallenge, RefreshError, RotatePasswordError, SETUP_TOTP_CHALLENGE_CAPACITY,
    SETUP_TOTP_CHALLENGE_TTL_SEC, SessionValidationError, SetupTotpChallenge,
    TOTP_CHALLENGE_ATTEMPT_LIMIT, TOTP_FAILURE_LIMIT, TOTP_SOURCE_CAPACITY, manager_jwt_key_id,
};

const INITIAL_PASSWORD: &str = "correct horse battery staple";
const ROTATED_PASSWORD: &str = "correct horse battery staple rotated";
const TEST_SECRET_ENCRYPTION_KEY: &str =
    "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

struct EnrolledManager {
    initial_access: ManagerAuthContext,
    access: ManagerAuthContext,
    secret: String,
    recovery_codes: Vec<String>,
}

fn test_source(last_octet: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(192, 0, 2, last_octet))
}

async fn test_auth_service(test_db_context: &TestDatabase) -> ManagerAuthService {
    ManagerAuthService::new(
        test_db_context.runtime(),
        Arc::new(
            crate::service::secret_encryption::SecretEncryptionService::from_config(
                &crate::config::SecretEncryptionConfig::default(),
            ),
        ),
    )
    .await
}

fn test_secret_encryption() -> Arc<SecretEncryptionService> {
    let config = serde_yaml::from_str(&format!(
        "downstream_mode: one_time\nencryption_key: '{TEST_SECRET_ENCRYPTION_KEY}'\n"
    ))
    .expect("test secret encryption config should parse");
    Arc::new(SecretEncryptionService::from_config(&config))
}

async fn test_totp_auth_service(
    test_db_context: &TestDatabase,
    now: &Arc<AtomicI64>,
    secret_encryption: Arc<SecretEncryptionService>,
) -> ManagerAuthService {
    let service_now = Arc::clone(now);
    ManagerAuthService::new_for_test_with_secret_encryption(
        test_db_context.runtime(),
        Arc::new(move || service_now.load(Ordering::SeqCst)),
        secret_encryption,
    )
    .await
}

fn code_for(secret: &str, now: i64) -> String {
    let secret = SensitiveSecret::new(secret.to_string());
    generate_manager_totp_code(&secret, now)
        .expect("test TOTP code should generate")
        .to_string()
}

async fn enroll_manager(service: &ManagerAuthService, source: IpAddr, now: i64) -> EnrolledManager {
    let bootstrapped = service
        .bootstrap(INITIAL_PASSWORD)
        .await
        .expect("bootstrap should succeed");
    let initial_access =
        decode_access_token(&bootstrapped.access_token).expect("bootstrap access should decode");
    let setup = service
        .start_totp_enrollment(&initial_access, source, INITIAL_PASSWORD)
        .await
        .expect("enrollment start should succeed");
    let secret = setup.manual_secret.expose().to_string();
    let result = service
        .confirm_totp_enrollment(
            &initial_access,
            source,
            setup.challenge,
            &code_for(&secret, now),
        )
        .await
        .expect("enrollment confirmation should succeed");
    assert_eq!(
        result.state,
        ManagerTotpPublicState::Enabled { enabled_at: now }
    );
    let recovery_codes = result
        .recovery_codes
        .as_ref()
        .expect("enrollment must return recovery codes")
        .expose()
        .map(str::to_string)
        .collect();
    let access =
        decode_access_token(&result.tokens.access_token).expect("enrolled access should decode");
    EnrolledManager {
        initial_access,
        access,
        secret,
        recovery_codes,
    }
}

mod bootstrap_login;
mod migration_auth;
mod session;
mod totp_lifecycle;
