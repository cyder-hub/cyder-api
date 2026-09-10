use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{enums::ModelKind, model::Model};

pub mod availability;
pub mod lifecycle;
pub mod public_name;
pub mod requested_identity;
pub mod versioned;

pub use availability::*;
pub use public_name::*;
pub use requested_identity::*;
pub use versioned::*;

pub const MAX_LOGICAL_MODEL_NAME_BYTES: usize = 128;
pub const MAX_LOGICAL_MODEL_DESCRIPTION_CHARS: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalModel {
    pub id: i64,
    #[serde(rename = "public_name")]
    pub name: String,
    pub description: Option<String>,
    pub model_kind: ModelKind,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateLogicalModelInput {
    #[serde(rename = "public_name")]
    pub name: String,
    pub description: Option<String>,
    pub target_model_id: i64,
    pub is_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateLogicalModelInput {
    pub description: Option<String>,
    pub is_enabled: bool,
    pub expected_revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenameLogicalModelInput {
    #[serde(rename = "public_name")]
    pub name: String,
    pub expected_revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogicalModelUpdatePlan {
    Unchanged,
    Changed {
        description: Option<String>,
        is_enabled: bool,
        next_revision: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogicalModelRenamePlan {
    Unchanged,
    Changed { name: String, next_revision: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogicalModelTargetSwitchPlan {
    Unchanged,
    Changed {
        target_model_id: i64,
        next_revision: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LogicalModelValidationError {
    #[error("logical model name must not be empty")]
    EmptyName,
    #[error("logical model name must contain at most 128 ASCII characters")]
    NameTooLong,
    #[error("logical model name must contain only ASCII characters")]
    NonAsciiName,
    #[error("logical model name must start and end with an ASCII letter or digit")]
    InvalidNameBoundary,
    #[error("logical model name may contain only ASCII letters, digits, '.', '_' and '-'")]
    InvalidNameCharacter,
    #[error("logical model description must contain at most 500 Unicode characters")]
    DescriptionTooLong,
    #[error("logical model description must not contain control characters")]
    DescriptionControlCharacter,
    #[error("logical model target_model_id does not match the supplied physical model")]
    TargetModelMismatch,
    #[error("logical model target must not be deleted")]
    TargetModelDeleted,
    #[error("logical model revision must not be negative")]
    InvalidRevision,
    #[error("logical model revision overflowed")]
    RevisionOverflow,
    #[error("logical model timestamp must not be negative")]
    InvalidTimestamp,
    #[error("logical model revision conflict: expected {expected}, actual {actual}")]
    RevisionConflict { expected: i64, actual: i64 },
    #[error("logical model kind does not match its physical target")]
    TargetModelKindMismatch,
}

pub fn validate_logical_model_name(value: &str) -> Result<(), LogicalModelValidationError> {
    match public_name::validate_logical_name_with_limit(value, MAX_LOGICAL_MODEL_NAME_BYTES) {
        Ok(()) => Ok(()),
        Err(LogicalPublicNameValidationError::Empty) => Err(LogicalModelValidationError::EmptyName),
        Err(LogicalPublicNameValidationError::TooLong { .. }) => {
            Err(LogicalModelValidationError::NameTooLong)
        }
        Err(LogicalPublicNameValidationError::NonAscii) => {
            Err(LogicalModelValidationError::NonAsciiName)
        }
        Err(LogicalPublicNameValidationError::InvalidBoundary) => {
            Err(LogicalModelValidationError::InvalidNameBoundary)
        }
        Err(LogicalPublicNameValidationError::InvalidCharacter) => {
            Err(LogicalModelValidationError::InvalidNameCharacter)
        }
    }
}

pub fn normalize_logical_model_name(
    value: impl Into<String>,
) -> Result<String, LogicalModelValidationError> {
    let normalized = value.into().trim().to_string();
    validate_logical_model_name(&normalized)?;
    Ok(normalized)
}

pub fn normalize_logical_model_description(
    value: Option<String>,
) -> Result<Option<String>, LogicalModelValidationError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let normalized = value.trim().to_string();
    if normalized.is_empty() {
        return Ok(None);
    }
    if normalized.chars().count() > MAX_LOGICAL_MODEL_DESCRIPTION_CHARS {
        return Err(LogicalModelValidationError::DescriptionTooLong);
    }
    if normalized.chars().any(char::is_control) {
        return Err(LogicalModelValidationError::DescriptionControlCharacter);
    }
    Ok(Some(normalized))
}

impl LogicalModel {
    pub fn try_create(
        id: i64,
        input: CreateLogicalModelInput,
        target: &Model,
        now: i64,
    ) -> Result<Self, LogicalModelValidationError> {
        if now < 0 {
            return Err(LogicalModelValidationError::InvalidTimestamp);
        }
        if input.target_model_id != target.id {
            return Err(LogicalModelValidationError::TargetModelMismatch);
        }
        if target.deleted_at.is_some() {
            return Err(LogicalModelValidationError::TargetModelDeleted);
        }
        Ok(Self {
            id,
            name: normalize_logical_model_name(input.name)?,
            description: normalize_logical_model_description(input.description)?,
            model_kind: target.model_kind.clone(),
            target_model_id: target.id,
            is_enabled: input.is_enabled,
            revision: 0,
            deleted_at: None,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn plan_update(
        &self,
        input: UpdateLogicalModelInput,
    ) -> Result<LogicalModelUpdatePlan, LogicalModelValidationError> {
        if input.expected_revision < 0 {
            return Err(LogicalModelValidationError::InvalidRevision);
        }
        if input.expected_revision != self.revision {
            return Err(LogicalModelValidationError::RevisionConflict {
                expected: input.expected_revision,
                actual: self.revision,
            });
        }
        let description = normalize_logical_model_description(input.description)?;
        if description == self.description && input.is_enabled == self.is_enabled {
            return Ok(LogicalModelUpdatePlan::Unchanged);
        }
        let next_revision = self
            .revision
            .checked_add(1)
            .ok_or(LogicalModelValidationError::RevisionOverflow)?;
        Ok(LogicalModelUpdatePlan::Changed {
            description,
            is_enabled: input.is_enabled,
            next_revision,
        })
    }

    pub fn plan_rename(
        &self,
        input: RenameLogicalModelInput,
    ) -> Result<LogicalModelRenamePlan, LogicalModelValidationError> {
        if input.expected_revision < 0 {
            return Err(LogicalModelValidationError::InvalidRevision);
        }
        if input.expected_revision != self.revision {
            return Err(LogicalModelValidationError::RevisionConflict {
                expected: input.expected_revision,
                actual: self.revision,
            });
        }
        let name = normalize_logical_model_name(input.name)?;
        if name == self.name {
            return Ok(LogicalModelRenamePlan::Unchanged);
        }
        let next_revision = self
            .revision
            .checked_add(1)
            .ok_or(LogicalModelValidationError::RevisionOverflow)?;
        Ok(LogicalModelRenamePlan::Changed {
            name,
            next_revision,
        })
    }

    pub fn validate_bound_target(&self, target: &Model) -> Result<(), LogicalModelValidationError> {
        if self.revision < 0 {
            return Err(LogicalModelValidationError::InvalidRevision);
        }
        if self.created_at < 0 || self.updated_at < self.created_at {
            return Err(LogicalModelValidationError::InvalidTimestamp);
        }
        validate_logical_model_name(&self.name)?;
        normalize_logical_model_description(self.description.clone())?;
        if self.target_model_id != target.id {
            return Err(LogicalModelValidationError::TargetModelMismatch);
        }
        if target.deleted_at.is_some() {
            return Err(LogicalModelValidationError::TargetModelDeleted);
        }
        if self.model_kind != target.model_kind {
            return Err(LogicalModelValidationError::TargetModelKindMismatch);
        }
        Ok(())
    }

    pub fn plan_target_switch(
        &self,
        target: &Model,
        expected_revision: i64,
    ) -> Result<LogicalModelTargetSwitchPlan, LogicalModelValidationError> {
        if expected_revision < 0 {
            return Err(LogicalModelValidationError::InvalidRevision);
        }
        if expected_revision != self.revision {
            return Err(LogicalModelValidationError::RevisionConflict {
                expected: expected_revision,
                actual: self.revision,
            });
        }
        if target.deleted_at.is_some() {
            return Err(LogicalModelValidationError::TargetModelDeleted);
        }
        if self.model_kind != target.model_kind {
            return Err(LogicalModelValidationError::TargetModelKindMismatch);
        }
        if self.target_model_id == target.id {
            return Ok(LogicalModelTargetSwitchPlan::Unchanged);
        }
        let next_revision = self
            .revision
            .checked_add(1)
            .ok_or(LogicalModelValidationError::RevisionOverflow)?;
        Ok(LogicalModelTargetSwitchPlan::Changed {
            target_model_id: target.id,
            next_revision,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::BillingMode;

    fn target() -> Model {
        Model {
            id: 41,
            provider_id: 7,
            current_version_id: 1,
            revision: 0,
            model_name: "physical-model".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            source_selection_mode: "INHERIT_ALL".to_string(),
            billing_mode: BillingMode::Free,
            deleted_at: None,
            is_enabled: false,
            is_direct_access_enabled: true,
            created_at: 100,
            updated_at: 100,
        }
    }

    #[test]
    fn name_contract_is_exact_ascii_and_case_sensitive() {
        for value in ["a", "Qwen3", "qwen3", "gpt-4.1", "model_name", "a-b"] {
            assert_eq!(normalize_logical_model_name(value).unwrap(), value);
        }
        assert_ne!(
            normalize_logical_model_name("Qwen3").unwrap(),
            normalize_logical_model_name("qwen3").unwrap()
        );
        assert_eq!(normalize_logical_model_name("  Qwen3  ").unwrap(), "Qwen3");
        assert!(validate_logical_model_name(" Qwen3 ").is_err());

        for value in ["", "-a", "a-", ".a", "a.", "a/b", "a:b", "a b", "模型"] {
            assert!(validate_logical_model_name(value).is_err(), "{value:?}");
        }
        assert!(validate_logical_model_name(&"a".repeat(128)).is_ok());
        assert_eq!(
            validate_logical_model_name(&"a".repeat(129)),
            Err(LogicalModelValidationError::NameTooLong)
        );
    }

    #[test]
    fn description_is_trimmed_optional_unicode_and_control_free() {
        assert_eq!(normalize_logical_model_description(None).unwrap(), None);
        assert_eq!(
            normalize_logical_model_description(Some("   ".to_string())).unwrap(),
            None
        );
        assert_eq!(
            normalize_logical_model_description(Some("  公开模型  ".to_string())).unwrap(),
            Some("公开模型".to_string())
        );
        assert_eq!(
            normalize_logical_model_description(Some("x".repeat(501))),
            Err(LogicalModelValidationError::DescriptionTooLong)
        );
        assert_eq!(
            normalize_logical_model_description(Some("bad\ntext".to_string())),
            Err(LogicalModelValidationError::DescriptionControlCharacter)
        );
    }

    #[test]
    fn create_copies_kind_and_allows_currently_disabled_target() {
        let logical = LogicalModel::try_create(
            9,
            CreateLogicalModelInput {
                name: "  public-model ".to_string(),
                description: Some("  manager only ".to_string()),
                target_model_id: 41,
                is_enabled: true,
            },
            &target(),
            1_000,
        )
        .unwrap();
        assert_eq!(logical.name, "public-model");
        assert_eq!(logical.description.as_deref(), Some("manager only"));
        assert_eq!(logical.model_kind, ModelKind::Chat);
        assert_eq!(logical.target_model_id, 41);
        assert!(logical.is_enabled);
        assert_eq!(logical.revision, 0);
        assert_eq!(logical.created_at, 1_000);
        assert_eq!(logical.updated_at, 1_000);
    }

    #[test]
    fn create_rejects_mismatched_or_deleted_target() {
        let input = CreateLogicalModelInput {
            name: "public-model".to_string(),
            description: None,
            target_model_id: 42,
            is_enabled: false,
        };
        assert_eq!(
            LogicalModel::try_create(9, input.clone(), &target(), 1_000),
            Err(LogicalModelValidationError::TargetModelMismatch)
        );
        let mut deleted = target();
        deleted.deleted_at = Some(999);
        assert_eq!(
            LogicalModel::try_create(
                9,
                CreateLogicalModelInput {
                    target_model_id: 41,
                    ..input
                },
                &deleted,
                1_000,
            ),
            Err(LogicalModelValidationError::TargetModelDeleted)
        );
    }

    #[test]
    fn update_checks_revision_before_idempotence() {
        let logical = LogicalModel::try_create(
            9,
            CreateLogicalModelInput {
                name: "public-model".to_string(),
                description: None,
                target_model_id: 41,
                is_enabled: true,
            },
            &target(),
            1_000,
        )
        .unwrap();
        let unchanged = UpdateLogicalModelInput {
            description: Some("  ".to_string()),
            is_enabled: true,
            expected_revision: 0,
        };
        assert_eq!(
            logical.plan_update(unchanged.clone()).unwrap(),
            LogicalModelUpdatePlan::Unchanged
        );
        assert_eq!(
            logical.plan_update(UpdateLogicalModelInput {
                expected_revision: 1,
                ..unchanged
            }),
            Err(LogicalModelValidationError::RevisionConflict {
                expected: 1,
                actual: 0,
            })
        );
    }

    #[test]
    fn ordinary_update_increments_revision_without_changing_name_or_target() {
        let logical = LogicalModel::try_create(
            9,
            CreateLogicalModelInput {
                name: "public-model".to_string(),
                description: None,
                target_model_id: 41,
                is_enabled: true,
            },
            &target(),
            1_000,
        )
        .unwrap();
        assert_eq!(
            logical
                .plan_update(UpdateLogicalModelInput {
                    description: Some("description".to_string()),
                    is_enabled: false,
                    expected_revision: 0,
                })
                .unwrap(),
            LogicalModelUpdatePlan::Changed {
                description: Some("description".to_string()),
                is_enabled: false,
                next_revision: 1,
            }
        );
        assert_eq!(logical.name, "public-model");
        assert_eq!(logical.target_model_id, 41);
    }

    #[test]
    fn rename_has_an_independent_revision_checked_plan() {
        let logical = LogicalModel::try_create(
            9,
            CreateLogicalModelInput {
                name: "public-model".to_string(),
                description: None,
                target_model_id: 41,
                is_enabled: true,
            },
            &target(),
            1_000,
        )
        .unwrap();
        assert_eq!(
            logical
                .plan_rename(RenameLogicalModelInput {
                    name: " renamed-model ".to_string(),
                    expected_revision: 0,
                })
                .unwrap(),
            LogicalModelRenamePlan::Changed {
                name: "renamed-model".to_string(),
                next_revision: 1,
            }
        );
        assert_eq!(
            logical
                .plan_rename(RenameLogicalModelInput {
                    name: "public-model".to_string(),
                    expected_revision: 0,
                })
                .unwrap(),
            LogicalModelRenamePlan::Unchanged
        );
        assert_eq!(
            logical.plan_rename(RenameLogicalModelInput {
                name: "renamed-model".to_string(),
                expected_revision: 1,
            }),
            Err(LogicalModelValidationError::RevisionConflict {
                expected: 1,
                actual: 0,
            })
        );
    }

    #[test]
    fn persisted_binding_validation_rejects_kind_drift() {
        let logical = LogicalModel::try_create(
            9,
            CreateLogicalModelInput {
                name: "public-model".to_string(),
                description: None,
                target_model_id: 41,
                is_enabled: true,
            },
            &target(),
            1_000,
        )
        .unwrap();
        let mut changed = target();
        changed.model_kind = ModelKind::Embedding;
        assert_eq!(
            logical.validate_bound_target(&changed),
            Err(LogicalModelValidationError::TargetModelKindMismatch)
        );
    }
}
