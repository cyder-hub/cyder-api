pub(crate) const SECRET_GOVERNANCE_REAUTH_TTL_SEC: i64 = 5 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootstrapStatus {
    Uninitialized,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerTotpPublicState {
    Disabled,
    Enabled { enabled_at: i64 },
    Unavailable { enabled_at: Option<i64> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerReauthEvidence {
    Password,
    Totp,
    PasswordTotp,
    RecoveryTotp,
}

impl ManagerReauthEvidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Totp => "totp",
            Self::PasswordTotp => "password_totp",
            Self::RecoveryTotp => "recovery_totp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManagerSecretGovernanceReauth {
    pub evidence: ManagerReauthEvidence,
    pub verified_at: i64,
    pub verified_until: i64,
}

impl ManagerSecretGovernanceReauth {
    pub(crate) fn new(evidence: ManagerReauthEvidence, now: i64) -> Self {
        Self {
            evidence,
            verified_at: now,
            verified_until: now + SECRET_GOVERNANCE_REAUTH_TTL_SEC,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerTotpSetupAction {
    Enroll,
    Replace,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_governance_reauth_uses_the_fixed_lifetime() {
        let reauth = ManagerSecretGovernanceReauth::new(ManagerReauthEvidence::Password, 123);
        assert_eq!(reauth.verified_at, 123);
        assert_eq!(
            reauth.verified_until,
            123 + SECRET_GOVERNANCE_REAUTH_TTL_SEC
        );
        assert_eq!(reauth.evidence.as_str(), "password");
    }
}
