//! Pure manager authentication contracts and rules.

mod credential;
mod password;
mod session;
mod totp;

pub use credential::{ExpectedManagerTotpState, MANAGER_ID, MANAGER_SUBJECT};
pub use password::{PasswordPolicyError, normalize_password};
#[cfg(any(test, feature = "test-support"))]
pub use session::SECRET_GOVERNANCE_REAUTH_TTL_SEC;
pub use session::{
    BootstrapStatus, ManagerReauthEvidence, ManagerSecretGovernanceReauth, ManagerTotpPublicState,
    ManagerTotpSetupAction,
};
#[cfg(any(test, feature = "test-support"))]
pub use totp::generate_manager_totp_code;
pub use totp::{
    MANAGER_TOTP_PERIOD_SEC, ManagerTotpPrimitiveError, generate_manager_totp_provisioning,
    generate_manager_totp_recovery_codes, match_manager_totp_step,
    normalize_manager_totp_recovery_code, validate_manager_totp_code, validate_manager_totp_secret,
};
