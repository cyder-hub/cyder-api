use serde::{Deserialize, Serialize};

use crate::{
    channel::ChannelType,
    cost::rate_card::CurrencyCode,
    credit::AccountCurrency,
    model::BillingScene,
    request_evidence::{ArtifactKindV4, RequestRecordId},
    user::{UserOperation, UserRole},
};

use super::OperationAuditError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationBoundary {
    DatabaseMutation,
    SensitiveAccess,
    /// Phased work outside a single business transaction, including a bounded
    /// import/batch orchestration. Its children still commit their own audit in
    /// each real transaction; parent success cannot replace those facts.
    ExternalCommand,
}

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
    Diagnostics,
    RequestArtifact,
    Statistics,
    ModelBatch,
    CostAnalysis,
    NotificationSettings,
    OperationsEvent,
}

/// Stable IDs survive deletion of the source object. No foreign key to mutable
/// Provider/User/Key roots is part of the audit identity contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum OperationTarget {
    /// An attempted command may fail before resolving a resource or owner.
    /// This is explicitly unresolved and can only carry FAILED/DENIED evidence.
    Unresolved {
        target_kind: TargetKind,
        requested_id: Option<super::OperationId>,
    },
    Provider {
        id: i64,
    },
    ProviderCredential {
        provider_id: i64,
        id: i64,
    },
    PhysicalModel {
        provider_id: i64,
        id: i64,
    },
    LogicalModel {
        id: i64,
    },
    RequestPatch {
        provider_id: i64,
        model_id: Option<i64>,
        id: i64,
    },
    RateCard {
        id: i64,
    },
    PricingSchedule {
        id: i64,
    },
    PricingAdjustment {
        model_id: i64,
        id: i64,
    },
    Fx {},
    User {
        id: i64,
    },
    UserKey {
        user_id: i64,
        id: i64,
    },
    UserWallet {
        user_id: i64,
        /// Preserved historical identity; current records are owned by User.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<i64>,
    },
    UserPlan {
        user_id: i64,
        /// Preserved historical identity; current records are owned by User.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<i64>,
    },
    UserGroup {
        id: i64,
    },
    GroupPolicy {},
    KeyPolicy {},
    DiagnosticSettings {},
    Diagnostics {
        provider_id: i64,
        model_id: i64,
    },
    RequestArtifact {
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
    },
    Statistics {},
    ModelBatch {},
    CostAnalysis {},
    NotificationSettings {},
    OperationsEvent {
        id: i64,
    },
}

impl OperationTarget {
    pub const fn kind(&self) -> TargetKind {
        match self {
            Self::Unresolved { target_kind, .. } => *target_kind,
            Self::Provider { .. } => TargetKind::Provider,
            Self::ProviderCredential { .. } => TargetKind::ProviderCredential,
            Self::PhysicalModel { .. } => TargetKind::PhysicalModel,
            Self::LogicalModel { .. } => TargetKind::LogicalModel,
            Self::RequestPatch { .. } => TargetKind::RequestPatch,
            Self::RateCard { .. } => TargetKind::RateCard,
            Self::PricingSchedule { .. } => TargetKind::PricingSchedule,
            Self::PricingAdjustment { .. } => TargetKind::PricingAdjustment,
            Self::Fx { .. } => TargetKind::Fx,
            Self::User { .. } => TargetKind::User,
            Self::UserKey { .. } => TargetKind::UserKey,
            Self::UserWallet { .. } => TargetKind::UserWallet,
            Self::UserPlan { .. } => TargetKind::UserPlan,
            Self::UserGroup { .. } => TargetKind::UserGroup,
            Self::GroupPolicy { .. } => TargetKind::GroupPolicy,
            Self::KeyPolicy { .. } => TargetKind::KeyPolicy,
            Self::DiagnosticSettings { .. } => TargetKind::DiagnosticSettings,
            Self::Diagnostics { .. } => TargetKind::Diagnostics,
            Self::RequestArtifact { .. } => TargetKind::RequestArtifact,
            Self::Statistics { .. } => TargetKind::Statistics,
            Self::ModelBatch { .. } => TargetKind::ModelBatch,
            Self::CostAnalysis { .. } => TargetKind::CostAnalysis,
            Self::NotificationSettings { .. } => TargetKind::NotificationSettings,
            Self::OperationsEvent { .. } => TargetKind::OperationsEvent,
        }
    }

    pub const fn user_id(&self) -> Option<i64> {
        match self {
            Self::Unresolved {
                target_kind: TargetKind::User,
                requested_id: Some(id),
            } => Some(id.get()),
            Self::User { id } => Some(*id),
            Self::UserKey { user_id, .. }
            | Self::UserWallet { user_id, .. }
            | Self::UserPlan { user_id, .. } => Some(*user_id),
            _ => None,
        }
    }

    pub fn validate(&self) -> Result<(), OperationAuditError> {
        let valid = match self {
            Self::Unresolved { .. } => true,
            Self::Provider { id }
            | Self::LogicalModel { id }
            | Self::RateCard { id }
            | Self::PricingSchedule { id }
            | Self::User { id }
            | Self::UserGroup { id }
            | Self::OperationsEvent { id } => *id > 0,
            Self::ProviderCredential { provider_id, id }
            | Self::PhysicalModel { provider_id, id } => *provider_id > 0 && *id > 0,
            Self::RequestPatch {
                provider_id,
                model_id,
                id,
            } => *provider_id > 0 && *id > 0 && model_id.is_none_or(|id| id > 0),
            Self::PricingAdjustment { model_id, id } => *model_id > 0 && *id > 0,
            Self::UserKey { user_id, id } => *user_id > 0 && *id > 0,
            Self::UserWallet { user_id, id } | Self::UserPlan { user_id, id } => {
                *user_id > 0 && id.is_none_or(|id| id > 0)
            }
            Self::Diagnostics {
                provider_id,
                model_id,
            } => *provider_id > 0 && *model_id > 0,
            Self::RequestArtifact { request_id, .. } => {
                RequestRecordId::parse(request_id.as_str()).is_ok()
            }
            Self::Fx { .. }
            | Self::GroupPolicy { .. }
            | Self::KeyPolicy { .. }
            | Self::DiagnosticSettings { .. }
            | Self::Statistics { .. }
            | Self::ModelBatch { .. }
            | Self::CostAnalysis { .. }
            | Self::NotificationSettings { .. } => true,
        };
        if valid {
            Ok(())
        } else {
            Err(OperationAuditError::InvalidTarget)
        }
    }
}

/// This whitelist carries only typed, safe facts. No String/Value/map, raw DTO,
/// patch values, URLs, headers, reason text, credential material or body bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum AuditSummary {
    /// No body-derived claims are made before a failed command is resolved.
    Attempt {},
    Batch {
        item_count: u32,
    },
    Provider {
        is_enabled: Option<bool>,
        channel: Option<ChannelType>,
        credential_changed: bool,
        balance_config_changed: bool,
    },
    /// Current Provider command contract; the previous Provider shape stays readable.
    ProviderConfig {
        is_enabled: Option<bool>,
        channel: Option<ChannelType>,
        credential_changed: bool,
        name_changed: bool,
        config_changed: bool,
    },
    Model {
        is_enabled: Option<bool>,
        billing_changed: bool,
        public_names_changed: bool,
        billing_scene: Option<BillingScene>,
        billing_profile_id: Option<super::OperationId>,
    },
    Patch {
        rule_count: u32,
        public_name_count: u32,
    },
    Pricing {
        version_id: Option<super::OperationId>,
        factor_ppm: Option<u32>,
        currency: Option<CurrencyCode>,
        effective_from: Option<i64>,
    },
    Fx {
        base_currency: Option<CurrencyCode>,
        quote_currency: Option<CurrencyCode>,
        rate_numerator: Option<i64>,
        rate_denominator: Option<i64>,
        automatic_enabled: Option<bool>,
    },
    User {
        is_enabled: Option<bool>,
        role: Option<UserRole>,
        limits_changed: bool,
        credential_revision: Option<i64>,
    },
    Security {
        password_changed: bool,
        totp_changed: bool,
        sessions_invalidated: bool,
        credential_revision: Option<i64>,
    },
    Key {
        is_enabled: Option<bool>,
        credential_changed: bool,
    },
    Wallet {
        operation_id: uuid::Uuid,
        operation: crate::credit::CreditAdjustmentOperation,
        requested_amount_picos: i64,
        amount_picos: i64,
        currency: AccountCurrency,
    },
    Plan {
        is_enabled: bool,
    },
    Group {
        member_count: u32,
        rule_count: u32,
    },
    GroupPolicy {
        default_group_id: Option<super::OperationId>,
    },
    KeyPolicy {
        max_keys: u32,
    },
    DiagnosticSettings {
        consumer_key_id: Option<super::OperationId>,
    },
    Access {},
    Execution {},
    NotificationSettings {
        webhook_enabled: bool,
        email_enabled: bool,
        secret_changed: bool,
    },
    Event {
        silence_until: Option<i64>,
        reason: Option<crate::operations::OperationsReason>,
    },
}

macro_rules! operation_kinds {
    ($($kind:ident => ($permission:ident, $target:ident, $summary:ident, $boundary:ident)),* $(,)?) => {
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
            pub const fn boundary(self) -> OperationBoundary {
                match self { $(Self::$kind => OperationBoundary::$boundary,)* }
            }
            pub fn accepts_summary(self, summary: &AuditSummary) -> bool {
                let current_provider = matches!(summary, AuditSummary::ProviderConfig { .. }) && matches!(self,
                    Self::ProviderCreate | Self::ProviderUpdate | Self::ProviderDelete | Self::ProviderBootstrap
                    | Self::ProviderCredentialCreate | Self::ProviderCredentialUpdate | Self::ProviderCredentialDelete);
                let matches = current_provider || matches!(summary, AuditSummary::Attempt { .. }) || match self { $(Self::$kind => matches!(summary, AuditSummary::$summary { .. }),)* };
                matches
                    && !matches!(summary, AuditSummary::Event { silence_until: Some(time), .. } if *time < 0)
                    && !matches!(summary, AuditSummary::Batch { item_count } if !(1..=100).contains(item_count))
                    && !matches!(summary, AuditSummary::Pricing { effective_from: Some(time), .. } if *time < 0)
                    && !matches!(summary, AuditSummary::Pricing { factor_ppm: Some(factor), .. } if *factor > 10_000_000)
                    && !matches!(summary, AuditSummary::User { credential_revision: Some(revision), .. }
                        | AuditSummary::Security { credential_revision: Some(revision), .. } if *revision < 0)
                    && !matches!(summary, AuditSummary::Wallet { operation_id, requested_amount_picos, operation, amount_picos, .. }
                        if operation_id.is_nil() || *requested_amount_picos < 0
                            || matches!(operation, crate::credit::CreditAdjustmentOperation::Add) && *amount_picos < 0
                            || matches!(operation, crate::credit::CreditAdjustmentOperation::Deduct) && *amount_picos > 0)
                    && match summary {
                        AuditSummary::Event { silence_until, reason } => match self {
                            Self::OperationsEventSilence => silence_until.is_some() && reason.is_some(),
                            Self::OperationsEventUnsilence => silence_until.is_none() && reason.is_none(),
                            Self::OperationsEventResend => silence_until.is_none() && reason.is_some(),
                            _ => false,
                        },
                        AuditSummary::Fx { base_currency, quote_currency, rate_numerator, rate_denominator, automatic_enabled } => match self {
                            Self::FxManualRecord => base_currency.is_some() && quote_currency.is_some()
                                && base_currency != quote_currency
                                && rate_numerator.is_some_and(|value| value > 0)
                                && rate_denominator.is_some_and(|value| value > 0)
                                && automatic_enabled.is_none(),
                            Self::FxSourceConfigure => base_currency.is_none() && quote_currency.is_none()
                                && rate_numerator.is_none() && rate_denominator.is_none()
                                && automatic_enabled.is_some(),
                            _ => false,
                        },
                        _ => true,
                    }
                    && !matches!(summary, AuditSummary::Model { billing_scene, billing_profile_id, .. } if billing_scene.is_some() != billing_profile_id.is_some())
                    && !matches!(summary, AuditSummary::Model { billing_changed, billing_scene: Some(_), .. }
                        if !*billing_changed || !matches!(self, Self::ModelBillingUpdate | Self::ModelBatchUpdate))
            }
            pub const fn is_self(self) -> bool {
                matches!(self.permission(), UserOperation::SelfAccount | UserOperation::SelfPassword | UserOperation::SelfTotp)
            }
        }
    };
}

operation_kinds! {
    ProviderCreate => (ProviderManagement, Provider, Provider, DatabaseMutation),
    ProviderUpdate => (ProviderManagement, Provider, Provider, DatabaseMutation),
    ProviderDelete => (ProviderManagement, Provider, Provider, DatabaseMutation),
    ProviderBootstrap => (ProviderManagement, Provider, Provider, DatabaseMutation),
    ProviderCredentialCreate => (ProviderManagement, ProviderCredential, Provider, DatabaseMutation),
    ProviderCredentialUpdate => (ProviderManagement, ProviderCredential, Provider, DatabaseMutation),
    ProviderCredentialDelete => (ProviderManagement, ProviderCredential, Provider, DatabaseMutation),
    ProviderCredentialReveal => (SecretReveal, ProviderCredential, Access, SensitiveAccess),
    ProviderCheck => (ProviderManagement, Provider, Execution, ExternalCommand),
    ModelCreate => (ModelManagement, PhysicalModel, Model, DatabaseMutation),
    ModelUpdate => (ModelManagement, PhysicalModel, Model, DatabaseMutation),
    ModelDelete => (ModelManagement, PhysicalModel, Model, DatabaseMutation),
    ModelBillingUpdate => (ModelManagement, PhysicalModel, Model, DatabaseMutation),
    ModelImport => (ProviderManagement, PhysicalModel, Model, DatabaseMutation),
    ModelImportCommand => (ProviderManagement, Provider, Batch, ExternalCommand),
    ModelBatchCommand => (ModelManagement, ModelBatch, Batch, ExternalCommand),
    ModelBatchUpdate => (ModelManagement, PhysicalModel, Model, DatabaseMutation),
    LogicalModelCreate => (ModelManagement, LogicalModel, Model, DatabaseMutation),
    LogicalModelUpdate => (ModelManagement, LogicalModel, Model, DatabaseMutation),
    LogicalModelDelete => (ModelManagement, LogicalModel, Model, DatabaseMutation),
    RequestPatchApplyCommand => (RequestPatchManagement, RequestPatch, Patch, ExternalCommand),
    RequestPatchCreate => (RequestPatchManagement, RequestPatch, Patch, DatabaseMutation),
    RequestPatchReplace => (RequestPatchManagement, RequestPatch, Patch, DatabaseMutation),
    RequestPatchDelete => (RequestPatchManagement, RequestPatch, Patch, DatabaseMutation),
    RateCardCreate => (PricingManagement, RateCard, Pricing, DatabaseMutation),
    RateCardVersionCreate => (PricingManagement, RateCard, Pricing, DatabaseMutation),
    RateCardVersionCancel => (PricingManagement, RateCard, Pricing, DatabaseMutation),
    PricingScheduleCreate => (PricingManagement, PricingSchedule, Pricing, DatabaseMutation),
    PricingScheduleUpdate => (PricingManagement, PricingSchedule, Pricing, DatabaseMutation),
    PricingScheduleVersionCreate => (PricingManagement, PricingSchedule, Pricing, DatabaseMutation),
    PricingScheduleVersionCancel => (PricingManagement, PricingSchedule, Pricing, DatabaseMutation),
    PricingAdjustmentCreate => (PricingManagement, PricingAdjustment, Pricing, DatabaseMutation),
    PricingAdjustmentStop => (PricingManagement, PricingAdjustment, Pricing, DatabaseMutation),
    PricingAdjustmentDelete => (PricingManagement, PricingAdjustment, Pricing, DatabaseMutation),
    FxManualRecord => (PricingManagement, Fx, Fx, DatabaseMutation),
    FxSourceConfigure => (PricingManagement, Fx, Fx, DatabaseMutation),
    FxRefresh => (PricingManagement, Fx, Execution, ExternalCommand),
    UserCreate => (UserManagement, User, User, DatabaseMutation),
    UserUpdate => (UserManagement, User, User, DatabaseMutation),
    UserPasswordReset => (UserManagement, User, Security, DatabaseMutation),
    UserRoleChange => (UserRoleChange, User, User, DatabaseMutation),
    UserTotpClear => (UserTotpClear, User, Security, DatabaseMutation),
    SelfPasswordChange => (SelfPassword, User, Security, DatabaseMutation),
    SelfTotpSecretIssue => (SelfTotp, User, Access, SensitiveAccess),
    SelfTotpEnroll => (SelfTotp, User, Security, DatabaseMutation),
    SelfTotpReplace => (SelfTotp, User, Security, DatabaseMutation),
    SelfTotpDisable => (SelfTotp, User, Security, DatabaseMutation),
    SelfTotpRecovery => (SelfTotp, User, Security, DatabaseMutation),
    SelfLogoutAll => (SelfAccount, User, Security, DatabaseMutation),
    UserGroupCreate => (GroupManagement, UserGroup, Group, DatabaseMutation),
    UserGroupUpdate => (GroupManagement, UserGroup, Group, DatabaseMutation),
    UserGroupDelete => (GroupManagement, UserGroup, Group, DatabaseMutation),
    UserGroupMembersReplace => (GroupManagement, User, Group, DatabaseMutation),
    DefaultGroupSet => (GroupManagement, GroupPolicy, GroupPolicy, DatabaseMutation),
    UserKeyCreate => (UserManagement, UserKey, Key, DatabaseMutation),
    UserKeyUpdate => (UserManagement, UserKey, Key, DatabaseMutation),
    UserKeyRotate => (UserManagement, UserKey, Key, DatabaseMutation),
    UserKeySecretReplace => (UserManagement, UserKey, Key, DatabaseMutation),
    UserKeyRevoke => (UserManagement, UserKey, Key, DatabaseMutation),
    UserKeyReveal => (UserManagement, UserKey, Access, SensitiveAccess),
    KeyPolicyUpdate => (KeyPolicyManagement, KeyPolicy, KeyPolicy, DatabaseMutation),
    UserWalletAdjust => (WalletManagement, UserWallet, Wallet, DatabaseMutation),
    UserPlanReplace => (WalletManagement, UserPlan, Plan, DatabaseMutation),
    UserPlanEnable => (WalletManagement, UserPlan, Plan, DatabaseMutation),
    UserPlanDisable => (WalletManagement, UserPlan, Plan, DatabaseMutation),
    ArtifactRead => (OperationsRead, RequestArtifact, Access, SensitiveAccess),
    DiagnosticExecute => (DiagnosticsExecute, Diagnostics, Execution, ExternalCommand),
    DiagnosticSettingsUpdate => (DiagnosticsSettingsWrite, DiagnosticSettings, DiagnosticSettings, DatabaseMutation),
    StatisticsReconcile => (SystemGovernance, Statistics, Execution, ExternalCommand),
    StatisticsRepair => (SystemGovernance, Statistics, Execution, ExternalCommand),
    CostReconcile => (SystemGovernance, CostAnalysis, Execution, ExternalCommand),
    CostUsdBackfill => (SystemGovernance, CostAnalysis, Execution, ExternalCommand),
    NotificationSettingsUpdate => (SystemGovernance, NotificationSettings, NotificationSettings, DatabaseMutation),
    NotificationTest => (SystemGovernance, NotificationSettings, Execution, ExternalCommand),
    OperationsEventSilence => (OperationsEventManage, OperationsEvent, Event, DatabaseMutation),
    OperationsEventUnsilence => (OperationsEventManage, OperationsEvent, Event, DatabaseMutation),
    OperationsEventResend => (OperationsEventManage, OperationsEvent, Event, DatabaseMutation),
}
