//! Immutable model × scene accounting profiles. This is introduced before the
//! runtime switch so the new contract can be validated independently.

use serde::{Deserialize, Serialize};

use super::{CapabilityContractError, ModelBillingProfileRoot, VersionedModelBillingProfile};
use crate::cost::accounting::AccountingMode;

pub type ModelAccountingProfileRoot = ModelBillingProfileRoot;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelAccountingProfileVersion {
    pub id: i64,
    pub profile_id: i64,
    pub model_id: i64,
    pub version_no: i64,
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

impl ModelAccountingProfileDraft {
    /// Manager write validation only. Retained configurations remain readable;
    /// effective prices, schedules and FX remain dispatch responsibilities.
    pub fn validate_admin_binding(&self) -> Result<(), CapabilityContractError> {
        if self.accounting_mode.requires_wallet() && self.rate_card_id.is_none() {
            return Err(CapabilityContractError::WalletRequiresRateCard);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedModelAccountingProfile {
    pub root: ModelAccountingProfileRoot,
    pub current: ModelAccountingProfileVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelAccountingProfileMutationPlan {
    Noop,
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
            || self.current.version_no <= 0
            || self.root.revision < 0
            || self.root.created_at < 0
            || self.root.updated_at < self.root.created_at
            || self.current.created_at < self.root.created_at
            || self.current.created_at > self.root.updated_at
            || self.current.rate_card_id.is_some_and(|id| id <= 0)
        {
            return Err(CapabilityContractError::InvalidOwnership);
        }
        Ok(())
    }

    /// Only checks the binding prerequisite; effective prices, schedule, FX
    /// and wallet checks are owned by dispatch preflight.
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
        if expected_revision != self.root.revision {
            return Err(CapabilityContractError::RevisionConflict);
        }
        if new_version_id <= 0
            || new_version_id == self.current.id
            || now < self.root.updated_at
            || draft.rate_card_id.is_some_and(|id| id <= 0)
        {
            return Err(CapabilityContractError::InvalidValue);
        }
        if draft.accounting_mode == self.current.accounting_mode
            && draft.rate_card_id == self.current.rate_card_id
        {
            return Ok(ModelAccountingProfileMutationPlan::Noop);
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
                version_no: self
                    .current
                    .version_no
                    .checked_add(1)
                    .ok_or(CapabilityContractError::Overflow)?,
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
        let ModelAccountingProfileMutationPlan::AppendVersion {
            expected_revision,
            version,
            ..
        } = plan
        else {
            return self.validate();
        };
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
        Ok(())
    }

    /// Returns a new versioned aggregate, leaving the caller's legacy snapshot
    /// untouched. Migration ownership must append this exactly once per root.
    pub fn upgrade_legacy(
        previous: &VersionedModelBillingProfile,
        new_version_id: i64,
        now: i64,
    ) -> Result<Self, CapabilityContractError> {
        previous.validate()?;
        if previous.current.id <= 0
            || new_version_id <= 0
            || new_version_id == previous.current.id
            || now < previous.root.updated_at
            || now < previous.current.created_at
        {
            return Err(CapabilityContractError::InvalidValue);
        }
        let mut root = previous.root.clone();
        root.current_version_id = new_version_id;
        root.revision = root
            .revision
            .checked_add(1)
            .ok_or(CapabilityContractError::Overflow)?;
        root.updated_at = now;
        let current = ModelAccountingProfileVersion {
            id: new_version_id,
            profile_id: root.id,
            model_id: root.model_id,
            version_no: previous
                .current
                .version_no
                .checked_add(1)
                .ok_or(CapabilityContractError::Overflow)?,
            accounting_mode: AccountingMode::for_configuration_upgrade(previous.current.mode),
            rate_card_id: previous.current.rate_card_id,
            created_at: now,
        };
        let upgraded = Self { root, current };
        upgraded.validate()?;
        Ok(upgraded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        enums::BillingMode,
        model::{BillingScene, ModelBillingProfileVersion},
    };

    #[test]
    fn manager_binding_validation_covers_four_modes_without_rejecting_retained_snapshots() {
        for mode in AccountingMode::ALL {
            for card in [None, Some(40)] {
                let draft = ModelAccountingProfileDraft {
                    accounting_mode: mode,
                    rate_card_id: card,
                };
                assert_eq!(
                    draft.validate_admin_binding().is_ok(),
                    !mode.requires_wallet() || card.is_some()
                );
                let retained = VersionedModelAccountingProfile::upgrade_legacy(
                    &old(BillingMode::Metered, card),
                    12,
                    3,
                )
                .unwrap();
                assert!(retained.validate().is_ok());
            }
        }
        for wallet in [false, true] {
            for cost in [false, true] {
                let mode = AccountingMode::from_switches(wallet, cost);
                assert_eq!(mode.requires_wallet(), wallet);
                assert_eq!(mode.includes_cost(), cost);
            }
        }
    }

    fn old(mode: BillingMode, card: Option<i64>) -> VersionedModelBillingProfile {
        VersionedModelBillingProfile {
            root: ModelBillingProfileRoot {
                id: 10,
                model_id: 20,
                scene: BillingScene::Conversation,
                current_version_id: 11,
                revision: 2,
                created_at: 1,
                updated_at: 2,
            },
            current: ModelBillingProfileVersion {
                id: 11,
                profile_id: 10,
                model_id: 20,
                version_no: 3,
                mode,
                rate_card_id: card,
                created_at: 2,
            },
        }
    }

    #[test]
    fn upgrade_appends_new_identity_preserves_binding_and_retained_bytes() {
        for mode in [BillingMode::Free, BillingMode::Metered] {
            for card in [None, Some(40)] {
                let previous = old(mode, card);
                let before = serde_json::to_vec(&previous.current).unwrap();
                let next =
                    VersionedModelAccountingProfile::upgrade_legacy(&previous, 12, 3).unwrap();
                assert_eq!(next.root.revision, 3);
                assert_eq!(next.current.version_no, 4);
                assert_eq!(next.current.id, 12);
                assert_eq!(next.current.rate_card_id, card);
                assert_eq!(
                    next.current.accounting_mode,
                    AccountingMode::for_configuration_upgrade(mode)
                );
                assert_eq!(
                    next.has_required_binding(),
                    mode == BillingMode::Free || card.is_some()
                );
                assert_eq!(serde_json::to_vec(&previous.current).unwrap(), before);
                assert_eq!(previous.root.current_version_id, 11);
            }
        }
    }

    #[test]
    fn wire_drafts_reject_legacy_unknown_and_duplicate_policy_sources() {
        assert_eq!(
            ModelAccountingProfileDraft::default().accounting_mode,
            AccountingMode::CostOnly
        );
        for mode in AccountingMode::ALL {
            let draft = ModelAccountingProfileDraft {
                accounting_mode: mode,
                rate_card_id: Some(40),
            };
            let wire = serde_json::to_value(&draft).unwrap();
            assert_eq!(
                serde_json::from_value::<ModelAccountingProfileDraft>(wire.clone()).unwrap(),
                draft
            );
            for field in ["deduct_wallet", "include_cost", "billing_mode", "mode"] {
                let mut invalid = wire.clone();
                invalid[field] = serde_json::json!(true);
                assert!(serde_json::from_value::<ModelAccountingProfileDraft>(invalid).is_err());
            }
        }
        for value in ["FREE", "METERED", "UNCLASSIFIED", "UNKNOWN"] {
            assert!(
                serde_json::from_value::<ModelAccountingProfileDraft>(
                    serde_json::json!({"accounting_mode":value})
                )
                .is_err()
            );
        }
    }

    #[test]
    fn policy_changes_require_a_fresh_version_and_cas_without_mutating_current() {
        let profile = VersionedModelAccountingProfile::upgrade_legacy(
            &old(BillingMode::Free, Some(40)),
            12,
            3,
        )
        .unwrap();
        for mode in AccountingMode::ALL {
            let plan = profile
                .plan_update(
                    3,
                    13,
                    4,
                    ModelAccountingProfileDraft {
                        accounting_mode: mode,
                        rate_card_id: Some(40),
                    },
                )
                .unwrap();
            profile.validate_plan(&plan, 4).unwrap();
            if mode == AccountingMode::CostOnly {
                assert_eq!(plan, ModelAccountingProfileMutationPlan::Noop);
            } else {
                let ModelAccountingProfileMutationPlan::AppendVersion {
                    new_revision,
                    version,
                    ..
                } = plan
                else {
                    panic!("expected append");
                };
                assert_eq!(new_revision, 4);
                assert_eq!(version.version_no, 5);
                assert_eq!(version.id, 13);
                assert_eq!(version.accounting_mode, mode);
            }
            assert_eq!(profile.current.accounting_mode, AccountingMode::CostOnly);
        }
        assert!(
            profile
                .plan_update(2, 13, 4, ModelAccountingProfileDraft::default())
                .is_err()
        );
        for id in [0, -1, 12] {
            assert!(
                profile
                    .plan_update(3, id, 4, ModelAccountingProfileDraft::default())
                    .is_err()
            );
        }
        assert!(
            profile
                .plan_update(3, 13, 2, ModelAccountingProfileDraft::default())
                .is_err()
        );
        assert!(
            profile
                .plan_update(
                    3,
                    13,
                    4,
                    ModelAccountingProfileDraft {
                        accounting_mode: AccountingMode::CostOnly,
                        rate_card_id: Some(0)
                    }
                )
                .is_err()
        );
        let mut plan = profile
            .plan_update(
                3,
                13,
                4,
                ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::WalletOnly,
                    rate_card_id: Some(40),
                },
            )
            .unwrap();
        if let ModelAccountingProfileMutationPlan::AppendVersion { version, .. } = &mut plan {
            version.model_id = 99;
        }
        assert!(profile.validate_plan(&plan, 4).is_err());
    }

    #[test]
    fn illegal_identity_and_version_overflow_cannot_create_new_profiles() {
        let previous = old(BillingMode::Metered, None);
        for id in [0, -1, 11] {
            assert!(VersionedModelAccountingProfile::upgrade_legacy(&previous, id, 3).is_err());
        }
        let mut invalid = previous.clone();
        invalid.current.version_no = i64::MAX;
        assert_eq!(
            VersionedModelAccountingProfile::upgrade_legacy(&invalid, 12, 3),
            Err(CapabilityContractError::Overflow)
        );
        let mut current =
            VersionedModelAccountingProfile::upgrade_legacy(&previous, 12, 3).unwrap();
        current.root.id = 0;
        assert!(current.validate().is_err());
        let mut current =
            VersionedModelAccountingProfile::upgrade_legacy(&previous, 12, 3).unwrap();
        current.root.revision = i64::MAX;
        assert_eq!(
            current.plan_update(i64::MAX, 13, 4, ModelAccountingProfileDraft::default()),
            Err(CapabilityContractError::Overflow)
        );
    }
}
