//! Pure manager authentication contracts and rules.

mod credential;
mod password;
mod session;
mod totp;

pub use credential::{ExpectedManagerTotpState, MANAGER_ID, MANAGER_SUBJECT};
pub use password::{PasswordPolicyError, normalize_password};
#[cfg(test)]
pub(crate) use session::SECRET_GOVERNANCE_REAUTH_TTL_SEC;
pub use session::{
    BootstrapStatus, ManagerReauthEvidence, ManagerSecretGovernanceReauth, ManagerTotpPublicState,
    ManagerTotpSetupAction,
};
#[cfg(test)]
pub(crate) use totp::generate_manager_totp_code;
pub(crate) use totp::{
    MANAGER_TOTP_PERIOD_SEC, ManagerTotpPrimitiveError, generate_manager_totp_provisioning,
    generate_manager_totp_recovery_codes, match_manager_totp_step,
    normalize_manager_totp_recovery_code, validate_manager_totp_code, validate_manager_totp_secret,
};
