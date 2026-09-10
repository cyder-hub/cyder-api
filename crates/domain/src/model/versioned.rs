use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::enums::{BillingMode, ModelKind};

use super::{
    ModelSourceBindingInput, ModelSourceConfig, SourceBindingCandidate, validate_binding_sources,
    validate_source_config,
};

#[cfg(test)]
use super::{EXPLICIT_MODE, INHERIT_ALL_MODE};

pub const MAX_PHYSICAL_MODEL_NAME_CHARS: usize = 512;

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
    pub source_selection_mode: String,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelVersionSourceBinding {
    pub model_version_id: i64,
    pub provider_id: i64,
    pub source_id: i64,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedModelAggregate {
    pub root: ModelRoot,
    pub current: ModelVersion,
    pub bindings: Vec<ModelVersionSourceBinding>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelExecutionDraft {
    pub public_name: String,
    pub upstream_model_name: String,
    pub source_config: ModelSourceConfig,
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
        bindings: Vec<ModelVersionSourceBinding>,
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
    #[error("Model Source configuration is invalid")]
    InvalidSourceConfig,
    #[error("Model current dependency prevents deletion")]
    CurrentDependency,
    #[error("Model revision or version overflow")]
    Overflow,
}

impl VersionedModelAggregate {
    pub fn validate(&self, sources: &[SourceBindingCandidate]) -> Result<(), VersionedModelError> {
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
        validate_model_name(&self.current.public_name)?;
        validate_model_name(&self.current.upstream_model_name)?;
        let config = self.source_config();
        validate_source_config(&config).map_err(|_| VersionedModelError::InvalidSourceConfig)?;
        validate_binding_sources(self.root.provider_id, &config, sources)
            .map_err(|_| VersionedModelError::InvalidSourceConfig)?;
        if self.bindings.iter().any(|binding| {
            binding.model_version_id != self.current.id
                || binding.provider_id != self.root.provider_id
        }) {
            return Err(VersionedModelError::InvalidOwnership);
        }
        Ok(())
    }

    pub fn source_config(&self) -> ModelSourceConfig {
        ModelSourceConfig {
            source_selection_mode: self.current.source_selection_mode.clone(),
            bindings: self
                .bindings
                .iter()
                .map(|binding| ModelSourceBindingInput {
                    source_id: binding.source_id,
                    is_default: binding.is_default,
                })
                .collect(),
        }
    }

    pub fn plan_execution_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ModelExecutionDraft,
        sources: &[SourceBindingCandidate],
    ) -> Result<ModelExecutionMutationPlan, VersionedModelError> {
        self.validate(sources)?;
        if expected_revision != self.root.revision {
            return Err(VersionedModelError::RevisionConflict);
        }
        let normalized = normalize_execution_draft(draft)?;
        validate_binding_sources(self.root.provider_id, &normalized.source_config, sources)
            .map_err(|_| VersionedModelError::InvalidSourceConfig)?;
        if normalized.public_name == self.current.public_name
            && normalized.upstream_model_name == self.current.upstream_model_name
            && normalized.source_config == self.source_config()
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
            source_selection_mode: normalized.source_config.source_selection_mode,
            is_enabled: normalized.is_enabled,
            direct_access_enabled: normalized.direct_access_enabled,
            created_at: now,
        };
        let bindings = normalized
            .source_config
            .bindings
            .into_iter()
            .map(|binding| ModelVersionSourceBinding {
                model_version_id: new_version_id,
                provider_id: self.root.provider_id,
                source_id: binding.source_id,
                is_default: binding.is_default,
            })
            .collect();
        Ok(ModelExecutionMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            version,
            bindings,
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
    let candidate = upstream_name.unwrap_or(public_name).trim().to_string();
    validate_model_name(&candidate)?;
    Ok(candidate)
}

fn normalize_execution_draft(
    mut draft: ModelExecutionDraft,
) -> Result<ModelExecutionDraft, VersionedModelError> {
    draft.public_name = draft.public_name.trim().to_string();
    draft.upstream_model_name = draft.upstream_model_name.trim().to_string();
    validate_model_name(&draft.public_name)?;
    validate_model_name(&draft.upstream_model_name)?;
    draft.source_config = draft
        .source_config
        .normalized()
        .map_err(|_| VersionedModelError::InvalidSourceConfig)?;
    Ok(draft)
}

fn validate_model_name(value: &str) -> Result<(), VersionedModelError> {
    if value.is_empty()
        || value.trim() != value
        || value.chars().count() > MAX_PHYSICAL_MODEL_NAME_CHARS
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
        validate_model_name(&claim.public_name).map_err(|_| CurrentPublicNameConflict {
            public_name: claim.public_name.clone(),
            owners: vec![(claim.owner_kind, claim.owner_id)],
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

    fn sources() -> Vec<SourceBindingCandidate> {
        vec![SourceBindingCandidate {
            source_id: 10,
            provider_id: 1,
            deleted: false,
        }]
    }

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
                source_selection_mode: EXPLICIT_MODE.into(),
                is_enabled: true,
                direct_access_enabled: true,
                created_at: 1,
            },
            bindings: vec![ModelVersionSourceBinding {
                model_version_id: 20,
                provider_id: 1,
                source_id: 10,
                is_default: true,
            }],
        }
    }

    #[test]
    fn execution_change_appends_complete_version_and_noop_does_not() {
        let model = aggregate();
        let draft = ModelExecutionDraft {
            public_name: "public-model".into(),
            upstream_model_name: "upstream-model".into(),
            source_config: model.source_config(),
            is_enabled: true,
            direct_access_enabled: true,
        };
        assert_eq!(
            model
                .plan_execution_update(3, 21, 2, draft.clone(), &sources())
                .unwrap(),
            ModelExecutionMutationPlan::Noop
        );
        let mut changed = draft;
        changed.upstream_model_name = " upstream-v2 ".into();
        assert!(matches!(
            model
                .plan_execution_update(3, 21, 2, changed, &sources())
                .unwrap(),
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
    fn selection_modes_remain_closed() {
        assert_eq!(INHERIT_ALL_MODE, "INHERIT_ALL");
        assert_eq!(EXPLICIT_MODE, "EXPLICIT");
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
