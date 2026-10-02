//! Pure manager authentication contracts and rules.

mod credential;
mod password;
mod persistence;
mod session;
mod totp;
mod user;

pub use credential::{ExpectedManagerTotpState, MANAGER_ID, MANAGER_SUBJECT};
pub use password::{PasswordPolicyError, normalize_password};
pub use persistence::{
    MANAGER_CREDENTIAL_SINGLETON_ID, MANAGER_PASSWORD_VERIFIER_MAX_BYTES,
    MANAGER_RECOVERY_CODE_ID_CHARS, MANAGER_SECRET_FINGERPRINT_HEX_CHARS,
    MANAGER_TOTP_CIPHERTEXT_MAX_BYTES, MANAGER_TOTP_NONCE_BYTES,
    MANAGER_TOTP_SECRET_FORMAT_VERSION, ManagerAuthPersistenceError,
    validate_manager_credential_epoch, validate_manager_credential_fields,
    validate_manager_recovery_code_record, validate_manager_totp_envelope,
};
pub use session::SECRET_GOVERNANCE_REAUTH_TTL_SEC;
pub use session::{
    BootstrapStatus, ManagerReauthEvidence, ManagerSecretGovernanceReauth, ManagerTotpPublicState,
    ManagerTotpSetupAction,
};
#[cfg(any(test, feature = "test-support"))]
pub use totp::generate_manager_totp_code;
pub use totp::{
    MANAGER_TOTP_PERIOD_SEC, ManagerTotpPrimitiveError, TotpProvisioning,
    generate_manager_totp_provisioning, generate_manager_totp_recovery_codes,
    generate_user_totp_provisioning, match_manager_totp_step, normalize_manager_totp_recovery_code,
    validate_manager_totp_code, validate_manager_totp_secret,
};
pub use user::{
    PasswordChangeError, UserCredentialRecord, UserCredentialState, UserCredentialStateError,
    normalize_password_change,
};
