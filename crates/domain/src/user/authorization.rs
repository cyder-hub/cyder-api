//! Closed product permissions. They are never loaded from configuration.

use serde::{Deserialize, Serialize};

use super::UserRole;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UserOperation {
    SelfAccount,
    SelfKeys,
    SelfPassword,
    SelfTotp,
    ProviderManagement,
    ModelManagement,
    RequestPatchManagement,
    PricingManagement,
    GroupManagement,
    OperationsRead,
    /// Existing events only; destinations and tests remain admin governance.
    OperationsEventManage,
    /// Entry permission; every returned operation still uses its business scope.
    OperationAuditRead,
    DiagnosticsExecute,
    DiagnosticsSettingsRead,
    SecretReveal,
    UserManagement,
    UserRoleChange,
    UserTotpClear,
    WalletManagement,
    KeyPolicyManagement,
    DiagnosticsSettingsWrite,
    SystemGovernance,
    /// An entry not assigned a product permission cannot grant authority.
    Unclassified,
}

impl UserRole {
    pub const fn allows(self, operation: UserOperation) -> bool {
        use UserOperation::*;
        match operation {
            SelfAccount | SelfKeys | SelfPassword | SelfTotp => true,
            ProviderManagement
            | ModelManagement
            | RequestPatchManagement
            | PricingManagement
            | GroupManagement
            | OperationsRead
            | OperationsEventManage
            | OperationAuditRead
            | DiagnosticsExecute
            | DiagnosticsSettingsRead
            | SecretReveal => self.can_enter_management(),
            UserManagement
            | UserRoleChange
            | UserTotpClear
            | WalletManagement
            | KeyPolicyManagement
            | DiagnosticsSettingsWrite
            | SystemGovernance => self.is_admin(),
            Unclassified => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserReauthScope {
    LogoutAll,
    ChangePassword,
    UserCreate,
    UserPasswordReset,
    UserRoleChange,
    UserTotpClear,
    TotpManage,
    SecretGovernance,
}

impl UserReauthScope {
    pub const fn operation(self) -> UserOperation {
        match self {
            Self::LogoutAll => UserOperation::SelfAccount,
            Self::ChangePassword => UserOperation::SelfPassword,
            Self::TotpManage => UserOperation::SelfTotp,
            Self::UserCreate | Self::UserPasswordReset => UserOperation::UserManagement,
            Self::UserRoleChange => UserOperation::UserRoleChange,
            Self::UserTotpClear => UserOperation::UserTotpClear,
            Self::SecretGovernance => UserOperation::SecretReveal,
        }
    }
}
