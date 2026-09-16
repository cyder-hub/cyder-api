use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::enums::{ProviderApiKeyMode, ReportedCostProfile, UpstreamProfileType};

use super::balance::{ProviderBalanceConfigError, ProviderBalanceQueryConfig};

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
    pub current_name: String,
    pub balance_query_config: Option<ProviderBalanceQueryConfig>,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderVersion {
    pub id: i64,
    pub provider_id: i64,
    pub version_no: i64,
    pub name: String,
    pub is_enabled: bool,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub default_source_id: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRoot {
    pub id: i64,
    pub provider_id: i64,
    pub current_version_id: i64,
    pub wire_family: UpstreamWireFamily,
    pub profile_type: UpstreamProfileType,
    pub revision: i64,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceVersion {
    pub id: i64,
    pub source_id: i64,
    pub version_no: i64,
    pub is_enabled: bool,
    pub reported_cost_profile: ReportedCostProfile,
    pub base_url: String,
    pub use_proxy: bool,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<String>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<String>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderCatalogAggregate {
    pub root: ProviderRoot,
    pub current: ProviderVersion,
    pub sources: Vec<SourceAggregate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceAggregate {
    pub root: SourceRoot,
    pub current: SourceVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderVersionDraft {
    pub name: String,
    pub is_enabled: bool,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub default_source_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceVersionDraft {
    pub is_enabled: bool,
    pub reported_cost_profile: ReportedCostProfile,
    pub base_url: String,
    pub use_proxy: bool,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<String>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<String>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderMutationPlan {
    Noop,
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        version: ProviderVersion,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderCurrentMutationPlan {
    Noop,
    UpdateRoot {
        expected_revision: i64,
        new_revision: i64,
        balance_query_config: Option<ProviderBalanceQueryConfig>,
    },
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        version: ProviderVersion,
        balance_query_config: Option<ProviderBalanceQueryConfig>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceMutationPlan {
    Noop,
    AppendVersion {
        expected_revision: i64,
        new_revision: i64,
        version: SourceVersion,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ProviderContractError {
    #[error("provider revision does not match")]
    RevisionConflict,
    #[error("provider aggregate ownership is invalid")]
    InvalidOwnership,
    #[error("provider or Source value is invalid")]
    InvalidValue,
    #[error("a live Source already owns this Provider wire family")]
    DuplicateWireFamily,
    #[error("default Source does not belong to this Provider")]
    InvalidDefaultSource,
    #[error("Provider Credential Secret identity cannot be replaced")]
    CredentialSecretReplacement,
    #[error("Provider Credential lifecycle transition is invalid")]
    InvalidCredentialLifecycle,
    #[error(transparent)]
    InvalidBalanceQueryConfig(#[from] ProviderBalanceConfigError),
    #[error("numeric revision or version overflow")]
    Overflow,
}

impl ProviderCatalogAggregate {
    pub fn validate(&self) -> Result<(), ProviderContractError> {
        validate_positive(self.root.id)?;
        validate_positive(self.root.current_version_id)?;
        validate_text(&self.root.provider_key, 120)?;
        if self.root.current_version_id != self.current.id
            || self.current.provider_id != self.root.id
            || self.current.version_no <= 0
            || self.root.current_name != self.current.name
            || self.root.revision < 0
            || self.root.updated_at < self.root.created_at
        {
            return Err(ProviderContractError::InvalidOwnership);
        }
        validate_provider_version(&self.current, &self.sources)?;
        if let Some(config) = &self.root.balance_query_config {
            config.validate()?;
        }
        let mut ids = BTreeSet::new();
        let mut families = BTreeSet::new();
        for source in &self.sources {
            source.validate()?;
            if source.root.provider_id != self.root.id
                || !ids.insert(source.root.id)
                || (source.root.deleted_at.is_none() && !families.insert(source.root.wire_family))
            {
                return Err(if source.root.provider_id != self.root.id {
                    ProviderContractError::InvalidOwnership
                } else {
                    ProviderContractError::DuplicateWireFamily
                });
            }
        }
        Ok(())
    }

    pub fn plan_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ProviderVersionDraft,
    ) -> Result<ProviderMutationPlan, ProviderContractError> {
        self.validate()?;
        if self.root.revision != expected_revision {
            return Err(ProviderContractError::RevisionConflict);
        }
        let candidate = ProviderVersion {
            id: new_version_id,
            provider_id: self.root.id,
            version_no: self
                .current
                .version_no
                .checked_add(1)
                .ok_or(ProviderContractError::Overflow)?,
            name: draft.name,
            is_enabled: draft.is_enabled,
            credential_selection_mode: draft.credential_selection_mode,
            default_source_id: draft.default_source_id,
            created_at: now,
        };
        validate_provider_version(&candidate, &self.sources)?;
        if same_provider_semantics(&self.current, &candidate) {
            return Ok(ProviderMutationPlan::Noop);
        }
        Ok(ProviderMutationPlan::AppendVersion {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(ProviderContractError::Overflow)?,
            version: candidate,
        })
    }

    pub fn plan_current_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        version_draft: ProviderVersionDraft,
        balance_query_config: Option<ProviderBalanceQueryConfig>,
    ) -> Result<ProviderCurrentMutationPlan, ProviderContractError> {
        if let Some(config) = &balance_query_config {
            config.validate()?;
        }
        let version_plan =
            self.plan_update(expected_revision, new_version_id, now, version_draft)?;
        let balance_changed = self.root.balance_query_config != balance_query_config;
        match (version_plan, balance_changed) {
            (ProviderMutationPlan::Noop, false) => Ok(ProviderCurrentMutationPlan::Noop),
            (ProviderMutationPlan::Noop, true) => Ok(ProviderCurrentMutationPlan::UpdateRoot {
                expected_revision,
                new_revision: expected_revision
                    .checked_add(1)
                    .ok_or(ProviderContractError::Overflow)?,
                balance_query_config,
            }),
            (
                ProviderMutationPlan::AppendVersion {
                    expected_revision,
                    new_revision,
                    version,
                },
                _,
            ) => Ok(ProviderCurrentMutationPlan::AppendVersion {
                expected_revision,
                new_revision,
                version,
                balance_query_config,
            }),
        }
    }
}

impl SourceAggregate {
    pub fn validate(&self) -> Result<(), ProviderContractError> {
        if self.root.id <= 0
            || self.root.provider_id <= 0
            || self.root.current_version_id != self.current.id
            || self.current.source_id != self.root.id
            || self.current.version_no <= 0
            || self.root.revision < 0
            || self.root.wire_family != wire_family(self.root.profile_type)
            || self.root.updated_at < self.root.created_at
        {
            return Err(ProviderContractError::InvalidOwnership);
        }
        validate_source_version(self.root.profile_type, &self.current)
    }

    pub fn plan_update(
        &self,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: SourceVersionDraft,
    ) -> Result<SourceMutationPlan, ProviderContractError> {
        self.validate()?;
        if self.root.revision != expected_revision {
            return Err(ProviderContractError::RevisionConflict);
        }
        let candidate = SourceVersion {
            id: new_version_id,
            source_id: self.root.id,
            version_no: self
                .current
                .version_no
                .checked_add(1)
                .ok_or(ProviderContractError::Overflow)?,
            is_enabled: draft.is_enabled,
            reported_cost_profile: draft.reported_cost_profile,
            base_url: draft.base_url,
            use_proxy: draft.use_proxy,
            chat_completions_enabled: draft.chat_completions_enabled,
            chat_completions_path_override: draft.chat_completions_path_override,
            embeddings_enabled: draft.embeddings_enabled,
            embeddings_path_override: draft.embeddings_path_override,
            rerank_enabled: draft.rerank_enabled,
            rerank_path_override: draft.rerank_path_override,
            created_at: now,
        };
        validate_source_version(self.root.profile_type, &candidate)?;
        if same_source_semantics(&self.current, &candidate) {
            return Ok(SourceMutationPlan::Noop);
        }
        Ok(SourceMutationPlan::AppendVersion {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(ProviderContractError::Overflow)?,
            version: candidate,
        })
    }
}

fn validate_provider_version(
    version: &ProviderVersion,
    sources: &[SourceAggregate],
) -> Result<(), ProviderContractError> {
    validate_positive(version.id)?;
    validate_positive(version.provider_id)?;
    validate_text(&version.name, 120)?;
    if version.created_at < 0 {
        return Err(ProviderContractError::InvalidValue);
    }
    if let Some(default_source_id) = version.default_source_id {
        if !sources.iter().any(|source| {
            source.root.id == default_source_id
                && source.root.provider_id == version.provider_id
                && source.root.deleted_at.is_none()
                && source.current.is_enabled
        }) {
            return Err(ProviderContractError::InvalidDefaultSource);
        }
    }
    Ok(())
}

fn validate_source_version(
    profile: UpstreamProfileType,
    version: &SourceVersion,
) -> Result<(), ProviderContractError> {
    validate_positive(version.id)?;
    validate_positive(version.source_id)?;
    let url = Url::parse(&version.base_url).map_err(|_| ProviderContractError::InvalidValue)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || version.base_url.len() > 4_096
        || version.created_at < 0
    {
        return Err(ProviderContractError::InvalidValue);
    }
    if version.reported_cost_profile == ReportedCostProfile::OpenrouterUsageCostUsd
        && profile != UpstreamProfileType::OpenaiCompatible
    {
        return Err(ProviderContractError::InvalidValue);
    }
    let openai_shape = matches!(
        profile,
        UpstreamProfileType::Openai
            | UpstreamProfileType::OpenaiCompatible
            | UpstreamProfileType::GeminiOpenai
    );
    let operations = [
        (
            version.chat_completions_enabled,
            version.chat_completions_path_override.as_deref(),
        ),
        (
            version.embeddings_enabled,
            version.embeddings_path_override.as_deref(),
        ),
        (
            version.rerank_enabled,
            version.rerank_path_override.as_deref(),
        ),
    ];
    if (openai_shape && operations.iter().any(|(enabled, _)| enabled.is_none()))
        || (!openai_shape
            && operations
                .iter()
                .any(|(enabled, path)| enabled.is_some() || path.is_some()))
        || (!matches!(profile, UpstreamProfileType::OpenaiCompatible)
            && openai_shape
            && (version.rerank_enabled != Some(false) || version.rerank_path_override.is_some()))
        || operations
            .iter()
            .any(|(_, path)| validate_operation_path(*path).is_err())
    {
        return Err(ProviderContractError::InvalidValue);
    }
    Ok(())
}

fn validate_operation_path(path: Option<&str>) -> Result<(), ProviderContractError> {
    let Some(path) = path else { return Ok(()) };
    if path.trim().is_empty()
        || path.trim() != path
        || path.len() > 2_048
        || path.starts_with('/')
        || path.contains("://")
        || path.contains('?')
        || path.contains('#')
        || path.contains('\\')
        || path.split('/').any(|segment| matches!(segment, "." | ".."))
        || path.chars().any(char::is_control)
    {
        Err(ProviderContractError::InvalidValue)
    } else {
        Ok(())
    }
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
    left.name == right.name
        && left.is_enabled == right.is_enabled
        && left.credential_selection_mode == right.credential_selection_mode
        && left.default_source_id == right.default_source_id
}

fn same_source_semantics(left: &SourceVersion, right: &SourceVersion) -> bool {
    left.is_enabled == right.is_enabled
        && left.reported_cost_profile == right.reported_cost_profile
        && left.base_url == right.base_url
        && left.use_proxy == right.use_proxy
        && left.chat_completions_enabled == right.chat_completions_enabled
        && left.chat_completions_path_override == right.chat_completions_path_override
        && left.embeddings_enabled == right.embeddings_enabled
        && left.embeddings_path_override == right.embeddings_path_override
        && left.rerank_enabled == right.rerank_enabled
        && left.rerank_path_override == right.rerank_path_override
}

pub const fn wire_family(profile: UpstreamProfileType) -> UpstreamWireFamily {
    match profile {
        UpstreamProfileType::Openai
        | UpstreamProfileType::OpenaiCompatible
        | UpstreamProfileType::GeminiOpenai => UpstreamWireFamily::Openai,
        UpstreamProfileType::Responses => UpstreamWireFamily::Responses,
        UpstreamProfileType::Anthropic => UpstreamWireFamily::Anthropic,
        UpstreamProfileType::Gemini | UpstreamProfileType::Vertex => UpstreamWireFamily::Gemini,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderCredentialIdentity {
    pub id: i64,
    pub provider_id: i64,
    pub secret_hmac: Option<String>,
    pub description: Option<String>,
    pub is_enabled: bool,
    pub deleted_at: Option<i64>,
    pub updated_at: i64,
}

impl ProviderCredentialIdentity {
    pub fn validate_rewrap(&self, candidate_hmac: &str) -> Result<(), ProviderContractError> {
        if self.deleted_at.is_some() || self.secret_hmac.as_deref() != Some(candidate_hmac) {
            Err(ProviderContractError::CredentialSecretReplacement)
        } else {
            Ok(())
        }
    }

    pub fn plan_metadata_update(
        &self,
        description: Option<String>,
        is_enabled: bool,
        now: i64,
    ) -> Result<Option<Self>, ProviderContractError> {
        if self.deleted_at.is_some() || now < self.updated_at {
            return Err(ProviderContractError::InvalidCredentialLifecycle);
        }
        if description
            .as_ref()
            .is_some_and(|value| value.chars().count() > 500 || value.chars().any(char::is_control))
        {
            return Err(ProviderContractError::InvalidValue);
        }
        if self.description == description && self.is_enabled == is_enabled {
            return Ok(None);
        }
        let mut next = self.clone();
        next.description = description;
        next.is_enabled = is_enabled;
        next.updated_at = now;
        Ok(Some(next))
    }

    pub fn plan_delete(&self, now: i64) -> Result<Self, ProviderContractError> {
        if self.deleted_at.is_some() || now < self.updated_at {
            return Err(ProviderContractError::InvalidCredentialLifecycle);
        }
        let mut deleted = self.clone();
        deleted.secret_hmac = None;
        deleted.is_enabled = false;
        deleted.deleted_at = Some(now);
        deleted.updated_at = now;
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: i64, profile: UpstreamProfileType) -> SourceAggregate {
        SourceAggregate {
            root: SourceRoot {
                id,
                provider_id: 1,
                current_version_id: id + 100,
                wire_family: wire_family(profile),
                profile_type: profile,
                revision: 0,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: SourceVersion {
                id: id + 100,
                source_id: id,
                version_no: 1,
                is_enabled: true,
                reported_cost_profile: ReportedCostProfile::None,
                base_url: "https://example.test/v1".to_string(),
                use_proxy: false,
                chat_completions_enabled: Some(true),
                chat_completions_path_override: None,
                embeddings_enabled: Some(true),
                embeddings_path_override: None,
                rerank_enabled: Some(matches!(profile, UpstreamProfileType::OpenaiCompatible)),
                rerank_path_override: None,
                created_at: 1,
            },
        }
    }

    fn provider() -> ProviderCatalogAggregate {
        let source = source(10, UpstreamProfileType::OpenaiCompatible);
        ProviderCatalogAggregate {
            root: ProviderRoot {
                id: 1,
                current_version_id: 101,
                provider_key: "stable-key".to_string(),
                current_name: "Provider".to_string(),
                balance_query_config: None,
                revision: 0,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: ProviderVersion {
                id: 101,
                provider_id: 1,
                version_no: 1,
                name: "Provider".to_string(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                default_source_id: Some(10),
                created_at: 1,
            },
            sources: vec![source],
        }
    }

    fn balance_config() -> ProviderBalanceQueryConfig {
        ProviderBalanceQueryConfig {
            url: "https://balance.example.test/v1?scope=all".to_string(),
            auth_type: crate::provider::balance::ProviderBalanceAuthType::BearerApiKey,
            currency: crate::cost::rate_card::CurrencyCode::parse("USD").unwrap(),
            use_proxy: false,
            expression: "num(\"/balance\")".to_string(),
        }
    }

    #[test]
    fn provider_update_is_cas_versioned_and_noop_aware() {
        let aggregate = provider();
        let same = ProviderVersionDraft {
            name: "Provider".to_string(),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            default_source_id: Some(10),
        };
        assert_eq!(
            aggregate.plan_update(0, 102, 2, same.clone()).unwrap(),
            ProviderMutationPlan::Noop
        );
        assert_eq!(
            aggregate.plan_update(1, 102, 2, same),
            Err(ProviderContractError::RevisionConflict)
        );
        let changed = aggregate
            .plan_update(
                0,
                102,
                2,
                ProviderVersionDraft {
                    name: "Renamed".to_string(),
                    is_enabled: true,
                    credential_selection_mode: ProviderApiKeyMode::Random,
                    default_source_id: Some(10),
                },
            )
            .unwrap();
        assert!(matches!(
            changed,
            ProviderMutationPlan::AppendVersion {
                new_revision: 1,
                version: ProviderVersion { version_no: 2, .. },
                ..
            }
        ));
        assert_eq!(aggregate.root.provider_key, "stable-key");
    }

    #[test]
    fn current_balance_config_updates_root_without_fabricating_history() {
        let aggregate = provider();
        let version_draft = ProviderVersionDraft {
            name: aggregate.current.name.clone(),
            is_enabled: aggregate.current.is_enabled,
            credential_selection_mode: aggregate.current.credential_selection_mode.clone(),
            default_source_id: aggregate.current.default_source_id,
        };
        let config = balance_config();
        assert_eq!(
            aggregate
                .plan_current_update(0, 102, 2, version_draft.clone(), Some(config.clone()))
                .unwrap(),
            ProviderCurrentMutationPlan::UpdateRoot {
                expected_revision: 0,
                new_revision: 1,
                balance_query_config: Some(config.clone()),
            }
        );

        let mut configured = aggregate.clone();
        configured.root.balance_query_config = Some(config.clone());
        configured.root.revision = 1;
        configured.root.updated_at = 2;
        assert_eq!(
            configured
                .plan_current_update(1, 103, 3, version_draft.clone(), Some(config.clone()))
                .unwrap(),
            ProviderCurrentMutationPlan::Noop
        );
        assert!(matches!(
            configured
                .plan_current_update(
                    1,
                    103,
                    3,
                    ProviderVersionDraft {
                        name: "Renamed".to_string(),
                        ..version_draft
                    },
                    None,
                )
                .unwrap(),
            ProviderCurrentMutationPlan::AppendVersion {
                new_revision: 2,
                version: ProviderVersion { version_no: 2, .. },
                balance_query_config: None,
                ..
            }
        ));
    }

    #[test]
    fn source_identity_is_fixed_and_execution_changes_append_versions() {
        let aggregate = source(10, UpstreamProfileType::OpenaiCompatible);
        let mut draft = SourceVersionDraft {
            is_enabled: aggregate.current.is_enabled,
            reported_cost_profile: aggregate.current.reported_cost_profile.clone(),
            base_url: aggregate.current.base_url.clone(),
            use_proxy: aggregate.current.use_proxy,
            chat_completions_enabled: aggregate.current.chat_completions_enabled,
            chat_completions_path_override: None,
            embeddings_enabled: aggregate.current.embeddings_enabled,
            embeddings_path_override: None,
            rerank_enabled: aggregate.current.rerank_enabled,
            rerank_path_override: None,
        };
        assert_eq!(
            aggregate.plan_update(0, 111, 2, draft.clone()).unwrap(),
            SourceMutationPlan::Noop
        );
        draft.use_proxy = true;
        assert!(matches!(
            aggregate.plan_update(0, 111, 2, draft).unwrap(),
            SourceMutationPlan::AppendVersion {
                new_revision: 1,
                version: SourceVersion { version_no: 2, .. },
                ..
            }
        ));
        assert_eq!(
            aggregate.root.profile_type,
            UpstreamProfileType::OpenaiCompatible
        );
    }

    #[test]
    fn provider_rejects_cross_owner_default_and_duplicate_live_family() {
        let mut aggregate = provider();
        aggregate.current.default_source_id = Some(999);
        assert_eq!(
            aggregate.validate(),
            Err(ProviderContractError::InvalidDefaultSource)
        );

        let mut aggregate = provider();
        aggregate.sources[0].current.is_enabled = false;
        assert_eq!(
            aggregate.validate(),
            Err(ProviderContractError::InvalidDefaultSource)
        );

        let mut aggregate = provider();
        aggregate
            .sources
            .push(source(11, UpstreamProfileType::Openai));
        assert_eq!(
            aggregate.validate(),
            Err(ProviderContractError::DuplicateWireFamily)
        );
    }

    #[test]
    fn credential_rewrap_preserves_identity_and_delete_clears_it() {
        let credential = ProviderCredentialIdentity {
            id: 7,
            provider_id: 1,
            secret_hmac: Some("identity-a".to_string()),
            description: Some("primary".to_string()),
            is_enabled: true,
            deleted_at: None,
            updated_at: 1,
        };
        assert!(credential.validate_rewrap("identity-a").is_ok());
        assert_eq!(
            credential.validate_rewrap("identity-b"),
            Err(ProviderContractError::CredentialSecretReplacement)
        );
        assert!(
            credential
                .plan_metadata_update(Some("primary".into()), true, 2)
                .unwrap()
                .is_none()
        );
        let renamed = credential
            .plan_metadata_update(Some("rotated label".into()), true, 2)
            .unwrap()
            .unwrap();
        assert_eq!(renamed.secret_hmac.as_deref(), Some("identity-a"));
        let deleted = renamed.plan_delete(3).unwrap();
        assert_eq!(deleted.secret_hmac, None);
        assert!(!deleted.is_enabled);
        assert_eq!(deleted.deleted_at, Some(3));
    }
}
