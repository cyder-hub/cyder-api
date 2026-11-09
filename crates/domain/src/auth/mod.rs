//! User authentication contracts and rules.

mod password;
mod totp;
mod user;
mod validation;

pub const SECRET_GOVERNANCE_REAUTH_TTL_SEC: i64 = 5 * 60;

pub use password::{PasswordPolicyError, normalize_password};
#[cfg(any(test, feature = "test-support"))]
pub use totp::generate_totp_code;
pub use totp::{
    TOTP_PERIOD_SEC, TotpPrimitiveError, TotpProvisioning, generate_totp_recovery_codes,
    generate_user_totp_provisioning, match_totp_step, normalize_totp_recovery_code,
    validate_totp_code, validate_totp_secret,
};
pub use user::{
    PasswordChangeError, UserCredentialRecord, UserCredentialState, UserCredentialStateError,
    normalize_password_change,
};
pub use validation::{
    AuthPersistenceError, validate_credential_epoch, validate_credential_fields,
    validate_recovery_code_record, validate_totp_envelope,
};
