//! Current six-column model × scene accounting versions.
use super::{BillingScene, CapabilityContractError, ModelBillingProfileRoot};
use crate::cost::accounting::AccountingMode;
use serde::{Deserialize, Serialize};
pub type ModelAccountingProfileRoot = ModelBillingProfileRoot;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelAccountingProfileVersion {
    pub id: i64,
    pub profile_id: i64,
    pub model_id: i64,
    pub accounting_mode: AccountingMode,
    pub rate_card_id: Option<i64>,
    pub created_at: i64,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelAccountingProfileDraft {
    pub accounting_mode: AccountingMode,
    pub rate_card_id: Option<i64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountingRateCardBinding {
    pub id: i64,
    pub scene: BillingScene,
    pub archived: bool,
}
impl ModelAccountingProfileDraft {
    pub fn validate_admin_binding(&self) -> Result<(), CapabilityContractError> {
        if self.rate_card_id.is_some_and(|id| id <= 0) {
            return Err(CapabilityContractError::InvalidValue);
        }
        if self.accounting_mode.requires_wallet() && self.rate_card_id.is_none() {
            return Err(CapabilityContractError::WalletRequiresRateCard);
        }
        Ok(())
    }
    /// An archived card may remain the same existing binding; new references are closed.
    pub fn validate_binding(
        &self,
        scene: BillingScene,
        previous: Option<i64>,
        target: Option<AccountingRateCardBinding>,
    ) -> Result<(), CapabilityContractError> {
        self.validate_admin_binding()?;
        match (self.rate_card_id, target) {
            (None, None) => Ok(()),
            (Some(id), Some(card))
                if id == card.id
                    && scene == card.scene
                    && (!card.archived || previous == Some(id)) =>
            {
                Ok(())
            }
            _ => Err(CapabilityContractError::InvalidOwnership),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedModelAccountingProfile {
    pub root: ModelAccountingProfileRoot,
    pub current: ModelAccountingProfileVersion,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelAccountingProfileMutationPlan {
    Noop {
        profile_id: i64,
        model_id: i64,
        expected_revision: i64,
        current_version_id: i64,
    },
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        version: ModelAccountingProfileVersion,
    },
}
impl VersionedModelAccountingProfile {
    pub fn validate(&self) -> Result<(), CapabilityContractError> {
        if self.root.id <= 0
            || self.root.model_id <= 0
            || self.current.id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.profile_id != self.root.id
            || self.current.model_id != self.root.model_id
            || self.root.revision < 0
            || self.root.created_at < 0
            || self.root.updated_at < self.root.created_at
            || self.current.created_at < self.root.created_at
            || self.current.created_at > self.root.updated_at
        {
            return Err(CapabilityContractError::InvalidOwnership);
        }
        ModelAccountingProfileDraft {
            accounting_mode: self.current.accounting_mode,
            rate_card_id: self.current.rate_card_id,
        }
        .validate_admin_binding()
    }
    pub fn has_required_binding(&self) -> bool {
        !self.current.accounting_mode.requires_wallet() || self.current.rate_card_id.is_some()
    }
    pub fn plan_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ModelAccountingProfileDraft,
    ) -> Result<ModelAccountingProfileMutationPlan, CapabilityContractError> {
        self.validate()?;
        draft.validate_admin_binding()?;
        if expected_revision != self.root.revision {
            return Err(CapabilityContractError::RevisionConflict);
        }
        if now < self.root.updated_at {
            return Err(CapabilityContractError::InvalidValue);
        }
        if draft.accounting_mode == self.current.accounting_mode
            && draft.rate_card_id == self.current.rate_card_id
        {
            return Ok(ModelAccountingProfileMutationPlan::Noop {
                profile_id: self.root.id,
                model_id: self.root.model_id,
                expected_revision,
                current_version_id: self.current.id,
            });
        }
        if new_version_id <= 0 || new_version_id == self.current.id {
            return Err(CapabilityContractError::InvalidValue);
        }
        Ok(ModelAccountingProfileMutationPlan::AppendVersion {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(CapabilityContractError::Overflow)?,
            version: ModelAccountingProfileVersion {
                id: new_version_id,
                profile_id: self.root.id,
                model_id: self.root.model_id,
                accounting_mode: draft.accounting_mode,
                rate_card_id: draft.rate_card_id,
                created_at: now,
            },
        })
    }
    pub fn validate_plan(
        &self,
        plan: &ModelAccountingProfileMutationPlan,
        now: i64,
    ) -> Result<(), CapabilityContractError> {
        self.validate()?;
        match plan {
            ModelAccountingProfileMutationPlan::Noop {
                profile_id,
                model_id,
                expected_revision,
                current_version_id,
            } => {
                if *expected_revision != self.root.revision {
                    return Err(CapabilityContractError::RevisionConflict);
                }
                if *profile_id != self.root.id
                    || *model_id != self.root.model_id
                    || *current_version_id != self.current.id
                    || now < self.root.updated_at
                {
                    return Err(CapabilityContractError::InvalidOwnership);
                }
            }
            ModelAccountingProfileMutationPlan::AppendVersion {
                expected_revision,
                version,
                ..
            } => {
                let expected = self.plan_update(
                    *expected_revision,
                    version.id,
                    now,
                    ModelAccountingProfileDraft {
                        accounting_mode: version.accounting_mode,
                        rate_card_id: version.rate_card_id,
                    },
                )?;
                if &expected != plan {
                    return Err(CapabilityContractError::InvalidValue);
                }
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests;
