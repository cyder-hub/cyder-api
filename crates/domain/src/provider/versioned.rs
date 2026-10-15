use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::channel::{ChannelConfig, ChannelConfigError, ChannelType};
use crate::enums::ProviderApiKeyMode;

#[cfg(any(test, feature = "test-support"))]
use super::balance::ProviderBalanceConfigError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UpstreamWireFamily {
    Openai,
    Responses,
    Anthropic,
    Gemini,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderRoot {
    pub id: i64,
    pub current_version_id: i64,
    pub provider_key: String,
    pub name: String,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderVersion {
    pub id: i64,
    pub provider_id: i64,

    pub is_enabled: bool,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub channel_type: ChannelType,
    pub config_structure_version: u32,
    pub channel_config: ChannelConfig,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderCatalogAggregate {
    pub root: ProviderRoot,
    pub current: ProviderVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderVersionDraft {
    pub name: String,
    pub is_enabled: bool,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub channel_type: ChannelType,
    pub config_structure_version: u32,
    pub channel_config: ChannelConfig,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderCurrentMutationPlan {
    Noop,
    UpdateRoot {
        expected_revision: i64,
        new_revision: i64,
        name: String,
    },
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        name: String,
        version: ProviderVersion,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ProviderContractError {
    #[error("provider revision does not match")]
    RevisionConflict,
    #[error("provider aggregate ownership is invalid")]
    InvalidOwnership,
    #[error("provider value is invalid")]
    InvalidValue,
    #[error(transparent)]
    InvalidChannelConfig(#[from] ChannelConfigError),
    #[error("Provider Credential Secret identity cannot be replaced")]
    CredentialSecretReplacement,
    #[error("Provider Credential lifecycle transition is invalid")]
    InvalidCredentialLifecycle,
    #[cfg(any(test, feature = "test-support"))]
    #[error(transparent)]
    InvalidBalanceQueryConfig(#[from] ProviderBalanceConfigError),
    #[error("numeric revision or version overflow")]
    Overflow,
}

impl ProviderCatalogAggregate {
    /// Historical aggregates remain readable, but every new root/version writes
    /// only the current configuration structure.
    pub fn validate_for_create(&self) -> Result<(), ProviderContractError> {
        self.validate()?;
        if self.current.config_structure_version != crate::channel::CHANNEL_CONFIG_STRUCTURE_VERSION
        {
            return Err(ChannelConfigError::UnsupportedVersion.into());
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), ProviderContractError> {
        validate_positive(self.root.id)?;
        validate_positive(self.root.current_version_id)?;
        validate_text(&self.root.provider_key, 120)?;
        validate_text(&self.root.name, 120)?;
        if self.root.current_version_id != self.current.id
            || self.current.provider_id != self.root.id
            || self.root.revision < 0
            || self.root.created_at < 0
            || self.root.updated_at < self.root.created_at
        {
            return Err(ProviderContractError::InvalidOwnership);
        }
        validate_provider_version(&self.current)?;
        Ok(())
    }

    pub fn plan_current_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ProviderVersionDraft,
    ) -> Result<ProviderCurrentMutationPlan, ProviderContractError> {
        self.validate()?;
        if self.root.revision != expected_revision {
            return Err(ProviderContractError::RevisionConflict);
        }
        validate_text(&draft.name, 120)?;
        if now < self.root.updated_at {
            return Err(ProviderContractError::InvalidValue);
        }
        if draft.config_structure_version != crate::channel::CHANNEL_CONFIG_STRUCTURE_VERSION {
            return Err(ChannelConfigError::UnsupportedVersion.into());
        }
        draft
            .channel_config
            .validate_version(draft.channel_type, draft.config_structure_version)?;
        let candidate = ProviderVersion {
            id: new_version_id,
            provider_id: self.root.id,
            is_enabled: draft.is_enabled,
            credential_selection_mode: draft.credential_selection_mode,
            channel_type: draft.channel_type,
            config_structure_version: draft.config_structure_version,
            channel_config: draft.channel_config,
            created_at: now,
        };
        let configuration_changed = !same_provider_semantics(&self.current, &candidate);
        if !configuration_changed && self.root.name == draft.name {
            return Ok(ProviderCurrentMutationPlan::Noop);
        }
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(ProviderContractError::Overflow)?;
        if !configuration_changed {
            return Ok(ProviderCurrentMutationPlan::UpdateRoot {
                expected_revision,
                new_revision,
                name: draft.name,
            });
        }
        validate_provider_version(&candidate)?;
        if candidate.id == self.current.id {
            return Err(ProviderContractError::InvalidOwnership);
        }
        Ok(ProviderCurrentMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            name: draft.name,
            version: candidate,
        })
    }
}

impl ProviderVersion {
    pub fn validate(&self) -> Result<(), ProviderContractError> {
        validate_provider_version(self)
    }
}

fn validate_provider_version(version: &ProviderVersion) -> Result<(), ProviderContractError> {
    validate_positive(version.id)?;
    validate_positive(version.provider_id)?;
    if version.created_at < 0 {
        return Err(ProviderContractError::InvalidValue);
    }
    version
        .channel_config
        .validate_version(version.channel_type, version.config_structure_version)?;
    Ok(())
}

fn validate_text(value: &str, max_chars: usize) -> Result<(), ProviderContractError> {
    if value.trim().is_empty()
        || value.trim() != value
        || value.chars().count() > max_chars
        || value.chars().any(char::is_control)
    {
        Err(ProviderContractError::InvalidValue)
    } else {
        Ok(())
    }
}

fn validate_positive(value: i64) -> Result<(), ProviderContractError> {
    if value > 0 {
        Ok(())
    } else {
        Err(ProviderContractError::InvalidValue)
    }
}

fn same_provider_semantics(left: &ProviderVersion, right: &ProviderVersion) -> bool {
    left.is_enabled == right.is_enabled
        && left.credential_selection_mode == right.credential_selection_mode
        && left.channel_type == right.channel_type
        && left.config_structure_version == right.config_structure_version
        && left.channel_config == right.channel_config
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProviderCredentialIdentity {
    pub id: i64,
    pub provider_id: i64,
    pub credential_form: crate::channel::ChannelCredentialForm,
    pub key_mask: String,
    pub revision: i64,
    pub secret_hmac: Option<String>,
    pub description: Option<String>,
    pub is_enabled: bool,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl std::fmt::Debug for ProviderCredentialIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderCredentialIdentity")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("credential_form", &self.credential_form)
            .field("key_mask", &self.key_mask)
            .field("revision", &self.revision)
            .field("secret_material", &"<redacted>")
            .field("is_enabled", &self.is_enabled)
            .field("deleted_at", &self.deleted_at)
            .finish()
    }
}

impl ProviderCredentialIdentity {
    pub fn validate_channel_applicability(
        &self,
        channel_type: ChannelType,
    ) -> Result<(), crate::channel::ChannelContractError> {
        channel_type
            .definition()
            .validate_credential(self.credential_form)
    }

    pub fn validate_rewrap(&self, candidate_hmac: &str) -> Result<(), ProviderContractError> {
        if self.deleted_at.is_some() || self.secret_hmac.as_deref() != Some(candidate_hmac) {
            Err(ProviderContractError::CredentialSecretReplacement)
        } else {
            Ok(())
        }
    }

    pub fn plan_metadata_update(
        &self,
        expected_revision: i64,
        description: Option<String>,
        is_enabled: bool,
        now: i64,
    ) -> Result<Option<Self>, ProviderContractError> {
        self.require_revision(expected_revision)?;
        if self.deleted_at.is_some() || now < self.updated_at {
            return Err(ProviderContractError::InvalidCredentialLifecycle);
        }
        Self::validate_description(description.as_deref())?;
        if self.description == description && self.is_enabled == is_enabled {
            return Ok(None);
        }
        let mut next = self.clone();
        next.revision = self
            .revision
            .checked_add(1)
            .ok_or(ProviderContractError::Overflow)?;
        next.description = description;
        next.is_enabled = is_enabled;
        next.updated_at = now.max(
            self.updated_at
                .checked_add(1)
                .ok_or(ProviderContractError::Overflow)?,
        );
        Ok(Some(next))
    }

    pub fn plan_delete(
        &self,
        expected_revision: i64,
        now: i64,
    ) -> Result<Self, ProviderContractError> {
        self.require_revision(expected_revision)?;
        if self.deleted_at.is_some() || now < self.updated_at {
            return Err(ProviderContractError::InvalidCredentialLifecycle);
        }
        let mut deleted = self.clone();
        deleted.revision = self
            .revision
            .checked_add(1)
            .ok_or(ProviderContractError::Overflow)?;
        deleted.secret_hmac = None;
        deleted.is_enabled = false;
        deleted.updated_at = now.max(
            self.updated_at
                .checked_add(1)
                .ok_or(ProviderContractError::Overflow)?,
        );
        deleted.deleted_at = Some(deleted.updated_at);
        Ok(deleted)
    }

    fn require_revision(&self, expected_revision: i64) -> Result<(), ProviderContractError> {
        if self.revision < 1 {
            return Err(ProviderContractError::InvalidValue);
        }
        if expected_revision != self.revision {
            return Err(ProviderContractError::RevisionConflict);
        }
        Ok(())
    }

    pub fn validate_description(description: Option<&str>) -> Result<(), ProviderContractError> {
        if description
            .is_some_and(|value| value.chars().count() > 500 || value.chars().any(char::is_control))
        {
            return Err(ProviderContractError::InvalidValue);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::CHANNEL_CONFIG_STRUCTURE_VERSION;
    use crate::channel::{ChannelCredentialForm, KnownApiRootConfig, VertexChannelConfig};

    fn provider() -> ProviderCatalogAggregate {
        ProviderCatalogAggregate {
            root: ProviderRoot {
                id: 1,
                current_version_id: 101,
                provider_key: "stable-key".into(),
                name: "Provider".into(),
                revision: 0,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: ProviderVersion {
                id: 101,
                provider_id: 1,
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openai,
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
                created_at: 1,
            },
        }
    }

    #[test]
    fn source_valid_unicode_provider_names_are_valid_statistics_labels() {
        for name in ["中".repeat(100), "名".repeat(120), "🦀".repeat(120)] {
            let mut source = provider();
            source.root.name = name.clone();
            source.validate_for_create().unwrap();
            crate::statistics::operations::OperationsFrozenIdentity {
                id: source.root.id,
                name: Some(name),
            }
            .validate()
            .unwrap();
        }
    }

    #[test]
    fn provider_update_is_cas_versioned_and_noop_aware() {
        let aggregate = provider();
        let same = ProviderVersionDraft {
            name: "Provider".to_string(),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(crate::channel::KnownApiRootConfig::default()),
        };
        assert_eq!(
            aggregate
                .plan_current_update(0, 102, 2, same.clone())
                .unwrap(),
            ProviderCurrentMutationPlan::Noop
        );
        assert_eq!(
            aggregate.plan_current_update(1, 102, 2, same),
            Err(ProviderContractError::RevisionConflict)
        );
        let changed = aggregate
            .plan_current_update(
                0,
                102,
                2,
                ProviderVersionDraft {
                    name: "Renamed".to_string(),
                    is_enabled: true,
                    credential_selection_mode: ProviderApiKeyMode::Random,
                    channel_type: ChannelType::Openai,
                    config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                    channel_config: ChannelConfig::Openai(
                        crate::channel::KnownApiRootConfig::default(),
                    ),
                },
            )
            .unwrap();
        assert!(matches!(
            changed,
            ProviderCurrentMutationPlan::AppendVersion {
                new_revision: 1,
                version: ProviderVersion { id: 102, .. },
                ..
            }
        ));
        assert_eq!(aggregate.root.provider_key, "stable-key");
    }

    #[test]
    fn generation_policy_change_appends_provider_version_and_v1_is_never_new_writer_input() {
        use crate::channel::{ChannelApiId, GenerationApiPolicy};
        let mut aggregate = provider();
        aggregate.current.config_structure_version = 1;
        aggregate.validate().unwrap();
        assert_eq!(
            aggregate.validate_for_create(),
            Err(ChannelConfigError::UnsupportedVersion.into())
        );
        let mut draft = ProviderVersionDraft {
            name: aggregate.root.name.clone(),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: 1,
            channel_config: aggregate.current.channel_config.clone(),
        };
        assert_eq!(
            aggregate.plan_current_update(0, 102, 2, draft.clone()),
            Err(ChannelConfigError::UnsupportedVersion.into())
        );
        draft.config_structure_version = CHANNEL_CONFIG_STRUCTURE_VERSION;
        let policy = GenerationApiPolicy::try_new(
            ChannelType::Openai,
            ChannelApiId::ChatCompletions,
            [ChannelApiId::Responses],
        )
        .unwrap();
        draft
            .channel_config
            .set_generation_api_policy(policy.clone())
            .unwrap();
        let ProviderCurrentMutationPlan::AppendVersion {
            version,
            new_revision,
            ..
        } = aggregate.plan_current_update(0, 102, 2, draft).unwrap()
        else {
            panic!("new policy must append immutable version")
        };
        assert_eq!(version.id, 102);
        assert_eq!(version.config_structure_version, 2);
        assert_eq!(version.channel_config.generation_api_policy(), &policy);
        assert_eq!(new_revision, 1);
        assert_eq!(aggregate.current.config_structure_version, 1);
        assert_eq!(
            aggregate
                .current
                .channel_config
                .generation_api_policy()
                .default_api(),
            ChannelApiId::Responses
        );
    }

    #[test]
    fn current_name_updates_root_without_fabricating_history_and_overflow_is_checked() {
        let aggregate = provider();
        let draft = ProviderVersionDraft {
            name: "Renamed".into(),
            is_enabled: aggregate.current.is_enabled,
            credential_selection_mode: aggregate.current.credential_selection_mode.clone(),
            channel_type: aggregate.current.channel_type,
            config_structure_version: aggregate.current.config_structure_version,
            channel_config: aggregate.current.channel_config.clone(),
        };
        assert_eq!(
            aggregate
                .plan_current_update(0, 0, 2, draft.clone())
                .unwrap(),
            ProviderCurrentMutationPlan::UpdateRoot {
                expected_revision: 0,
                new_revision: 1,
                name: "Renamed".into()
            }
        );
        assert_eq!(aggregate.current.id, 101);
        let mut max = aggregate.clone();
        max.root.revision = i64::MAX;
        let same = ProviderVersionDraft {
            name: max.root.name.clone(),
            ..draft.clone()
        };
        assert_eq!(
            max.plan_current_update(i64::MAX, 0, 2, same).unwrap(),
            ProviderCurrentMutationPlan::Noop
        );
        assert_eq!(
            max.plan_current_update(i64::MAX, 0, 2, draft.clone()),
            Err(ProviderContractError::Overflow)
        );
        assert_eq!(
            aggregate.plan_current_update(0, 102, 0, draft),
            Err(ProviderContractError::InvalidValue)
        );
    }

    #[test]
    fn multiple_instances_of_the_same_channel_have_independent_identity() {
        let first = provider();
        let mut second = provider();
        second.root.id = 2;
        second.root.provider_key = "second-key".into();
        second.root.current_version_id = 201;
        second.current.id = 201;
        second.current.provider_id = 2;
        first.validate().unwrap();
        second.validate().unwrap();
        assert_ne!(first.root.id, second.root.id);
        assert_eq!(first.current.channel_type, second.current.channel_type);
    }

    #[test]
    fn channel_version_rejects_mismatch_and_preserves_aggregate_cas() {
        let aggregate = provider();
        let mut invalid = aggregate.clone();
        invalid.current.channel_type = ChannelType::Gemini;
        assert_eq!(
            invalid.validate(),
            Err(ProviderContractError::InvalidChannelConfig(
                ChannelConfigError::TypeMismatch
            ))
        );
        invalid.current.channel_type = ChannelType::Openai;
        invalid.current.config_structure_version = 99;
        assert_eq!(
            invalid.validate(),
            Err(ProviderContractError::InvalidChannelConfig(
                ChannelConfigError::UnsupportedVersion
            ))
        );
        let switched = aggregate
            .current
            .channel_config
            .plan_type_switch(
                ChannelType::VertexAi,
                Some(VertexChannelConfig {
                    generation_api_policy: crate::channel::GenerationApiPolicy::initial(
                        crate::channel::ChannelType::VertexAi,
                    ),
                    project: "test-project".into(),
                    location: "global".into(),
                    use_proxy: false,
                }),
            )
            .unwrap();
        let plan = aggregate
            .plan_current_update(
                0,
                102,
                2,
                ProviderVersionDraft {
                    name: aggregate.root.name.clone(),
                    is_enabled: true,
                    credential_selection_mode: aggregate.current.credential_selection_mode.clone(),
                    channel_type: ChannelType::VertexAi,
                    config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                    channel_config: switched.config,
                },
            )
            .unwrap();
        let ProviderCurrentMutationPlan::AppendVersion {
            version,
            new_revision,
            ..
        } = plan
        else {
            panic!("type switch requires a version");
        };
        assert_eq!(new_revision, 1);
        assert_eq!(version.provider_id, aggregate.root.id);
        assert_eq!(version.id, 102);
        assert_eq!(aggregate.current.channel_type, ChannelType::Openai);
        assert_eq!(
            version
                .channel_type
                .definition()
                .validate_credential(ChannelCredentialForm::ApiKey),
            Err(crate::channel::ChannelContractError::IncompatibleCredential)
        );
    }

    #[test]
    fn credential_rewrap_preserves_identity_and_delete_clears_it() {
        let credential = ProviderCredentialIdentity {
            id: 7,
            provider_id: 1,
            credential_form: ChannelCredentialForm::ApiKey,
            key_mask: "sk-t****test".into(),
            revision: 1,
            secret_hmac: Some("identity-a".to_string()),
            description: Some("primary".to_string()),
            is_enabled: true,
            deleted_at: None,
            created_at: 1,
            updated_at: 1,
        };
        assert!(credential.validate_rewrap("identity-a").is_ok());
        let retained = credential.clone();
        credential
            .validate_channel_applicability(ChannelType::Gemini)
            .unwrap();
        assert_eq!(
            credential.validate_channel_applicability(ChannelType::VertexAi),
            Err(crate::channel::ChannelContractError::IncompatibleCredential)
        );
        credential
            .validate_channel_applicability(ChannelType::Openai)
            .unwrap();
        assert_eq!(credential, retained);
        assert_eq!(
            credential.validate_rewrap("identity-b"),
            Err(ProviderContractError::CredentialSecretReplacement)
        );
        assert!(
            credential
                .plan_metadata_update(1, Some("primary".into()), true, 2)
                .unwrap()
                .is_none()
        );
        let renamed = credential
            .plan_metadata_update(1, Some("rotated label".into()), true, 2)
            .unwrap()
            .unwrap();
        assert_eq!(renamed.secret_hmac.as_deref(), Some("identity-a"));
        assert_eq!(renamed.revision, 2);
        assert_eq!(renamed.key_mask, credential.key_mask);
        let deleted = renamed.plan_delete(2, 3).unwrap();
        assert_eq!(deleted.secret_hmac, None);
        assert!(!deleted.is_enabled);
        assert_eq!(deleted.deleted_at, Some(3));
        assert_eq!(deleted.revision, 3);
        assert_eq!(deleted.key_mask, credential.key_mask);
        assert_eq!(deleted.created_at, credential.created_at);
    }

    fn current_credential() -> ProviderCredentialIdentity {
        ProviderCredentialIdentity {
            id: 7,
            provider_id: 1,
            credential_form: ChannelCredentialForm::ApiKey,
            key_mask: "migrated****mask".into(),
            revision: 8,
            secret_hmac: Some("private-hmac-marker".into()),
            description: Some("original".into()),
            is_enabled: true,
            deleted_at: None,
            created_at: 100,
            updated_at: 200,
        }
    }

    #[test]
    fn credential_metadata_requires_revision_and_preserves_immutable_identity() {
        let credential = current_credential();
        assert_eq!(
            credential.plan_metadata_update(7, credential.description.clone(), true, 200),
            Err(ProviderContractError::RevisionConflict)
        );
        let changed = credential
            .plan_metadata_update(8, Some("new description".into()), false, 200)
            .unwrap()
            .unwrap();
        assert_eq!(changed.revision, 9);
        assert_eq!(changed.updated_at, 201);
        assert_eq!(changed.key_mask, credential.key_mask);
        assert_eq!(changed.created_at, credential.created_at);
        assert_eq!(changed.secret_hmac, credential.secret_hmac);
        assert_eq!(
            changed.plan_delete(8, 202),
            Err(ProviderContractError::RevisionConflict)
        );
        let deleted = changed.plan_delete(9, 201).unwrap();
        assert_eq!(deleted.updated_at, 202);
        assert_eq!(deleted.revision, 10);
        assert_eq!(deleted.key_mask, credential.key_mask);
        assert_eq!(
            deleted.plan_delete(10, 203),
            Err(ProviderContractError::InvalidCredentialLifecycle)
        );
        assert_eq!(
            deleted.plan_metadata_update(10, None, true, 203),
            Err(ProviderContractError::InvalidCredentialLifecycle)
        );
        assert!(!format!("{credential:?}").contains("private-hmac-marker"));
    }

    #[test]
    fn credential_noop_does_not_overflow_and_mutations_check_revision_and_time() {
        let mut credential = current_credential();
        credential.revision = i64::MAX;
        assert_eq!(
            credential
                .plan_metadata_update(i64::MAX, credential.description.clone(), true, 200)
                .unwrap(),
            None
        );
        assert_eq!(
            credential.plan_metadata_update(i64::MAX, None, false, 200),
            Err(ProviderContractError::Overflow)
        );
        assert_eq!(
            credential.plan_delete(i64::MAX, 200),
            Err(ProviderContractError::Overflow)
        );
        credential.revision = 8;
        assert_eq!(
            credential.plan_metadata_update(8, None, false, 199),
            Err(ProviderContractError::InvalidCredentialLifecycle)
        );
        assert_eq!(
            credential.plan_metadata_update(8, Some("bad\nlabel".into()), false, 200),
            Err(ProviderContractError::InvalidValue)
        );
        assert_eq!(
            credential.plan_metadata_update(8, Some("x".repeat(501)), false, 200),
            Err(ProviderContractError::InvalidValue)
        );
        credential.updated_at = i64::MAX;
        assert_eq!(
            credential.plan_metadata_update(8, None, false, i64::MAX),
            Err(ProviderContractError::Overflow)
        );
        assert_eq!(
            credential.plan_delete(8, i64::MAX),
            Err(ProviderContractError::Overflow)
        );
    }
}
