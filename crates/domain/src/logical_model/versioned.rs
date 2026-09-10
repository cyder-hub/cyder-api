use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::enums::ModelKind;
use crate::model::VersionedModelAggregate;

use super::{normalize_logical_model_description, normalize_logical_model_name};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalModelRoot {
    pub id: i64,
    pub current_version_id: i64,
    pub current_public_name: String,
    pub model_kind: ModelKind,
    pub description: Option<String>,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalModelVersion {
    pub id: i64,
    pub logical_model_id: i64,
    pub version_no: i64,
    pub public_name: String,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionedLogicalModelAggregate {
    pub root: LogicalModelRoot,
    pub current: LogicalModelVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalModelDraft {
    pub public_name: String,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogicalModelMutationPlan {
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
        version: LogicalModelVersion,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum VersionedLogicalModelError {
    #[error("Logical Model revision conflict")]
    RevisionConflict,
    #[error("Logical Model Root/Version ownership is invalid")]
    InvalidOwnership,
    #[error("Logical Model target is missing, deleted, or has a different kind")]
    InvalidTarget,
    #[error("Logical Model value is invalid")]
    InvalidValue,
    #[error("Logical Model revision or version overflow")]
    Overflow,
}

impl VersionedLogicalModelAggregate {
    pub fn validate(
        &self,
        target: &VersionedModelAggregate,
    ) -> Result<(), VersionedLogicalModelError> {
        if self.root.id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.logical_model_id != self.root.id
            || self.current.version_no <= 0
            || self.root.current_public_name != self.current.public_name
            || self.root.revision < 0
            || self.root.updated_at < self.root.created_at
        {
            return Err(VersionedLogicalModelError::InvalidOwnership);
        }
        normalize_logical_model_name(self.current.public_name.clone())
            .map_err(|_| VersionedLogicalModelError::InvalidValue)?;
        normalize_logical_model_description(self.root.description.clone())
            .map_err(|_| VersionedLogicalModelError::InvalidValue)?;
        validate_target(self.root.model_kind, self.current.target_model_id, target)
    }

    pub fn plan_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: LogicalModelDraft,
        target: &VersionedModelAggregate,
    ) -> Result<LogicalModelMutationPlan, VersionedLogicalModelError> {
        self.validate(target)?;
        if expected_revision != self.root.revision {
            return Err(VersionedLogicalModelError::RevisionConflict);
        }
        let public_name = normalize_logical_model_name(draft.public_name)
            .map_err(|_| VersionedLogicalModelError::InvalidValue)?;
        let description = normalize_logical_model_description(draft.description)
            .map_err(|_| VersionedLogicalModelError::InvalidValue)?;
        validate_target(self.root.model_kind, draft.target_model_id, target)?;
        let version_changed = public_name != self.current.public_name
            || draft.target_model_id != self.current.target_model_id
            || draft.is_enabled != self.current.is_enabled;
        let note_changed = description != self.root.description;
        if !version_changed && !note_changed {
            return Ok(LogicalModelMutationPlan::Noop);
        }
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(VersionedLogicalModelError::Overflow)?;
        if !version_changed {
            return Ok(LogicalModelMutationPlan::UpdateRootNote {
                expected_revision,
                new_revision,
                description,
            });
        }
        Ok(LogicalModelMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            description,
            version: LogicalModelVersion {
                id: new_version_id,
                logical_model_id: self.root.id,
                version_no: self
                    .current
                    .version_no
                    .checked_add(1)
                    .ok_or(VersionedLogicalModelError::Overflow)?,
                public_name,
                target_model_id: draft.target_model_id,
                is_enabled: draft.is_enabled,
                created_at: now,
            },
        })
    }
}

fn validate_target(
    kind: ModelKind,
    target_model_id: i64,
    target: &VersionedModelAggregate,
) -> Result<(), VersionedLogicalModelError> {
    if target_model_id <= 0
        || target.root.id != target_model_id
        || target.root.deleted_at.is_some()
        || target.root.model_kind != kind
    {
        Err(VersionedLogicalModelError::InvalidTarget)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::BillingMode;
    use crate::model::{ModelRoot, ModelVersion};

    fn target(enabled: bool) -> VersionedModelAggregate {
        VersionedModelAggregate {
            root: ModelRoot {
                id: 8,
                provider_id: 1,
                current_version_id: 80,
                current_public_name: "physical".into(),
                model_kind: ModelKind::Chat,
                billing_mode: BillingMode::Free,
                current_rate_card_id: None,
                revision: 0,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: ModelVersion {
                id: 80,
                model_id: 8,
                provider_id: 1,
                version_no: 1,
                public_name: "physical".into(),
                upstream_model_name: "upstream".into(),
                source_selection_mode: "INHERIT_ALL".into(),
                is_enabled: enabled,
                direct_access_enabled: true,
                created_at: 1,
            },
            bindings: vec![],
        }
    }

    fn logical() -> VersionedLogicalModelAggregate {
        VersionedLogicalModelAggregate {
            root: LogicalModelRoot {
                id: 9,
                current_version_id: 90,
                current_public_name: "logical".into(),
                model_kind: ModelKind::Chat,
                description: Some("note".into()),
                revision: 2,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: LogicalModelVersion {
                id: 90,
                logical_model_id: 9,
                version_no: 1,
                public_name: "logical".into(),
                target_model_id: 8,
                is_enabled: true,
                created_at: 1,
            },
        }
    }

    #[test]
    fn target_or_public_execution_change_appends_version() {
        let plan = logical()
            .plan_update(
                2,
                91,
                2,
                LogicalModelDraft {
                    public_name: "renamed".into(),
                    target_model_id: 8,
                    is_enabled: false,
                    description: Some("note".into()),
                },
                &target(false),
            )
            .unwrap();
        assert!(matches!(
            plan,
            LogicalModelMutationPlan::AppendVersion {
                new_revision: 3,
                version: LogicalModelVersion { version_no: 2, .. },
                ..
            }
        ));
    }

    #[test]
    fn disabled_target_remains_a_valid_current_dependency() {
        assert!(logical().validate(&target(false)).is_ok());
    }

    #[test]
    fn description_only_change_does_not_append_version() {
        let plan = logical()
            .plan_update(
                2,
                91,
                2,
                LogicalModelDraft {
                    public_name: "logical".into(),
                    target_model_id: 8,
                    is_enabled: true,
                    description: Some("new note".into()),
                },
                &target(true),
            )
            .unwrap();
        assert!(matches!(
            plan,
            LogicalModelMutationPlan::UpdateRootNote {
                new_revision: 3,
                ..
            }
        ));
    }
}
