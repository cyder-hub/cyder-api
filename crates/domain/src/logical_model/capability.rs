use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::{
    LogicalCapabilityEvaluation, LogicalCapabilityPolicy, VersionedCapabilityModel,
    evaluate_logical_capabilities,
};

use super::{normalize_logical_model_description, normalize_logical_model_name};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityLogicalModelRoot {
    pub id: i64,
    pub current_version_id: i64,
    pub current_public_name: String,
    pub description: Option<String>,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityLogicalModelVersion {
    pub id: i64,
    pub logical_model_id: i64,
    pub public_name: String,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub capability_policy: LogicalCapabilityPolicy,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedCapabilityLogicalModel {
    pub root: CapabilityLogicalModelRoot,
    pub current: CapabilityLogicalModelVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityLogicalModelDraft {
    pub public_name: String,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub capability_policy: LogicalCapabilityPolicy,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapabilityLogicalModelMutationPlan {
    Noop,
    UpdateRootNote {
        expected_revision: i64,
        new_revision: i64,
        description: Option<String>,
    },
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        description: Option<String>,
        version: CapabilityLogicalModelVersion,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CapabilityLogicalModelError {
    #[error("Logical Model revision conflict")]
    RevisionConflict,
    #[error("Logical Model Root/Version ownership is invalid")]
    InvalidOwnership,
    #[error("Logical Model target is missing or deleted")]
    InvalidTarget,
    #[error("Logical Model value is invalid")]
    InvalidValue,
    #[error("Logical Model revision overflow")]
    Overflow,
}

impl CapabilityLogicalModelVersion {
    pub fn validate_content(&self) -> Result<(), CapabilityLogicalModelError> {
        if self.id <= 0
            || self.logical_model_id <= 0
            || self.target_model_id <= 0
            || self.created_at < 0
        {
            return Err(CapabilityLogicalModelError::InvalidValue);
        }
        normalize_logical_model_name(self.public_name.clone())
            .map_err(|_| CapabilityLogicalModelError::InvalidValue)?;
        Ok(())
    }
}

impl VersionedCapabilityLogicalModel {
    pub fn validate(
        &self,
        target: &VersionedCapabilityModel,
    ) -> Result<(), CapabilityLogicalModelError> {
        if self.root.id <= 0
            || self.current.id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.logical_model_id != self.root.id
            || self.root.current_public_name != self.current.public_name
            || self.root.revision < 0
            || self.root.created_at < 0
            || self.root.updated_at < self.root.created_at
            || self.current.created_at < self.root.created_at
        {
            return Err(CapabilityLogicalModelError::InvalidOwnership);
        }
        self.current.validate_content()?;
        normalize_logical_model_description(self.root.description.clone())
            .map_err(|_| CapabilityLogicalModelError::InvalidValue)?;
        validate_target(self.current.target_model_id, target)
    }

    pub fn evaluate_capabilities(
        &self,
        target: &VersionedCapabilityModel,
    ) -> Result<LogicalCapabilityEvaluation, CapabilityLogicalModelError> {
        self.validate(target)?;
        Ok(evaluate_logical_capabilities(
            &target.current.capabilities,
            &self.current.capability_policy,
        ))
    }

    pub fn plan_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        mut draft: CapabilityLogicalModelDraft,
        current_target: &VersionedCapabilityModel,
        target: &VersionedCapabilityModel,
    ) -> Result<CapabilityLogicalModelMutationPlan, CapabilityLogicalModelError> {
        self.validate(current_target)?;
        if expected_revision != self.root.revision {
            return Err(CapabilityLogicalModelError::RevisionConflict);
        }
        if new_version_id <= 0 || now < self.current.created_at {
            return Err(CapabilityLogicalModelError::InvalidValue);
        }
        draft.public_name = normalize_logical_model_name(draft.public_name)
            .map_err(|_| CapabilityLogicalModelError::InvalidValue)?;
        draft.description = normalize_logical_model_description(draft.description)
            .map_err(|_| CapabilityLogicalModelError::InvalidValue)?;
        validate_target(draft.target_model_id, target)?;
        let version_changed = draft.public_name != self.current.public_name
            || draft.target_model_id != self.current.target_model_id
            || draft.is_enabled != self.current.is_enabled
            || draft.capability_policy != self.current.capability_policy;
        let note_changed = draft.description != self.root.description;
        if !version_changed && !note_changed {
            return Ok(CapabilityLogicalModelMutationPlan::Noop);
        }
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(CapabilityLogicalModelError::Overflow)?;
        if !version_changed {
            return Ok(CapabilityLogicalModelMutationPlan::UpdateRootNote {
                expected_revision,
                new_revision,
                description: draft.description,
            });
        }
        Ok(CapabilityLogicalModelMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            description: draft.description,
            version: CapabilityLogicalModelVersion {
                id: new_version_id,
                logical_model_id: self.root.id,
                public_name: draft.public_name,
                target_model_id: draft.target_model_id,
                is_enabled: draft.is_enabled,
                capability_policy: draft.capability_policy,
                created_at: now,
            },
        })
    }

    pub fn validate_plan(
        &self,
        plan: &CapabilityLogicalModelMutationPlan,
        now: i64,
        current_target: &VersionedCapabilityModel,
        target: &VersionedCapabilityModel,
    ) -> Result<(), CapabilityLogicalModelError> {
        let CapabilityLogicalModelMutationPlan::AppendVersion {
            expected_revision,
            description,
            version,
            ..
        } = plan
        else {
            return self.validate(current_target);
        };
        if version.logical_model_id != self.root.id || version.id == self.current.id {
            return Err(CapabilityLogicalModelError::InvalidOwnership);
        }
        let expected = self.plan_update(
            *expected_revision,
            version.id,
            now,
            CapabilityLogicalModelDraft {
                public_name: version.public_name.clone(),
                target_model_id: version.target_model_id,
                is_enabled: version.is_enabled,
                capability_policy: version.capability_policy.clone(),
                description: description.clone(),
            },
            current_target,
            target,
        )?;
        if &expected == plan {
            Ok(())
        } else {
            Err(CapabilityLogicalModelError::InvalidValue)
        }
    }
}

fn validate_target(
    target_model_id: i64,
    target: &VersionedCapabilityModel,
) -> Result<(), CapabilityLogicalModelError> {
    if target_model_id <= 0 || target.root.id != target_model_id || target.root.deleted_at.is_some()
    {
        Err(CapabilityLogicalModelError::InvalidTarget)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        enums::RequestOperation,
        model::{CapabilityModelRoot, CapabilityModelVersion, ModelCapability, ModelCapabilitySet},
    };

    fn target(id: i64, capabilities: &[ModelCapability]) -> VersionedCapabilityModel {
        VersionedCapabilityModel {
            root: CapabilityModelRoot {
                id,
                provider_id: 1,
                current_version_id: id + 100,
                current_public_name: format!("target-{id}"),
                revision: 0,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: CapabilityModelVersion {
                id: id + 100,
                model_id: id,
                provider_id: 1,
                public_name: format!("target-{id}"),
                upstream_model_name: format!("upstream-{id}"),
                is_enabled: true,
                direct_access_enabled: true,
                capabilities: ModelCapabilitySet::try_from_vec(capabilities.to_vec()).unwrap(),
                default_image_tool_model_id: None,
                created_at: 1,
            },
        }
    }

    fn logical(policy: LogicalCapabilityPolicy) -> VersionedCapabilityLogicalModel {
        VersionedCapabilityLogicalModel {
            root: CapabilityLogicalModelRoot {
                id: 9,
                current_version_id: 90,
                current_public_name: "logical".into(),
                description: None,
                revision: 2,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: CapabilityLogicalModelVersion {
                id: 90,
                logical_model_id: 9,
                public_name: "logical".into(),
                target_model_id: 8,
                is_enabled: true,
                capability_policy: policy,
                created_at: 1,
            },
        }
    }

    #[test]
    fn target_switch_preserves_non_subset_allow_only_declaration() {
        let declared = ModelCapabilitySet::try_from_vec(vec![
            ModelCapability::ImageEdit,
            ModelCapability::Embedding,
        ])
        .unwrap();
        let current_target = target(8, &[ModelCapability::Conversation]);
        let logical = logical(LogicalCapabilityPolicy::AllowOnly(declared.clone()));
        assert!(
            logical
                .evaluate_capabilities(&current_target)
                .unwrap()
                .effective_capabilities
                .is_empty()
        );

        let next_target = target(10, &[ModelCapability::ImageEdit]);
        let plan = logical
            .plan_update(
                2,
                91,
                2,
                CapabilityLogicalModelDraft {
                    public_name: "logical".into(),
                    target_model_id: 10,
                    is_enabled: true,
                    capability_policy: LogicalCapabilityPolicy::AllowOnly(declared.clone()),
                    description: None,
                },
                &current_target,
                &next_target,
            )
            .unwrap();
        let CapabilityLogicalModelMutationPlan::AppendVersion { version, .. } = &plan else {
            panic!("target switch must append a version")
        };
        assert_eq!(
            version.capability_policy,
            LogicalCapabilityPolicy::AllowOnly(declared)
        );
        assert!(
            logical
                .validate_plan(&plan, 2, &current_target, &next_target)
                .is_ok()
        );
        let mut forged = plan;
        let CapabilityLogicalModelMutationPlan::AppendVersion { version, .. } = &mut forged else {
            unreachable!()
        };
        version.logical_model_id = 999;
        assert_eq!(
            logical.validate_plan(&forged, 2, &current_target, &next_target),
            Err(CapabilityLogicalModelError::InvalidOwnership)
        );
    }

    #[test]
    fn follow_target_recomputes_after_physical_capability_shrink() {
        let logical = logical(LogicalCapabilityPolicy::FollowTarget);
        let rich = target(
            8,
            &[ModelCapability::Conversation, ModelCapability::ImageEdit],
        );
        assert!(
            logical
                .evaluate_capabilities(&rich)
                .unwrap()
                .supports_operation(RequestOperation::ImageEdit)
        );
        let shrunk = target(8, &[ModelCapability::Conversation]);
        assert!(
            !logical
                .evaluate_capabilities(&shrunk)
                .unwrap()
                .supports_operation(RequestOperation::ImageEdit)
        );
    }
    #[test]
    fn phase1_model_versions_logical_content_requires_positive_real_identity() {
        let mut value = CapabilityLogicalModelVersion {
            id: 90,
            logical_model_id: 9,
            public_name: "logical".into(),
            target_model_id: 8,
            is_enabled: true,
            capability_policy: LogicalCapabilityPolicy::FollowTarget,
            created_at: 1,
        };
        value.validate_content().unwrap();
        assert!(
            serde_json::to_value(&value)
                .unwrap()
                .get("version_no")
                .is_none()
        );
        value.id = 0;
        assert_eq!(
            value.validate_content(),
            Err(CapabilityLogicalModelError::InvalidValue)
        );
    }
}
