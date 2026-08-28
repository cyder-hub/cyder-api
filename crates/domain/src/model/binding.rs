use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub const INHERIT_ALL_MODE: &str = "INHERIT_ALL";
pub const EXPLICIT_MODE: &str = "EXPLICIT";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSourceBindingInput {
    pub source_id: i64,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSourceConfig {
    pub source_selection_mode: String,
    #[serde(default)]
    pub bindings: Vec<ModelSourceBindingInput>,
}

impl ModelSourceConfig {
    pub fn inherit_all() -> Self {
        Self {
            source_selection_mode: INHERIT_ALL_MODE.to_string(),
            bindings: Vec::new(),
        }
    }

    pub fn explicit(bindings: Vec<ModelSourceBindingInput>) -> Self {
        Self {
            source_selection_mode: EXPLICIT_MODE.to_string(),
            bindings,
        }
    }

    pub fn normalized(&self) -> Result<Self, ModelSourceBindingValidationError> {
        validate_source_config(self)?;
        let mut normalized = self.clone();
        normalized.bindings.sort_by_key(|binding| binding.source_id);
        Ok(normalized)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSourceBinding {
    pub model_id: i64,
    pub source_id: i64,
    pub is_default: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceBindingCandidate {
    pub source_id: i64,
    pub provider_id: i64,
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelSourceBindingValidationError {
    #[error("INHERIT_ALL model source config must not contain bindings")]
    InheritAllHasBindings,
    #[error("source_selection_mode must be INHERIT_ALL or EXPLICIT")]
    InvalidSelectionMode,
    #[error("model source binding source_id must be positive")]
    NonPositiveSourceId,
    #[error("model source {0} is bound more than once")]
    DuplicateSource(i64),
    #[error("a model may have at most one default source")]
    MultipleDefaults,
    #[error("model source config references missing source(s): {0}")]
    MissingSources(String),
    #[error("deleted upstream source {0} cannot be bound")]
    DeletedSource(i64),
    #[error("upstream source {source_id} does not belong to provider {provider_id}")]
    ProviderMismatch { source_id: i64, provider_id: i64 },
}

pub fn validate_source_config(
    config: &ModelSourceConfig,
) -> Result<(), ModelSourceBindingValidationError> {
    match config.source_selection_mode.as_str() {
        INHERIT_ALL_MODE if !config.bindings.is_empty() => {
            Err(ModelSourceBindingValidationError::InheritAllHasBindings)
        }
        INHERIT_ALL_MODE => Ok(()),
        EXPLICIT_MODE => {
            let mut source_ids = BTreeSet::new();
            let mut default_count = 0;
            for binding in &config.bindings {
                if binding.source_id <= 0 {
                    return Err(ModelSourceBindingValidationError::NonPositiveSourceId);
                }
                if !source_ids.insert(binding.source_id) {
                    return Err(ModelSourceBindingValidationError::DuplicateSource(
                        binding.source_id,
                    ));
                }
                if binding.is_default {
                    default_count += 1;
                }
            }
            if default_count > 1 {
                return Err(ModelSourceBindingValidationError::MultipleDefaults);
            }
            Ok(())
        }
        _ => Err(ModelSourceBindingValidationError::InvalidSelectionMode),
    }
}

pub fn validate_binding_sources(
    provider_id: i64,
    config: &ModelSourceConfig,
    source_rows: &[SourceBindingCandidate],
) -> Result<(), ModelSourceBindingValidationError> {
    let expected_ids = config
        .bindings
        .iter()
        .map(|binding| binding.source_id)
        .collect::<BTreeSet<_>>();
    let actual_ids = source_rows
        .iter()
        .map(|source| source.source_id)
        .collect::<BTreeSet<_>>();

    if expected_ids != actual_ids {
        let missing = expected_ids
            .difference(&actual_ids)
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        return Err(ModelSourceBindingValidationError::MissingSources(
            missing.join(", "),
        ));
    }

    for source in source_rows {
        if source.deleted {
            return Err(ModelSourceBindingValidationError::DeletedSource(
                source.source_id,
            ));
        }
        if source.provider_id != provider_id {
            return Err(ModelSourceBindingValidationError::ProviderMismatch {
                source_id: source.source_id,
                provider_id,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_config_shape_is_validated_without_persistence() {
        assert_eq!(
            validate_source_config(&ModelSourceConfig {
                source_selection_mode: INHERIT_ALL_MODE.to_string(),
                bindings: vec![ModelSourceBindingInput {
                    source_id: 1,
                    is_default: false,
                }],
            }),
            Err(ModelSourceBindingValidationError::InheritAllHasBindings)
        );
        assert_eq!(
            validate_source_config(&ModelSourceConfig::explicit(vec![
                ModelSourceBindingInput {
                    source_id: 1,
                    is_default: true,
                },
                ModelSourceBindingInput {
                    source_id: 2,
                    is_default: true,
                },
            ])),
            Err(ModelSourceBindingValidationError::MultipleDefaults)
        );
    }

    #[test]
    fn source_ownership_and_lifecycle_are_validated_without_persistence() {
        let config = ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
            source_id: 7,
            is_default: true,
        }]);
        assert!(
            validate_binding_sources(
                3,
                &config,
                &[SourceBindingCandidate {
                    source_id: 7,
                    provider_id: 3,
                    deleted: false,
                }],
            )
            .is_ok()
        );
        assert_eq!(
            validate_binding_sources(
                3,
                &config,
                &[SourceBindingCandidate {
                    source_id: 7,
                    provider_id: 4,
                    deleted: false,
                }],
            ),
            Err(ModelSourceBindingValidationError::ProviderMismatch {
                source_id: 7,
                provider_id: 3,
            })
        );
    }
}
