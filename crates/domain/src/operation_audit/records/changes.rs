use super::{EntityId, OperationKind, RecordError, RecordTarget, TargetKind};
use crate::{
    model::{BillingScene, ModelCapability},
    user::UserRole,
    user_group::{GroupAction, GroupModelRule, GroupRuleTarget},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValueChange<T> {
    pub before: T,
    pub after: T,
}
impl<T: PartialEq> ValueChange<T> {
    fn validate(&self) -> Result<(), RecordError> {
        if self.before == self.after {
            Err(RecordError::EmptyChange)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "field",
    content = "change",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum FieldChange {
    Name(ValueChange<Option<String>>),
    Nickname(ValueChange<Option<String>>),
    ProviderKey(ValueChange<Option<String>>),
    PublicName(ValueChange<Option<String>>),
    PatchSuffix(ValueChange<Option<String>>),
    Enabled(ValueChange<Option<bool>>),
    Role(ValueChange<Option<UserRole>>),
    AdmissionRpm(ValueChange<Option<u32>>),
    AdmissionConcurrency(ValueChange<Option<u32>>),
    KeyExpiresAt(ValueChange<Option<i64>>),
    DefaultGroup(ValueChange<Option<EntityId>>),
    MaxKeys(ValueChange<Option<u32>>),
    DiagnosticConsumerKey(ValueChange<Option<EntityId>>),
    FxAutomaticEnabled(ValueChange<Option<bool>>),
    GroupDefaultAction(ValueChange<Option<GroupAction>>),
    AdjustmentFactorPermille(ValueChange<Option<u32>>),
    StartsAt(ValueChange<Option<i64>>),
    EndsAt(ValueChange<Option<i64>>),
    /// The description changed; free-form description text is not copied.
    DescriptionEdited,
}
impl FieldChange {
    fn validate(&self, kind: OperationKind) -> Result<(), RecordError> {
        use TargetKind as T;
        let target = kind.target_kind();
        let allowed = match self {
            Self::Name(c)
            | Self::Nickname(c)
            | Self::ProviderKey(c)
            | Self::PublicName(c)
            | Self::PatchSuffix(c) => {
                c.validate()?;
                if [&c.before, &c.after]
                    .into_iter()
                    .flatten()
                    .any(|s| s.is_empty() || s.chars().any(char::is_control))
                {
                    return Err(RecordError::InvalidChange);
                }
                match self {
                    Self::Nickname(_) => target == T::User,
                    Self::ProviderKey(_) => target == T::Provider,
                    Self::PublicName(_) => matches!(target, T::PhysicalModel | T::LogicalModel),
                    Self::PatchSuffix(_) => target == T::RequestPatch,
                    _ => matches!(
                        target,
                        T::Provider | T::UserGroup | T::UserKey | T::RateCard | T::PricingSchedule
                    ),
                }
            }
            Self::Enabled(c) => {
                c.validate()?;
                matches!(
                    target,
                    T::Provider
                        | T::ProviderCredential
                        | T::PhysicalModel
                        | T::LogicalModel
                        | T::User
                        | T::UserKey
                        | T::UserGroup
                        | T::UserPlan
                )
            }
            Self::Role(c) => {
                c.validate()?;
                matches!(
                    kind,
                    OperationKind::UserCreate | OperationKind::UserRoleChange
                )
            }
            Self::AdmissionRpm(c) | Self::AdmissionConcurrency(c) => {
                c.validate()?;
                if c.before == Some(0) || c.after == Some(0) {
                    return Err(RecordError::InvalidChange);
                }
                target == T::User
            }
            Self::MaxKeys(c) => {
                c.validate()?;
                if c.before == Some(0) || c.after == Some(0) {
                    return Err(RecordError::InvalidChange);
                }
                target == T::KeyPolicy
            }
            Self::KeyExpiresAt(c) | Self::StartsAt(c) | Self::EndsAt(c) => {
                c.validate()?;
                if c.before.is_some_and(|t| t < 0) || c.after.is_some_and(|t| t < 0) {
                    return Err(RecordError::InvalidChange);
                }
                match self {
                    Self::KeyExpiresAt(_) => target == T::UserKey,
                    _ => target == T::PricingAdjustment,
                }
            }
            Self::DefaultGroup(c) => {
                c.validate()?;
                match kind {
                    OperationKind::DefaultGroupSet => true,
                    OperationKind::UserGroupDelete | OperationKind::UserGroupUpdate => {
                        c.before.is_some() && c.after.is_none()
                    }
                    _ => false,
                }
            }
            Self::DiagnosticConsumerKey(c) => {
                c.validate()?;
                target == T::DiagnosticSettings
            }
            Self::FxAutomaticEnabled(c) => {
                c.validate()?;
                kind == OperationKind::FxSourceConfigure
            }
            Self::GroupDefaultAction(c) => {
                c.validate()?;
                target == T::UserGroup
            }
            Self::AdjustmentFactorPermille(c) => {
                c.validate()?;
                if c.before.is_some_and(|v| v > 1_000_000) || c.after.is_some_and(|v| v > 1_000_000)
                {
                    return Err(RecordError::InvalidChange);
                }
                target == T::PricingAdjustment
            }
            Self::DescriptionEdited => matches!(
                target,
                T::Provider
                    | T::ProviderCredential
                    | T::PhysicalModel
                    | T::LogicalModel
                    | T::RequestPatch
                    | T::RateCard
                    | T::PricingSchedule
                    | T::PricingAdjustment
                    | T::UserGroup
                    | T::UserKey
            ),
        };
        if allowed && kind != OperationKind::UserGroupMembersReplace {
            Ok(())
        } else {
            Err(RecordError::ContentMismatch)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetChange<T> {
    pub added: Vec<T>,
    pub removed: Vec<T>,
}
impl<T: PartialEq> SetChange<T> {
    fn validate(&self) -> Result<(), RecordError> {
        if self.added.is_empty() && self.removed.is_empty() {
            return Err(RecordError::EmptyChange);
        }
        for (index, item) in self.added.iter().enumerate() {
            if self.added[..index].contains(item) || self.removed.contains(item) {
                return Err(RecordError::InvalidChange);
            }
        }
        for (index, item) in self.removed.iter().enumerate() {
            if self.removed[..index].contains(item) {
                return Err(RecordError::InvalidChange);
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "field",
    content = "change",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum SetFieldChange {
    ModelCapabilities(SetChange<ModelCapability>),
    UserGroups(SetChange<EntityId>),
    GroupRules(SetChange<GroupRule>),
}

/// A selected rule projection keeps full-width IDs exact in saved/API JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupRule {
    pub effect: GroupAction,
    pub target: RecordTarget,
}
impl TryFrom<GroupModelRule> for GroupRule {
    type Error = RecordError;
    fn try_from(rule: GroupModelRule) -> Result<Self, Self::Error> {
        let rule = GroupModelRule::try_new(rule.effect, rule.target)
            .map_err(|_| RecordError::InvalidChange)?;
        let (kind, id) = match rule.target {
            GroupRuleTarget::Provider(id) => (TargetKind::Provider, id),
            GroupRuleTarget::Model(id) => (TargetKind::PhysicalModel, id),
            GroupRuleTarget::LogicalModel(id) => (TargetKind::LogicalModel, id),
        };
        Ok(Self {
            effect: rule.effect,
            target: RecordTarget {
                kind,
                id: Some(EntityId::new(id)?),
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "scene",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum VersionKind {
    Provider,
    PhysicalModel,
    ModelBillingProfile(BillingScene),
    LogicalModel,
    RequestPatch,
    RateCard,
    PricingSchedule,
    UserPlan,
}
impl VersionKind {
    fn target(self) -> TargetKind {
        match self {
            Self::Provider => TargetKind::Provider,
            Self::PhysicalModel | Self::ModelBillingProfile(_) => TargetKind::PhysicalModel,
            Self::LogicalModel => TargetKind::LogicalModel,
            Self::RequestPatch => TargetKind::RequestPatch,
            Self::RateCard => TargetKind::RateCard,
            Self::PricingSchedule => TargetKind::PricingSchedule,
            Self::UserPlan => TargetKind::UserPlan,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "change",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum VersionReference {
    Advanced {
        version_kind: VersionKind,
        before: Option<EntityId>,
        after: EntityId,
    },
    /// Cancellation/deletion references the existing immutable version.
    Retained {
        version_kind: VersionKind,
        id: EntityId,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleChange {
    Created,
    Deleted,
    Revoked,
    Archived,
    Stopped,
    VersionCancelled,
    SessionsInvalidated,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SecretField {
    ProviderCredential,
    UserPassword,
    UserTotp,
    UserKey,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SecretAction {
    Set,
    Replaced,
    Cleared,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretChange {
    pub field: SecretField,
    pub action: SecretAction,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum FinancialReference {
    WalletAdjustment {
        adjustment_receipt_id: uuid::Uuid,
        transaction_id: Option<EntityId>,
    },
    ManualFx {
        fact_id: EntityId,
    },
    PlanGrant {
        cycle_id: EntityId,
        transaction_id: EntityId,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "id",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum RelatedOwner {
    Provider(EntityId),
    PhysicalModel(EntityId),
    User(EntityId),
}

/// Values are selected from actual business state, never a serialized request DTO.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<RelatedOwner>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<SetFieldChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<VersionReference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifecycle: Vec<LifecycleChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<SecretChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub financial: Vec<FinancialReference>,
}
impl Changes {
    pub fn has_effect(&self) -> bool {
        !self.fields.is_empty()
            || !self.sets.is_empty()
            || !self.lifecycle.is_empty()
            || !self.secrets.is_empty()
            || !self.financial.is_empty()
            || self
                .versions
                .iter()
                .any(|v| matches!(v, VersionReference::Advanced { .. }))
    }
    pub(super) fn validate(&self, kind: OperationKind) -> Result<(), RecordError> {
        let target = kind.target_kind();
        if kind.is_reveal() || kind.is_batch() {
            return Err(RecordError::ContentMismatch);
        }
        if let Some(owner) = self.owner {
            let valid = match owner {
                RelatedOwner::Provider(_) => matches!(
                    target,
                    TargetKind::ProviderCredential
                        | TargetKind::PhysicalModel
                        | TargetKind::RequestPatch
                ),
                RelatedOwner::PhysicalModel(_) => matches!(
                    target,
                    TargetKind::RequestPatch | TargetKind::PricingAdjustment
                ),
                RelatedOwner::User(_) => target == TargetKind::UserKey,
            };
            if !valid {
                return Err(RecordError::ContentMismatch);
            }
        }
        for change in &self.fields {
            change.validate(kind)?;
        }
        for (index, change) in self.fields.iter().enumerate() {
            if self.fields[..index]
                .iter()
                .any(|prior| std::mem::discriminant(prior) == std::mem::discriminant(change))
            {
                return Err(RecordError::InvalidChange);
            }
        }
        for change in &self.sets {
            let allowed = match change {
                SetFieldChange::ModelCapabilities(c) => {
                    c.validate()?;
                    matches!(target, TargetKind::PhysicalModel | TargetKind::LogicalModel)
                }
                SetFieldChange::UserGroups(c) => {
                    c.validate()?;
                    matches!(
                        kind,
                        OperationKind::UserGroupMembersReplace
                            | OperationKind::UserCreate
                            | OperationKind::UserUpdate
                    )
                }
                SetFieldChange::GroupRules(c) => {
                    c.validate()?;
                    for r in c.added.iter().chain(&c.removed) {
                        if !matches!(
                            r.target.kind,
                            TargetKind::Provider
                                | TargetKind::PhysicalModel
                                | TargetKind::LogicalModel
                        ) || r.target.id.is_none()
                        {
                            return Err(RecordError::InvalidChange);
                        }
                    }
                    target == TargetKind::UserGroup
                }
            };
            if !allowed {
                return Err(RecordError::ContentMismatch);
            }
        }
        for reference in &self.versions {
            let version = match reference {
                VersionReference::Advanced {
                    version_kind,
                    before,
                    after,
                } => {
                    if *before == Some(*after) {
                        return Err(RecordError::EmptyChange);
                    }
                    *version_kind
                }
                VersionReference::Retained { version_kind, .. } => *version_kind,
            };
            if version.target() != target {
                return Err(RecordError::ContentMismatch);
            }
        }
        for lifecycle in &self.lifecycle {
            let valid = match lifecycle {
                LifecycleChange::Created | LifecycleChange::Deleted => !target.is_global(),
                LifecycleChange::Revoked => {
                    matches!(target, TargetKind::UserKey | TargetKind::ProviderCredential)
                }
                LifecycleChange::Archived => target == TargetKind::PricingSchedule,
                LifecycleChange::VersionCancelled => {
                    matches!(target, TargetKind::RateCard | TargetKind::PricingSchedule)
                }
                LifecycleChange::Stopped => target == TargetKind::PricingAdjustment,
                LifecycleChange::SessionsInvalidated => target == TargetKind::User,
            };
            if !valid {
                return Err(RecordError::ContentMismatch);
            }
        }
        for change in &self.secrets {
            let allowed = match change.field {
                SecretField::ProviderCredential => {
                    target == TargetKind::ProviderCredential
                        || kind == OperationKind::ProviderBootstrap
                }
                SecretField::UserKey => target == TargetKind::UserKey,
                SecretField::UserPassword => matches!(
                    kind,
                    OperationKind::UserCreate | OperationKind::UserPasswordReset
                ),
                SecretField::UserTotp => {
                    kind == OperationKind::UserTotpClear && change.action == SecretAction::Cleared
                }
            };
            if !allowed {
                return Err(RecordError::ContentMismatch);
            }
        }
        for reference in &self.financial {
            let allowed = match reference {
                FinancialReference::WalletAdjustment {
                    adjustment_receipt_id,
                    ..
                } => kind == OperationKind::UserWalletAdjust && !adjustment_receipt_id.is_nil(),
                FinancialReference::ManualFx { .. } => kind == OperationKind::FxManualRecord,
                FinancialReference::PlanGrant { .. } => target == TargetKind::UserPlan,
            };
            if !allowed {
                return Err(RecordError::ContentMismatch);
            }
        }
        if kind == OperationKind::UserGroupMembersReplace
            && (self.owner.is_some()
                || !self.versions.is_empty()
                || !self.lifecycle.is_empty()
                || !self.secrets.is_empty()
                || !self.financial.is_empty())
        {
            return Err(RecordError::ContentMismatch);
        }
        Ok(())
    }
}
