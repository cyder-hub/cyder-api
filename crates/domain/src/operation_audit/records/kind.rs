use crate::user::{UserOperation, UserRole};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TargetKind {
    Provider,
    ProviderCredential,
    PhysicalModel,
    LogicalModel,
    RequestPatch,
    RateCard,
    PricingSchedule,
    PricingAdjustment,
    Fx,
    User,
    UserKey,
    UserWallet,
    UserPlan,
    UserGroup,
    GroupPolicy,
    KeyPolicy,
    DiagnosticSettings,
    ModelBatch,
}
impl TargetKind {
    pub const fn is_global(self) -> bool {
        matches!(
            self,
            Self::Fx
                | Self::GroupPolicy
                | Self::KeyPolicy
                | Self::DiagnosticSettings
                | Self::ModelBatch
        )
    }
    /// Link authorization is separate from the operation's minimal read projection.
    pub const fn allows_link(self, reader: UserRole) -> bool {
        use UserOperation as P;
        reader.can_enter_management()
            && reader.allows(match self {
                Self::Provider | Self::ProviderCredential => P::ProviderManagement,
                Self::PhysicalModel | Self::LogicalModel => P::ModelManagement,
                Self::RequestPatch => P::RequestPatchManagement,
                Self::RateCard | Self::PricingSchedule | Self::PricingAdjustment | Self::Fx => {
                    P::PricingManagement
                }
                Self::User | Self::UserKey => P::UserManagement,
                Self::UserWallet | Self::UserPlan => P::WalletManagement,
                Self::UserGroup | Self::GroupPolicy => P::GroupManagement,
                Self::KeyPolicy => P::KeyPolicyManagement,
                Self::DiagnosticSettings => P::DiagnosticsSettingsRead,
                Self::ModelBatch => P::ModelManagement,
            })
    }
}

macro_rules! operations {
    ($($kind:ident => ($permission:ident, $target:ident)),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        pub enum OperationKind { $($kind,)* }
        impl OperationKind {
            pub const ALL: &'static [Self] = &[$(Self::$kind,)*];
            pub const fn permission(self) -> UserOperation {
                match self { $(Self::$kind => UserOperation::$permission,)* }
            }
            pub const fn target_kind(self) -> TargetKind {
                match self { $(Self::$kind => TargetKind::$target,)* }
            }
        }
    }
}
operations! {
    ProviderCreate => (ProviderManagement, Provider),
    ProviderUpdate => (ProviderManagement, Provider),
    ProviderDelete => (ProviderManagement, Provider),
    ProviderBootstrap => (ProviderManagement, Provider),
    ProviderCredentialCreate => (ProviderManagement, ProviderCredential),
    ProviderCredentialUpdate => (ProviderManagement, ProviderCredential),
    ProviderCredentialDelete => (ProviderManagement, ProviderCredential),
    ProviderCredentialReveal => (SecretReveal, ProviderCredential),
    ModelCreate => (ModelManagement, PhysicalModel),
    ModelUpdate => (ModelManagement, PhysicalModel),
    ModelDelete => (ModelManagement, PhysicalModel),
    ModelBillingUpdate => (ModelManagement, PhysicalModel),
    ModelImport => (ProviderManagement, Provider),
    ModelBatchUpdate => (ModelManagement, ModelBatch),
    LogicalModelCreate => (ModelManagement, LogicalModel),
    LogicalModelUpdate => (ModelManagement, LogicalModel),
    LogicalModelDelete => (ModelManagement, LogicalModel),
    RequestPatchCreate => (RequestPatchManagement, RequestPatch),
    RequestPatchReplace => (RequestPatchManagement, RequestPatch),
    RequestPatchDelete => (RequestPatchManagement, RequestPatch),
    RateCardCreate => (PricingManagement, RateCard),
    RateCardVersionCreate => (PricingManagement, RateCard),
    RateCardVersionCancel => (PricingManagement, RateCard),
    PricingScheduleCreate => (PricingManagement, PricingSchedule),
    PricingScheduleUpdate => (PricingManagement, PricingSchedule),
    PricingScheduleVersionCreate => (PricingManagement, PricingSchedule),
    PricingScheduleVersionCancel => (PricingManagement, PricingSchedule),
    PricingAdjustmentCreate => (PricingManagement, PricingAdjustment),
    PricingAdjustmentStop => (PricingManagement, PricingAdjustment),
    PricingAdjustmentDelete => (PricingManagement, PricingAdjustment),
    FxManualRecord => (PricingManagement, Fx),
    FxSourceConfigure => (PricingManagement, Fx),
    UserCreate => (UserManagement, User),
    UserUpdate => (UserManagement, User),
    UserPasswordReset => (UserManagement, User),
    UserRoleChange => (UserRoleChange, User),
    UserTotpClear => (UserTotpClear, User),
    UserGroupCreate => (GroupManagement, UserGroup),
    UserGroupUpdate => (GroupManagement, UserGroup),
    UserGroupDelete => (GroupManagement, UserGroup),
    UserGroupMembersReplace => (GroupManagement, User),
    DefaultGroupSet => (GroupManagement, GroupPolicy),
    UserKeyCreate => (UserManagement, UserKey),
    UserKeyUpdate => (UserManagement, UserKey),
    UserKeyRotate => (UserManagement, UserKey),
    UserKeySecretReplace => (UserManagement, UserKey),
    UserKeyRevoke => (UserManagement, UserKey),
    UserKeyReveal => (UserManagement, UserKey),
    KeyPolicyUpdate => (KeyPolicyManagement, KeyPolicy),
    UserWalletAdjust => (WalletManagement, UserWallet),
    UserPlanReplace => (WalletManagement, UserPlan),
    UserPlanEnable => (WalletManagement, UserPlan),
    UserPlanDisable => (WalletManagement, UserPlan),
    DiagnosticSettingsUpdate => (DiagnosticsSettingsWrite, DiagnosticSettings),
}
impl OperationKind {
    pub const fn is_reveal(self) -> bool {
        matches!(self, Self::ProviderCredentialReveal | Self::UserKeyReveal)
    }
    pub const fn is_batch(self) -> bool {
        matches!(self, Self::ModelImport | Self::ModelBatchUpdate)
    }
    pub const fn readable_by(self, reader: UserRole) -> bool {
        reader.can_enter_management() && reader.allows(self.permission())
    }
}
