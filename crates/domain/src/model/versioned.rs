use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::enums::{BillingMode, ModelKind};

// Match the persisted Model public/upstream columns independently. Public
// directory names may additionally contain a bounded Patch suffix.
pub const MAX_PHYSICAL_MODEL_NAME_CHARS: usize = 255;
pub const MAX_UPSTREAM_MODEL_NAME_CHARS: usize = 1024;
pub const MAX_CURRENT_PUBLIC_NAME_CHARS: usize =
    MAX_PHYSICAL_MODEL_NAME_CHARS + 1 + crate::request_patch::MAX_REQUEST_PATCH_SUFFIX_BYTES;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRoot {
    pub id: i64,
    pub provider_id: i64,
    pub current_version_id: i64,
    pub current_public_name: String,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
    pub current_rate_card_id: Option<i64>,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelVersion {
    pub id: i64,
    pub model_id: i64,
    pub provider_id: i64,
    pub version_no: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedModelAggregate {
    pub root: ModelRoot,
    pub current: ModelVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelExecutionDraft {
    pub public_name: String,
    pub upstream_model_name: String,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelExecutionMutationPlan {
    Noop,
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        version: ModelVersion,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelGovernanceMutationPlan {
    Noop,
    UpdateRoot {
        expected_revision: i64,
        new_revision: i64,
        billing_mode: BillingMode,
        current_rate_card_id: Option<i64>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum VersionedModelError {
    #[error("Model revision conflict")]
    RevisionConflict,
    #[error("Model Root/Version ownership is invalid")]
    InvalidOwnership,
    #[error("Model name is invalid")]
    InvalidName,
    #[error("Model version value is invalid")]
    InvalidValue,
    #[error("Model current dependency prevents deletion")]
    CurrentDependency,
    #[error("Model revision or version overflow")]
    Overflow,
}

impl VersionedModelAggregate {
    /// Revalidate a public mutation DTO against the owned current aggregate.
    /// Revision/version numbers and timestamps are derived, not caller authority.
    pub fn validate_execution_plan(
        &self,
        plan: &ModelExecutionMutationPlan,
        now: i64,
    ) -> Result<(), VersionedModelError> {
        let ModelExecutionMutationPlan::AppendVersion {
            expected_revision,
            version,
            ..
        } = plan
        else {
            return self.validate();
        };
        if version.model_id != self.root.id || version.provider_id != self.root.provider_id {
            return Err(VersionedModelError::InvalidOwnership);
        }
        if version.id == self.current.id {
            return Err(VersionedModelError::InvalidValue);
        }
        let expected = self.plan_execution_update(
            *expected_revision,
            version.id,
            now,
            ModelExecutionDraft {
                public_name: version.public_name.clone(),
                upstream_model_name: version.upstream_model_name.clone(),
                is_enabled: version.is_enabled,
                direct_access_enabled: version.direct_access_enabled,
            },
        )?;
        if &expected != plan {
            return Err(VersionedModelError::InvalidValue);
        }
        Ok(())
    }

    pub fn validate_governance_plan(
        &self,
        plan: &ModelGovernanceMutationPlan,
    ) -> Result<(), VersionedModelError> {
        self.validate()?;
        let ModelGovernanceMutationPlan::UpdateRoot {
            expected_revision,
            billing_mode,
            current_rate_card_id,
            ..
        } = plan
        else {
            return Ok(());
        };
        if current_rate_card_id.is_some_and(|id| id <= 0) {
            return Err(VersionedModelError::InvalidValue);
        }
        let expected = self.plan_governance_update(
            *expected_revision,
            billing_mode.clone(),
            *current_rate_card_id,
        )?;
        if &expected != plan {
            return Err(VersionedModelError::InvalidValue);
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), VersionedModelError> {
        if self.root.id <= 0
            || self.root.provider_id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.model_id != self.root.id
            || self.current.provider_id != self.root.provider_id
            || self.current.version_no <= 0
            || self.root.current_public_name != self.current.public_name
            || self.root.revision < 0
            || self.root.updated_at < self.root.created_at
        {
            return Err(VersionedModelError::InvalidOwnership);
        }
        validate_model_name(&self.current.public_name, MAX_PHYSICAL_MODEL_NAME_CHARS)?;
        validate_model_name(
            &self.current.upstream_model_name,
            MAX_UPSTREAM_MODEL_NAME_CHARS,
        )?;
        if self.current.id <= 0 || self.current.created_at < 0 {
            return Err(VersionedModelError::InvalidValue);
        }
        Ok(())
    }

    pub fn plan_execution_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ModelExecutionDraft,
    ) -> Result<ModelExecutionMutationPlan, VersionedModelError> {
        self.validate()?;
        if expected_revision != self.root.revision {
            return Err(VersionedModelError::RevisionConflict);
        }
        if new_version_id <= 0 || now < self.current.created_at {
            return Err(VersionedModelError::InvalidValue);
        }
        let normalized = normalize_execution_draft(draft)?;
        if normalized.public_name == self.current.public_name
            && normalized.upstream_model_name == self.current.upstream_model_name
            && normalized.is_enabled == self.current.is_enabled
            && normalized.direct_access_enabled == self.current.direct_access_enabled
        {
            return Ok(ModelExecutionMutationPlan::Noop);
        }
        let version_no = self
            .current
            .version_no
            .checked_add(1)
            .ok_or(VersionedModelError::Overflow)?;
        let new_revision = self
            .root
            .revision
            .checked_add(1)
            .ok_or(VersionedModelError::Overflow)?;
        let version = ModelVersion {
            id: new_version_id,
            model_id: self.root.id,
            provider_id: self.root.provider_id,
            version_no,
            public_name: normalized.public_name,
            upstream_model_name: normalized.upstream_model_name,
            is_enabled: normalized.is_enabled,
            direct_access_enabled: normalized.direct_access_enabled,
            created_at: now,
        };
        Ok(ModelExecutionMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            version,
        })
    }

    pub fn plan_governance_update(
        &self,
        expected_revision: i64,
        billing_mode: BillingMode,
        current_rate_card_id: Option<i64>,
    ) -> Result<ModelGovernanceMutationPlan, VersionedModelError> {
        if expected_revision != self.root.revision {
            return Err(VersionedModelError::RevisionConflict);
        }
        if billing_mode == self.root.billing_mode
            && current_rate_card_id == self.root.current_rate_card_id
        {
            return Ok(ModelGovernanceMutationPlan::Noop);
        }
        Ok(ModelGovernanceMutationPlan::UpdateRoot {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(VersionedModelError::Overflow)?,
            billing_mode,
            current_rate_card_id,
        })
    }
}

pub fn normalize_initial_upstream_name(
    public_name: &str,
    upstream_name: Option<&str>,
) -> Result<String, VersionedModelError> {
    // A valid explicit upstream name must not hide an invalid public name in
    // management updates, which do not build a complete aggregate first.
    validate_model_name(public_name, MAX_PHYSICAL_MODEL_NAME_CHARS)?;
    let candidate = upstream_name.unwrap_or(public_name).trim().to_string();
    validate_model_name(&candidate, MAX_UPSTREAM_MODEL_NAME_CHARS)?;
    Ok(candidate)
}

fn normalize_execution_draft(
    mut draft: ModelExecutionDraft,
) -> Result<ModelExecutionDraft, VersionedModelError> {
    draft.public_name = draft.public_name.trim().to_string();
    draft.upstream_model_name = draft.upstream_model_name.trim().to_string();
    validate_model_name(&draft.public_name, MAX_PHYSICAL_MODEL_NAME_CHARS)?;
    validate_model_name(&draft.upstream_model_name, MAX_UPSTREAM_MODEL_NAME_CHARS)?;
    Ok(draft)
}

fn validate_model_name(value: &str, max_chars: usize) -> Result<(), VersionedModelError> {
    if value.is_empty()
        || value.trim() != value
        || value.chars().count() > max_chars
        || value.chars().any(char::is_control)
    {
        Err(VersionedModelError::InvalidName)
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CurrentModelDependencies {
    pub logical_model_ids: BTreeSet<i64>,
    pub patch_variant_ids: BTreeSet<i64>,
    pub api_key_version_ids: BTreeSet<i64>,
}

impl CurrentModelDependencies {
    pub fn validate_delete(&self) -> Result<(), VersionedModelError> {
        if self.logical_model_ids.is_empty()
            && self.patch_variant_ids.is_empty()
            && self.api_key_version_ids.is_empty()
        {
            Ok(())
        } else {
            Err(VersionedModelError::CurrentDependency)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CurrentPublicNameOwnerKind {
    LogicalModel,
    PatchVariant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentPublicNameClaim {
    pub public_name: String,
    pub owner_kind: CurrentPublicNameOwnerKind,
    pub owner_id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("current public name {public_name:?} is claimed by multiple live resources")]
pub struct CurrentPublicNameConflict {
    pub public_name: String,
    pub owners: Vec<(CurrentPublicNameOwnerKind, i64)>,
}

pub fn build_current_public_name_directory(
    claims: impl IntoIterator<Item = CurrentPublicNameClaim>,
) -> Result<BTreeMap<String, CurrentPublicNameClaim>, CurrentPublicNameConflict> {
    let mut directory = BTreeMap::<String, CurrentPublicNameClaim>::new();
    for claim in claims {
        validate_model_name(&claim.public_name, MAX_CURRENT_PUBLIC_NAME_CHARS).map_err(|_| {
            CurrentPublicNameConflict {
                public_name: claim.public_name.clone(),
                owners: vec![(claim.owner_kind, claim.owner_id)],
            }
        })?;
        if let Some(existing) = directory.get(&claim.public_name) {
            return Err(CurrentPublicNameConflict {
                public_name: claim.public_name,
                owners: vec![
                    (existing.owner_kind, existing.owner_id),
                    (claim.owner_kind, claim.owner_id),
                ],
            });
        }
        directory.insert(claim.public_name.clone(), claim);
    }
    Ok(directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aggregate() -> VersionedModelAggregate {
        VersionedModelAggregate {
            root: ModelRoot {
                id: 2,
                provider_id: 1,
                current_version_id: 20,
                current_public_name: "public-model".into(),
                model_kind: ModelKind::Chat,
                billing_mode: BillingMode::Metered,
                current_rate_card_id: Some(30),
                revision: 3,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: ModelVersion {
                id: 20,
                model_id: 2,
                provider_id: 1,
                version_no: 1,
                public_name: "public-model".into(),
                upstream_model_name: "upstream-model".into(),
                is_enabled: true,
                direct_access_enabled: true,
                created_at: 1,
            },
        }
    }

    #[test]
    fn execution_change_appends_complete_version_and_noop_does_not() {
        let model = aggregate();
        let draft = ModelExecutionDraft {
            public_name: "public-model".into(),
            upstream_model_name: "upstream-model".into(),
            is_enabled: true,
            direct_access_enabled: true,
        };
        assert_eq!(
            model
                .plan_execution_update(3, 21, 2, draft.clone())
                .unwrap(),
            ModelExecutionMutationPlan::Noop
        );
        let mut changed = draft;
        changed.upstream_model_name = " upstream-v2 ".into();
        assert!(matches!(
            model.plan_execution_update(3, 21, 2, changed).unwrap(),
            ModelExecutionMutationPlan::AppendVersion {
                new_revision: 4,
                version: ModelVersion { version_no: 2, .. },
                ..
            }
        ));
    }

    #[test]
    fn governance_change_only_advances_root_revision() {
        let model = aggregate();
        assert_eq!(
            model
                .plan_governance_update(3, BillingMode::Metered, Some(30))
                .unwrap(),
            ModelGovernanceMutationPlan::Noop
        );
        assert!(matches!(
            model
                .plan_governance_update(3, BillingMode::Free, None)
                .unwrap(),
            ModelGovernanceMutationPlan::UpdateRoot {
                new_revision: 4,
                ..
            }
        ));
    }

    #[test]
    fn generated_execution_plan_is_valid_but_derived_field_and_ownership_forgery_is_not() {
        let model = aggregate();
        let valid = model
            .plan_execution_update(
                3,
                21,
                2,
                ModelExecutionDraft {
                    public_name: "after".into(),
                    upstream_model_name: "remote-after".into(),
                    is_enabled: true,
                    direct_access_enabled: true,
                },
            )
            .unwrap();
        model.validate_execution_plan(&valid, 2).unwrap();
        for mutation in 0..11 {
            let mut forged = valid.clone();
            let ModelExecutionMutationPlan::AppendVersion {
                expected_revision,
                new_revision,
                version,
            } = &mut forged
            else {
                panic!("fixture must append");
            };
            match mutation {
                0 => *expected_revision = 2,
                1 => *new_revision = 3,
                2 => *new_revision = 5,
                3 => version.version_no = 1,
                4 => version.version_no = 3,
                5 => version.model_id = 9,
                6 => version.provider_id = 9,
                7 => version.created_at = 1,
                8 => version.id = model.current.id,
                9 => version.public_name = " padded ".into(),
                10 => version.upstream_model_name = "control\nname".into(),
                _ => unreachable!(),
            }
            assert!(
                model.validate_execution_plan(&forged, 2).is_err(),
                "mutation {mutation}"
            );
        }
        assert!(model.validate_execution_plan(&valid, 3).is_err());
    }

    #[test]
    fn governance_plan_rejects_revision_jumps_fake_changes_and_invalid_rate_card_identity() {
        let model = aggregate();
        let valid = model
            .plan_governance_update(3, BillingMode::Free, None)
            .unwrap();
        model.validate_governance_plan(&valid).unwrap();
        for (expected_revision, new_revision, billing_mode, current_rate_card_id) in [
            (2, 4, BillingMode::Free, None),
            (3, 3, BillingMode::Free, None),
            (3, 5, BillingMode::Free, None),
            (3, 4, BillingMode::Metered, Some(30)), // actual Noop, not UpdateRoot
            (3, 4, BillingMode::Free, Some(0)),
        ] {
            assert!(
                model
                    .validate_governance_plan(&ModelGovernanceMutationPlan::UpdateRoot {
                        expected_revision,
                        new_revision,
                        billing_mode,
                        current_rate_card_id,
                    })
                    .is_err()
            );
        }
    }

    #[test]
    fn initial_upstream_name_copies_normalized_public_name() {
        assert_eq!(
            normalize_initial_upstream_name("model-a", None).unwrap(),
            "model-a"
        );
        assert_eq!(
            normalize_initial_upstream_name("model-a", Some(" upstream/a ")).unwrap(),
            "upstream/a"
        );
    }

    #[test]
    fn physical_public_and_upstream_names_match_distinct_database_character_limits() {
        let public = "界".repeat(MAX_PHYSICAL_MODEL_NAME_CHARS);
        let upstream = "界".repeat(MAX_UPSTREAM_MODEL_NAME_CHARS);
        assert_eq!(
            normalize_initial_upstream_name(&public, Some(&upstream)).unwrap(),
            upstream
        );
        assert!(normalize_initial_upstream_name(&(public.clone() + "界"), Some("valid")).is_err());
        assert!(
            normalize_initial_upstream_name("valid", Some(&(upstream.clone() + "界"))).is_err()
        );
        let mut model = aggregate();
        model.root.current_public_name = public.clone();
        model.current.public_name = public;
        model.current.upstream_model_name = upstream;
        model.validate().unwrap();
        model
            .plan_execution_update(
                3,
                21,
                2,
                ModelExecutionDraft {
                    public_name: "next".into(),
                    upstream_model_name: "x".repeat(MAX_UPSTREAM_MODEL_NAME_CHARS),
                    is_enabled: true,
                    direct_access_enabled: true,
                },
            )
            .unwrap();
    }

    #[test]
    fn maximum_physical_name_plus_patch_suffix_fits_derived_directory_but_not_physical_root() {
        let base = "x".repeat(MAX_PHYSICAL_MODEL_NAME_CHARS);
        let name = format!(
            "{base}-{}",
            "s".repeat(crate::request_patch::MAX_REQUEST_PATCH_SUFFIX_BYTES)
        );
        assert_eq!(name.chars().count(), MAX_CURRENT_PUBLIC_NAME_CHARS);
        build_current_public_name_directory([CurrentPublicNameClaim {
            public_name: name.clone(),
            owner_kind: CurrentPublicNameOwnerKind::PatchVariant,
            owner_id: 1,
        }])
        .unwrap();
        assert!(normalize_initial_upstream_name(&name, None).is_err());
    }

    #[test]
    fn explicit_valid_upstream_does_not_bypass_public_name_validation() {
        for public_name in ["", " padded ", "line\nbreak", "nul\0name"] {
            assert_eq!(
                normalize_initial_upstream_name(public_name, Some("valid-upstream")),
                Err(VersionedModelError::InvalidName)
            );
        }
        assert_eq!(
            normalize_initial_upstream_name(
                &"x".repeat(MAX_PHYSICAL_MODEL_NAME_CHARS + 1),
                Some("valid-upstream")
            ),
            Err(VersionedModelError::InvalidName)
        );
    }

    #[test]
    fn current_logical_name_directory_rejects_patch_collision() {
        let error = build_current_public_name_directory([
            CurrentPublicNameClaim {
                public_name: "shared".into(),
                owner_kind: CurrentPublicNameOwnerKind::LogicalModel,
                owner_id: 1,
            },
            CurrentPublicNameClaim {
                public_name: "shared".into(),
                owner_kind: CurrentPublicNameOwnerKind::PatchVariant,
                owner_id: 2,
            },
        ])
        .unwrap_err();
        assert_eq!(error.public_name, "shared");
    }

    #[test]
    fn current_dependencies_block_delete_even_when_consumer_is_disabled() {
        let dependencies = CurrentModelDependencies {
            logical_model_ids: BTreeSet::from([7]),
            ..CurrentModelDependencies::default()
        };
        assert_eq!(
            dependencies.validate_delete(),
            Err(VersionedModelError::CurrentDependency)
        );
    }

    #[test]
    fn current_model_has_no_source_selection_or_binding_configuration() {
        let model = aggregate();
        model.validate().unwrap();
        let json = serde_json::to_value(&model.current).unwrap();
        assert!(json.get("source_selection_mode").is_none());
        assert!(json.get("bindings").is_none());
        let mut cross_owner = model.clone();
        cross_owner.current.provider_id = 99;
        assert_eq!(
            cross_owner.validate(),
            Err(VersionedModelError::InvalidOwnership)
        );
    }

    #[test]
    fn billing_mode_and_nullable_rate_card_binding_are_orthogonal() {
        let aggregate = aggregate();
        assert!(matches!(
            aggregate.plan_governance_update(3, BillingMode::Free, Some(31)),
            Ok(ModelGovernanceMutationPlan::UpdateRoot {
                billing_mode: BillingMode::Free,
                current_rate_card_id: Some(31),
                ..
            })
        ));
        assert!(matches!(
            aggregate.plan_governance_update(3, BillingMode::Metered, None),
            Ok(ModelGovernanceMutationPlan::UpdateRoot {
                billing_mode: BillingMode::Metered,
                current_rate_card_id: None,
                ..
            })
        ));
    }
}
