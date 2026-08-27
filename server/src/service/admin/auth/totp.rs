//! Application adapters for the pure manager TOTP domain primitives.

use std::fmt;

use zeroize::Zeroizing;

use crate::domain::auth;
use crate::service::secret_encryption::SensitiveSecret;

pub(crate) use auth::{
    MANAGER_TOTP_PERIOD_SEC, ManagerTotpPrimitiveError, normalize_manager_totp_recovery_code,
    validate_manager_totp_code,
};

pub(crate) struct ManagerTotpProvisioning {
    manual_secret: SensitiveSecret,
    otpauth_uri: SensitiveSecret,
}

impl ManagerTotpProvisioning {
    pub(crate) fn manual_secret(&self) -> &SensitiveSecret {
        &self.manual_secret
    }

    pub(crate) fn otpauth_uri(&self) -> &SensitiveSecret {
        &self.otpauth_uri
    }
}

impl fmt::Debug for ManagerTotpProvisioning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ManagerTotpProvisioning(<redacted>)")
    }
}

pub(crate) struct GeneratedRecoveryCode {
    code_id: String,
    normalized: Zeroizing<String>,
    display: SensitiveSecret,
}

impl GeneratedRecoveryCode {
    pub(crate) fn code_id(&self) -> &str {
        &self.code_id
    }

    pub(crate) fn normalized_for_hash(&self) -> Zeroizing<String> {
        Zeroizing::new(self.normalized.to_string())
    }

    pub(crate) fn display(&self) -> &SensitiveSecret {
        &self.display
    }
}

impl fmt::Debug for GeneratedRecoveryCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("GeneratedRecoveryCode(<redacted>)")
    }
}

pub(crate) fn generate_manager_totp_provisioning()
-> Result<ManagerTotpProvisioning, ManagerTotpPrimitiveError> {
    let provisioning = auth::generate_manager_totp_provisioning()?;
    Ok(ManagerTotpProvisioning {
        manual_secret: SensitiveSecret::new(provisioning.manual_secret().to_string()),
        otpauth_uri: SensitiveSecret::new(provisioning.otpauth_uri().to_string()),
    })
}

pub(crate) fn validate_manager_totp_secret(
    secret: &SensitiveSecret,
) -> Result<(), ManagerTotpPrimitiveError> {
    auth::validate_manager_totp_secret(secret.expose())
}

pub(crate) fn match_manager_totp_step(
    secret: &SensitiveSecret,
    code: &str,
    unix_seconds: i64,
) -> Result<Option<i64>, ManagerTotpPrimitiveError> {
    auth::match_manager_totp_step(secret.expose(), code, unix_seconds)
}

pub(crate) fn generate_manager_totp_recovery_codes() -> Vec<GeneratedRecoveryCode> {
    auth::generate_manager_totp_recovery_codes()
        .into_iter()
        .map(|code| GeneratedRecoveryCode {
            code_id: code.code_id().to_string(),
            normalized: code.normalized_for_hash(),
            display: SensitiveSecret::new(code.display().to_string()),
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn generate_manager_totp_code(
    secret: &SensitiveSecret,
    unix_seconds: i64,
) -> Result<Zeroizing<String>, ManagerTotpPrimitiveError> {
    auth::generate_manager_totp_code(secret.expose(), unix_seconds)
}
