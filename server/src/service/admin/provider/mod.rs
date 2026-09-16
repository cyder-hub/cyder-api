use std::collections::HashMap;
use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::service::admin::fx_rate::FxRateAdminService;
use crate::service::admin::model::{
    ModelAdminError, ModelAdminService, ModelBillingReadiness, ModelDetail, ModelRateCardSummary,
    ModelSourceConfigSummary, ModelSourceSnapshotOwner, load_cache_model_snapshots,
    load_model_source_config_summaries, project_model_billing_readiness,
};
use crate::service::cache::types::{CacheModel, CacheProvider};
use crate::service::provider_http::{normalize_operation_path, normalize_source_base_url};
use crate::service::secret_encryption::{
    EncryptedSecret, SecretDomain, SecretEncryptionService, SensitiveSecret,
};
use crate::service::source_selector::{select_source, select_source_with_sources};
use crate::service::vertex::invalidate_vertex_token;
use cyder_database::error::PersistenceError;
use cyder_database::model_source_binding::{
    ModelSourceBindingRepository, ModelSourceConfigMutationError,
};
use cyder_database::provider::{
    BootstrapProviderInput, BootstrapProviderResult, NewProviderApiKey, ProviderApiKeyRepository,
    ProviderVersionedRepository, ProviderVersionedRepositoryError, SourceCreationError,
    SourceDeletionError, UpdateProviderApiKeyMetadata,
};
use cyder_database::provider::{NewUpstreamSource, UpdateUpstreamSourceData};
use cyder_database::request_patch::{RequestPatchVariantAggregate, RequestPatchVariantRepository};
use cyder_domain::enums::{
    BillingMode, ModelKind, ProviderApiKeyMode, ReportedCostProfile, UpstreamProfileType,
};
use cyder_domain::logical_model::{LogicalPublicNameImpactFingerprint, LogicalPublicNameImpactV1};
use cyder_domain::model::Model;
use cyder_domain::provider::balance::ProviderBalanceQueryConfig;
use cyder_domain::provider::{
    ProviderAggregate, ProviderCatalogAggregate, ProviderCredentialSummary, ProviderRoot,
    ProviderSummaryItem, ProviderVersion, ProviderVersionDraft, SourceAggregate, SourceRoot,
    SourceVersion, SourceVersionDraft, UpstreamSource, wire_family,
};

use super::event::{AdminMutationEvent, AdminMutationEventField};
use super::mutation::{
    AdminCatalogInvalidation, AdminCatalogWriteError, AdminModelCacheName,
    AdminModelsCatalogWriter, AdminMutationEffect, AdminMutationRunner,
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProviderAdminCommitReceipt {
    pub resource_kind: &'static str,
    pub resource_id: i64,
    pub revision: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderAdminError {
    #[error("Provider persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    SourceCreation(#[from] SourceCreationError),
    #[error(transparent)]
    SourceDeletion(#[from] SourceDeletionError),
    #[error("Provider {provider_id} owns Models referenced by active Logical Models")]
    LogicalModelReferences {
        provider_id: i64,
        references: Vec<cyder_database::provider::LogicalModelTargetReference>,
    },
    #[error("Provider input is invalid")]
    InvalidInput(Option<String>),
    #[error("Provider revision is stale")]
    RevisionConflict {
        provider_id: i64,
        expected_revision: i64,
    },
    #[error("Provider resource was not found")]
    NotFound(Option<String>),
    #[error("Provider API key secret is unavailable")]
    CredentialUnavailable,
    #[error("Provider runtime refresh failed")]
    RuntimeRefreshFailed,
    #[error("Provider mutation committed but Models Catalog synchronization failed")]
    RuntimeSync { receipt: ProviderAdminCommitReceipt },
    #[error("Provider administration invariant failed")]
    Invariant(Option<String>),
}

impl From<ModelAdminError> for ProviderAdminError {
    fn from(error: ModelAdminError) -> Self {
        match error {
            ModelAdminError::Persistence(error) => Self::Persistence(error),
            ModelAdminError::SourceConfigMutation(error) => match error {
                ModelSourceConfigMutationError::Persistence(error) => Self::Persistence(error),
                other => Self::Invariant(Some(other.to_string())),
            },
            ModelAdminError::LogicalModelReferences {
                model_id,
                logical_model_ids,
            } => Self::Invariant(Some(format!(
                "Model {model_id} is referenced by active Logical Models {logical_model_ids:?}"
            ))),
            ModelAdminError::Invariant(message) => Self::Invariant(message),
            ModelAdminError::RuntimeSync { receipt } => Self::RuntimeSync {
                receipt: ProviderAdminCommitReceipt {
                    resource_kind: receipt.resource_kind,
                    resource_id: receipt.resource_id,
                    revision: receipt.revision,
                },
            },
            ModelAdminError::Internal => {
                Self::Invariant(Some("Model administration task failed".to_string()))
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProviderUpsertInput {
    pub name: String,
    pub key: String,
    pub is_enabled: Option<bool>,
    pub initial_source: Option<UpstreamSourceCreateInput>,
    pub provider_api_key_mode: Option<ProviderApiKeyMode>,
}

#[derive(Debug, Clone)]
pub struct ProviderUpdateInput {
    pub expected_revision: i64,
    pub name: String,
    pub is_enabled: Option<bool>,
    pub provider_api_key_mode: Option<ProviderApiKeyMode>,
    pub default_source_id: Option<Option<i64>>,
    pub balance_query_config: Option<Option<ProviderBalanceQueryConfig>>,
}

#[derive(Debug, Clone)]
pub struct UpstreamSourceCreateInput {
    pub profile_type: UpstreamProfileType,
    pub reported_cost_profile: ReportedCostProfile,
    pub base_url: Option<String>,
    pub use_proxy: bool,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<String>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<String>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<String>,
    pub is_enabled: bool,
    pub is_default: bool,
}

#[derive(Debug, Clone)]
pub struct UpstreamSourceUpdateInput {
    pub expected_revision: i64,
    pub reported_cost_profile: Option<ReportedCostProfile>,
    pub base_url: Option<Option<String>>,
    pub use_proxy: Option<bool>,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<Option<String>>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<Option<String>>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<Option<String>>,
    pub is_enabled: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SourceImpactAction {
    Disable,
    Delete,
    SetDefault,
    UnsetDefault,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceImpactProtocolSummary {
    pub downstream_protocol: cyder_domain::enums::DownstreamProtocol,
    pub selection_changed_count: usize,
    pub would_become_unselectable_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceImpactReport {
    pub action: SourceImpactAction,
    pub provider_id: i64,
    pub source_id: i64,
    pub inherit_all_model_count: usize,
    pub explicit_binding_model_count: usize,
    pub explicit_default_model_count: usize,
    pub source_variant_count: usize,
    pub model_variant_count: usize,
    pub request_patch_rule_count: usize,
    pub protocols: Vec<SourceImpactProtocolSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_name_impact: Option<LogicalPublicNameImpactV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_fingerprint: Option<LogicalPublicNameImpactFingerprint>,
}

fn remove_simulated_source_bindings(snapshots: &mut HashMap<i64, CacheModel>, source_id: i64) {
    for snapshot in snapshots.values_mut() {
        snapshot
            .source_bindings
            .retain(|binding| binding.source_id != source_id);
    }
}

#[derive(Clone)]
pub struct CreateProviderCredentialInput {
    pub api_key: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpdateProviderCredentialInput {
    pub description: Option<String>,
    pub is_enabled: bool,
}

#[derive(Serialize)]
pub struct ProviderCredentialReveal {
    #[serde(flatten)]
    pub summary: ProviderCredentialSummary,
    pub api_key: String,
}

#[derive(Clone)]
pub struct BootstrapProviderCommand {
    pub provider_id: i64,
    pub provider_key: String,
    pub name: String,
    pub source: UpstreamSourceCreateInput,
    pub provider_api_key_mode: ProviderApiKeyMode,
    pub api_key: String,
    pub api_key_description: Option<String>,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
}

#[derive(Debug, Clone)]
struct NormalizedSourceOperations {
    chat_completions_enabled: Option<bool>,
    chat_completions_path_override: Option<String>,
    embeddings_enabled: Option<bool>,
    embeddings_path_override: Option<String>,
    rerank_enabled: Option<bool>,
    rerank_path_override: Option<String>,
}

fn normalize_path_override(value: Option<String>) -> Result<Option<String>, ProviderAdminError> {
    value
        .map(|value| {
            normalize_operation_path(&value).map_err(|error| {
                ProviderAdminError::InvalidInput(Some(format!("upstream operation path {error}")))
            })
        })
        .transpose()
}

fn reject_native_operation_fields(
    chat_completions_enabled: Option<bool>,
    chat_completions_path_override: &Option<String>,
    embeddings_enabled: Option<bool>,
    embeddings_path_override: &Option<String>,
    rerank_enabled: Option<bool>,
    rerank_path_override: &Option<String>,
) -> Result<(), ProviderAdminError> {
    if chat_completions_enabled.is_some()
        || chat_completions_path_override.is_some()
        || embeddings_enabled.is_some()
        || embeddings_path_override.is_some()
        || rerank_enabled.is_some()
        || rerank_path_override.is_some()
    {
        return Err(ProviderAdminError::InvalidInput(Some(
            "native upstream Profiles must not define OpenAI operation fields".to_string(),
        )));
    }
    Ok(())
}

fn normalize_source_operations(
    input: &UpstreamSourceCreateInput,
) -> Result<NormalizedSourceOperations, ProviderAdminError> {
    let chat_path = normalize_path_override(input.chat_completions_path_override.clone())?;
    let embeddings_path = normalize_path_override(input.embeddings_path_override.clone())?;
    let rerank_path = normalize_path_override(input.rerank_path_override.clone())?;

    match input.profile_type {
        UpstreamProfileType::Openai => {
            if input.rerank_enabled.is_some() || rerank_path.is_some() {
                return Err(ProviderAdminError::InvalidInput(Some(
                    "OPENAI does not support the Rerank operation".to_string(),
                )));
            }
            Ok(NormalizedSourceOperations {
                chat_completions_enabled: Some(input.chat_completions_enabled.unwrap_or(true)),
                chat_completions_path_override: chat_path,
                embeddings_enabled: Some(input.embeddings_enabled.unwrap_or(true)),
                embeddings_path_override: embeddings_path,
                rerank_enabled: Some(false),
                rerank_path_override: None,
            })
        }
        UpstreamProfileType::OpenaiCompatible => Ok(NormalizedSourceOperations {
            chat_completions_enabled: Some(input.chat_completions_enabled.unwrap_or(true)),
            chat_completions_path_override: chat_path,
            embeddings_enabled: Some(input.embeddings_enabled.unwrap_or(false)),
            embeddings_path_override: embeddings_path,
            rerank_enabled: Some(input.rerank_enabled.unwrap_or(false)),
            rerank_path_override: rerank_path,
        }),
        UpstreamProfileType::GeminiOpenai => {
            if input.rerank_enabled.is_some() || rerank_path.is_some() {
                return Err(ProviderAdminError::InvalidInput(Some(
                    "GEMINI_OPENAI does not support the Rerank operation".to_string(),
                )));
            }
            Ok(NormalizedSourceOperations {
                chat_completions_enabled: Some(input.chat_completions_enabled.unwrap_or(true)),
                chat_completions_path_override: chat_path,
                embeddings_enabled: Some(input.embeddings_enabled.unwrap_or(true)),
                embeddings_path_override: embeddings_path,
                rerank_enabled: Some(false),
                rerank_path_override: None,
            })
        }
        _ => {
            reject_native_operation_fields(
                input.chat_completions_enabled,
                &chat_path,
                input.embeddings_enabled,
                &embeddings_path,
                input.rerank_enabled,
                &rerank_path,
            )?;
            Ok(NormalizedSourceOperations {
                chat_completions_enabled: None,
                chat_completions_path_override: None,
                embeddings_enabled: None,
                embeddings_path_override: None,
                rerank_enabled: None,
                rerank_path_override: None,
            })
        }
    }
}

fn validate_reported_cost_profile(
    profile_type: UpstreamProfileType,
    reported_cost_profile: ReportedCostProfile,
) -> Result<(), ProviderAdminError> {
    if reported_cost_profile.is_valid_for(profile_type) {
        Ok(())
    } else {
        Err(ProviderAdminError::InvalidInput(Some(
            "OPENROUTER_USAGE_COST_USD requires an OPENAI_COMPATIBLE upstream Source".to_string(),
        )))
    }
}

fn new_upstream_source(
    provider_id: i64,
    input: UpstreamSourceCreateInput,
    now: i64,
) -> Result<NewUpstreamSource, ProviderAdminError> {
    validate_reported_cost_profile(input.profile_type, input.reported_cost_profile)?;
    let base_url = normalize_source_base_url(&input.profile_type, input.base_url.as_deref())
        .map_err(|error| {
            ProviderAdminError::InvalidInput(Some(format!("upstream source base URL {error}")))
        })?;
    let operations = normalize_source_operations(&input)?;
    if input.is_default && !input.is_enabled {
        return Err(ProviderAdminError::InvalidInput(Some(
            "a default upstream source must be enabled".to_string(),
        )));
    }

    Ok(NewUpstreamSource {
        id: crate::service::id_generator::generate_id(),
        provider_id,
        profile_type: input.profile_type,
        reported_cost_profile: input.reported_cost_profile,
        base_url,
        use_proxy: input.use_proxy,
        chat_completions_enabled: operations.chat_completions_enabled,
        chat_completions_path_override: operations.chat_completions_path_override,
        embeddings_enabled: operations.embeddings_enabled,
        embeddings_path_override: operations.embeddings_path_override,
        rerank_enabled: operations.rerank_enabled,
        rerank_path_override: operations.rerank_path_override,
        is_enabled: input.is_enabled,
        is_default: input.is_default,
        created_at: now,
        updated_at: now,
    })
}

fn normalize_source_update(
    before: &UpstreamSource,
    input: UpstreamSourceUpdateInput,
) -> Result<UpdateUpstreamSourceData, ProviderAdminError> {
    if matches!(
        before.profile_type,
        UpstreamProfileType::Openai | UpstreamProfileType::GeminiOpenai
    ) && (input.rerank_enabled.is_some() || input.rerank_path_override.is_some())
    {
        return Err(ProviderAdminError::InvalidInput(Some(format!(
            "{:?} does not support the Rerank operation",
            before.profile_type
        ))));
    }

    let merged = UpstreamSourceCreateInput {
        profile_type: before.profile_type,
        reported_cost_profile: input
            .reported_cost_profile
            .unwrap_or(before.reported_cost_profile),
        base_url: None,
        use_proxy: input.use_proxy.unwrap_or(before.use_proxy),
        chat_completions_enabled: input
            .chat_completions_enabled
            .or(before.chat_completions_enabled),
        chat_completions_path_override: input
            .chat_completions_path_override
            .clone()
            .unwrap_or_else(|| before.chat_completions_path_override.clone()),
        embeddings_enabled: input.embeddings_enabled.or(before.embeddings_enabled),
        embeddings_path_override: input
            .embeddings_path_override
            .clone()
            .unwrap_or_else(|| before.embeddings_path_override.clone()),
        rerank_enabled: if matches!(
            before.profile_type,
            UpstreamProfileType::Openai | UpstreamProfileType::GeminiOpenai
        ) {
            None
        } else {
            input.rerank_enabled.or(before.rerank_enabled)
        },
        rerank_path_override: if matches!(
            before.profile_type,
            UpstreamProfileType::Openai | UpstreamProfileType::GeminiOpenai
        ) {
            None
        } else {
            input
                .rerank_path_override
                .clone()
                .unwrap_or_else(|| before.rerank_path_override.clone())
        },
        is_enabled: input.is_enabled.unwrap_or(before.is_enabled),
        is_default: before.is_default,
    };
    validate_reported_cost_profile(merged.profile_type, merged.reported_cost_profile)?;
    let operations = normalize_source_operations(&merged)?;
    let base_url = input
        .base_url
        .map(|value| {
            normalize_source_base_url(&before.profile_type, value.as_deref()).map_err(|error| {
                ProviderAdminError::InvalidInput(Some(format!("upstream source base URL {error}")))
            })
        })
        .transpose()?;

    Ok(UpdateUpstreamSourceData {
        reported_cost_profile: input.reported_cost_profile,
        base_url,
        use_proxy: input.use_proxy,
        chat_completions_enabled: input
            .chat_completions_enabled
            .map(|_| operations.chat_completions_enabled)
            .flatten(),
        chat_completions_path_override: input
            .chat_completions_path_override
            .map(|_| operations.chat_completions_path_override),
        embeddings_enabled: input
            .embeddings_enabled
            .map(|_| operations.embeddings_enabled)
            .flatten(),
        embeddings_path_override: input
            .embeddings_path_override
            .map(|_| operations.embeddings_path_override),
        rerank_enabled: input
            .rerank_enabled
            .map(|_| operations.rerank_enabled)
            .flatten(),
        rerank_path_override: input
            .rerank_path_override
            .map(|_| operations.rerank_path_override),
        is_enabled: input.is_enabled,
        is_default: None,
        updated_at: Utc::now().timestamp_millis(),
    })
}

pub struct ProviderAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
    secret_encryption: Arc<SecretEncryptionService>,
}

mod query;

pub use query::{
    PrepareProviderCheckInput, ProviderAdminDetail, ProviderCheckContext, ProviderCheckDraftModel,
    ProviderModelAdminDetail,
};

impl ProviderAdminService {
    pub(crate) fn new(
        mutation_runner: Arc<AdminMutationRunner>,
        secret_encryption: Arc<SecretEncryptionService>,
    ) -> Self {
        Self {
            mutation_runner,
            secret_encryption,
        }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn create_provider(
        &self,
        input: ProviderUpsertInput,
    ) -> Result<ProviderAggregate, ProviderAdminError> {
        let current_time = Utc::now().timestamp_millis();
        let provider_id = crate::service::id_generator::generate_id();
        let provider_version_id = crate::service::id_generator::generate_id();
        let source = input
            .initial_source
            .map(|source| new_upstream_source(provider_id, source, current_time))
            .transpose()?;
        let default_source_id = source
            .as_ref()
            .filter(|source| source.is_default)
            .map(|source| source.id);
        let sources = source
            .map(|source| {
                let source_version_id = crate::service::id_generator::generate_id();
                SourceAggregate {
                    root: SourceRoot {
                        id: source.id,
                        provider_id,
                        current_version_id: source_version_id,
                        wire_family: wire_family(source.profile_type),
                        profile_type: source.profile_type,
                        revision: 0,
                        deleted_at: None,
                        created_at: current_time,
                        updated_at: current_time,
                    },
                    current: SourceVersion {
                        id: source_version_id,
                        source_id: source.id,
                        version_no: 1,
                        is_enabled: source.is_enabled,
                        reported_cost_profile: source.reported_cost_profile,
                        base_url: source.base_url,
                        use_proxy: source.use_proxy,
                        chat_completions_enabled: source.chat_completions_enabled,
                        chat_completions_path_override: source.chat_completions_path_override,
                        embeddings_enabled: source.embeddings_enabled,
                        embeddings_path_override: source.embeddings_path_override,
                        rerank_enabled: source.rerank_enabled,
                        rerank_path_override: source.rerank_path_override,
                        created_at: current_time,
                    },
                }
            })
            .into_iter()
            .collect();
        let aggregate = ProviderCatalogAggregate {
            root: ProviderRoot {
                id: provider_id,
                current_version_id: provider_version_id,
                provider_key: input.key,
                current_name: input.name.clone(),
                balance_query_config: None,
                revision: 0,
                deleted_at: None,
                created_at: current_time,
                updated_at: current_time,
            },
            current: ProviderVersion {
                id: provider_version_id,
                provider_id,
                version_no: 1,
                name: input.name,
                is_enabled: input.is_enabled.unwrap_or(true),
                credential_selection_mode: input
                    .provider_api_key_mode
                    .unwrap_or(ProviderApiKeyMode::Queue),
                default_source_id,
                created_at: current_time,
            },
            sources,
        };
        let database = self.mutation_runner.database();
        let created_provider = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Provider { provider_id },
                async move {
                    ProviderVersionedRepository::create(&database, aggregate)
                        .await
                        .map_err(map_versioned_provider_error)?;
                    ProviderVersionedRepository::get(&database, provider_id)
                        .await
                        .map(project_provider_catalog)
                        .map_err(map_versioned_provider_error)
                },
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "provider",
                        provider_id,
                        None,
                    )
                },
            )
            .await?;

        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: created_provider.id,
                key: Some(created_provider.provider_key.clone()),
            }),
            AdminMutationEffect::event(provider_mutation_event("create", &created_provider)),
        ])
        .await;

        Ok(created_provider)
    }

    pub async fn update_provider(
        &self,
        id: i64,
        input: ProviderUpdateInput,
    ) -> Result<ProviderAggregate, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let expected_revision = input.expected_revision;
        let updated_provider = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Provider { provider_id: id },
                async move {
                    let before = ProviderVersionedRepository::get(&database, id)
                        .await
                        .map_err(map_versioned_provider_error)?;
                    let balance_query_config = input
                        .balance_query_config
                        .unwrap_or_else(|| before.root.balance_query_config.clone());
                    if let Some(config) = &balance_query_config {
                        config.validate().map_err(|error| {
                            ProviderAdminError::InvalidInput(Some(error.to_string()))
                        })?;
                    }
                    ProviderVersionedRepository::update_provider(
                        &database,
                        id,
                        expected_revision,
                        crate::service::id_generator::generate_id(),
                        Utc::now().timestamp_millis(),
                        ProviderVersionDraft {
                            name: input.name,
                            is_enabled: input.is_enabled.unwrap_or(before.current.is_enabled),
                            credential_selection_mode: input
                                .provider_api_key_mode
                                .unwrap_or(before.current.credential_selection_mode),
                            default_source_id: input
                                .default_source_id
                                .unwrap_or(before.current.default_source_id),
                        },
                        balance_query_config,
                    )
                    .await
                    .map_err(|error| map_provider_update_error(error, id, expected_revision))?;
                    ProviderVersionedRepository::get(&database, id)
                        .await
                        .map(project_provider_catalog)
                        .map_err(map_versioned_provider_error)
                },
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "provider", id, None,
                    )
                },
            )
            .await?;

        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: updated_provider.id,
                key: Some(updated_provider.provider_key.clone()),
            }),
            AdminMutationEffect::event(provider_mutation_event("update", &updated_provider)),
        ])
        .await;

        Ok(updated_provider)
    }

    pub async fn create_source(
        &self,
        provider_id: i64,
        input: UpstreamSourceCreateInput,
    ) -> Result<UpstreamSource, ProviderAdminError> {
        if input.is_default {
            return Err(ProviderAdminError::InvalidInput(Some(
                "create the Source first, then update Provider default_source_id with CAS"
                    .to_string(),
            )));
        }
        let now = Utc::now().timestamp_millis();
        let new_source = new_upstream_source(provider_id, input, now)?;
        let new_source_id = new_source.id;
        let source_version_id = crate::service::id_generator::generate_id();
        let source_aggregate = SourceAggregate {
            root: SourceRoot {
                id: new_source_id,
                provider_id,
                current_version_id: source_version_id,
                wire_family: wire_family(new_source.profile_type),
                profile_type: new_source.profile_type,
                revision: 0,
                deleted_at: None,
                created_at: now,
                updated_at: now,
            },
            current: SourceVersion {
                id: source_version_id,
                source_id: new_source_id,
                version_no: 1,
                is_enabled: new_source.is_enabled,
                reported_cost_profile: new_source.reported_cost_profile,
                base_url: new_source.base_url,
                use_proxy: new_source.use_proxy,
                chat_completions_enabled: new_source.chat_completions_enabled,
                chat_completions_path_override: new_source.chat_completions_path_override,
                embeddings_enabled: new_source.embeddings_enabled,
                embeddings_path_override: new_source.embeddings_path_override,
                rerank_enabled: new_source.rerank_enabled,
                rerank_path_override: new_source.rerank_path_override,
                created_at: now,
            },
        };
        let database = self.mutation_runner.database();
        let source = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Source { provider_id },
                async move {
                    ProviderVersionedRepository::create_source(&database, source_aggregate)
                        .await
                        .map_err(map_versioned_provider_error)?;
                    ProviderVersionedRepository::get(&database, provider_id)
                        .await
                        .map_err(map_versioned_provider_error)
                        .and_then(|aggregate| {
                            project_provider_catalog(aggregate)
                                .upstream_sources
                                .into_iter()
                                .find(|source| source.id == new_source_id)
                                .ok_or_else(|| {
                                    ProviderAdminError::NotFound(Some(
                                        "created Source was not visible after commit".to_string(),
                                    ))
                                })
                        })
                },
                |_| true,
                |source| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "upstream_source",
                        source.id,
                        None,
                    )
                },
            )
            .await?;
        self.run_runtime_refresh_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: provider_id,
                key: None,
            }),
            AdminMutationEffect::event(source_mutation_event("create", &source)),
        ])
        .await?;
        Ok(source)
    }

    pub async fn update_source(
        &self,
        provider_id: i64,
        source_id: i64,
        input: UpstreamSourceUpdateInput,
    ) -> Result<UpstreamSource, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let source = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Source { provider_id },
                async move {
                    let aggregate = ProviderVersionedRepository::get(&database, provider_id)
                        .await
                        .map_err(map_versioned_provider_error)?;
                    let before = project_provider_catalog(aggregate)
                        .upstream_sources
                        .into_iter()
                        .find(|source| source.id == source_id)
                        .ok_or_else(|| {
                            ProviderAdminError::NotFound(Some(format!(
                                "Source {source_id} does not belong to Provider {provider_id}"
                            )))
                        })?;
                    if input.is_enabled == Some(true) && !before.is_enabled {
                        RequestPatchVariantRepository::validate_source_reactivation(
                            &database, source_id,
                        )
                        .await?;
                    }
                    let expected_revision = input.expected_revision;
                    let update = normalize_source_update(&before, input)?;
                    ProviderVersionedRepository::update_source(
                        &database,
                        provider_id,
                        source_id,
                        expected_revision,
                        crate::service::id_generator::generate_id(),
                        update.updated_at,
                        SourceVersionDraft {
                            is_enabled: update.is_enabled.unwrap_or(before.is_enabled),
                            reported_cost_profile: update
                                .reported_cost_profile
                                .unwrap_or(before.reported_cost_profile),
                            base_url: update.base_url.unwrap_or(before.base_url),
                            use_proxy: update.use_proxy.unwrap_or(before.use_proxy),
                            chat_completions_enabled: update
                                .chat_completions_enabled
                                .or(before.chat_completions_enabled),
                            chat_completions_path_override: update
                                .chat_completions_path_override
                                .unwrap_or(before.chat_completions_path_override),
                            embeddings_enabled: update
                                .embeddings_enabled
                                .or(before.embeddings_enabled),
                            embeddings_path_override: update
                                .embeddings_path_override
                                .unwrap_or(before.embeddings_path_override),
                            rerank_enabled: update.rerank_enabled.or(before.rerank_enabled),
                            rerank_path_override: update
                                .rerank_path_override
                                .unwrap_or(before.rerank_path_override),
                        },
                    )
                    .await
                    .map_err(map_versioned_provider_error)?;
                    ProviderVersionedRepository::get(&database, provider_id)
                        .await
                        .map_err(map_versioned_provider_error)
                        .and_then(|aggregate| {
                            project_provider_catalog(aggregate)
                                .upstream_sources
                                .into_iter()
                                .find(|source| source.id == source_id)
                                .ok_or_else(|| {
                                    ProviderAdminError::NotFound(Some(format!(
                                        "Source {source_id} disappeared after update"
                                    )))
                                })
                        })
                },
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "upstream_source",
                        source_id,
                        None,
                    )
                },
            )
            .await?;
        let effects = vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: provider_id,
                key: None,
            }),
            AdminMutationEffect::event(source_mutation_event("update", &source)),
        ];
        self.run_runtime_refresh_post_commit(effects).await?;
        Ok(source)
    }

    pub async fn delete_source(
        &self,
        provider_id: i64,
        source_id: i64,
    ) -> Result<(), ProviderAdminError> {
        let database = self.mutation_runner.database();
        let source = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Source { provider_id },
                async move {
                    Ok(cyder_database::provider::UpstreamSourceRepository::delete(
                        &database,
                        source_id,
                        provider_id,
                    )
                    .await?)
                },
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "upstream_source",
                        source_id,
                        None,
                    )
                },
            )
            .await?;
        self.run_runtime_refresh_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: provider_id,
                key: None,
            }),
            AdminMutationEffect::event(source_mutation_event("delete", &source)),
        ])
        .await?;
        Ok(())
    }

    pub async fn apply_source_deletion(
        &self,
        provider_id: i64,
        source_id: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<(), ProviderAdminError> {
        let database = self.mutation_runner.database();
        let source = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Source { provider_id },
                async move {
                    Ok(
                        cyder_database::provider::UpstreamSourceRepository::apply_delete(
                            &database,
                            source_id,
                            provider_id,
                            contract_version,
                            state_fingerprint,
                        )
                        .await?,
                    )
                },
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "upstream_source",
                        source_id,
                        None,
                    )
                },
            )
            .await?;
        self.run_runtime_refresh_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: provider_id,
                key: None,
            }),
            AdminMutationEffect::event(source_mutation_event("delete", &source)),
        ])
        .await?;
        Ok(())
    }

    pub async fn preview_source_impact(
        &self,
        provider_id: i64,
        source_id: i64,
        action: SourceImpactAction,
    ) -> Result<SourceImpactReport, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, provider_id).await?;
        if !provider
            .upstream_sources
            .iter()
            .any(|source| source.id == source_id)
        {
            return Err(ProviderAdminError::NotFound(Some(format!(
                "upstream source {source_id} not found for provider {provider_id}"
            ))));
        }

        let models =
            cyder_database::model::ModelRepository::list_by_provider_id(&database, provider_id)
                .await?;
        let source_variants =
            RequestPatchVariantRepository::list_by_source_ids(&database, &[source_id]).await?;
        let model_variants = RequestPatchVariantRepository::list_by_model_ids(
            &database,
            &models.iter().map(|model| model.id).collect::<Vec<_>>(),
        )
        .await?
        .into_iter()
        .filter(|variant| variant.variant.source_id == source_id)
        .collect::<Vec<_>>();
        let snapshots = load_cache_model_snapshots(&database, &models).await?;
        let provider_catalog = ProviderVersionedRepository::get(&database, provider_id)
            .await
            .map_err(|error| ProviderAdminError::Invariant(Some(error.to_string())))?;
        let cache_provider = CacheProvider::from(&provider_catalog);
        let mut simulated_sources = cache_provider.upstream_sources.clone();
        let mut simulated_snapshots = snapshots.clone();
        match action {
            SourceImpactAction::Disable => {
                let source = simulated_sources
                    .iter_mut()
                    .find(|source| source.id == source_id)
                    .expect("validated source should exist in simulation");
                source.is_enabled = false;
                source.is_default = false;
            }
            SourceImpactAction::Delete => {
                simulated_sources.retain(|source| source.id != source_id);
                remove_simulated_source_bindings(&mut simulated_snapshots, source_id);
            }
            SourceImpactAction::SetDefault => {
                for source in &mut simulated_sources {
                    source.is_default = source.id == source_id;
                    if source.id == source_id {
                        source.is_enabled = true;
                    }
                }
            }
            SourceImpactAction::UnsetDefault => {
                let source = simulated_sources
                    .iter_mut()
                    .find(|source| source.id == source_id)
                    .expect("validated source should exist in simulation");
                source.is_default = false;
            }
        }

        let mut inherit_all_model_count = 0;
        let mut explicit_binding_model_count = 0;
        let mut explicit_default_model_count = 0;
        for model in &models {
            if model.source_selection_mode == "INHERIT_ALL" {
                inherit_all_model_count += 1;
            } else if model.source_selection_mode == "EXPLICIT" {
                explicit_binding_model_count += 1;
                if snapshots.get(&model.id).is_some_and(|snapshot| {
                    snapshot
                        .source_bindings
                        .iter()
                        .any(|binding| binding.is_default)
                }) {
                    explicit_default_model_count += 1;
                }
            }
        }

        let protocols = cyder_domain::enums::DownstreamProtocol::ALL
            .into_iter()
            .map(|downstream_protocol| {
                let mut selection_changed_count = 0;
                let mut would_become_unselectable_count = 0;
                for model in &models {
                    let Some(cache_model) = snapshots.get(&model.id) else {
                        continue;
                    };
                    let before = select_source(&cache_provider, cache_model, downstream_protocol)
                        .ok()
                        .map(|selection| selection.source.id);
                    let after = select_source_with_sources(
                        &cache_provider,
                        simulated_snapshots
                            .get(&model.id)
                            .expect("simulated snapshot should exist for loaded model"),
                        downstream_protocol,
                        &simulated_sources,
                    )
                    .ok()
                    .map(|selection| selection.source.id);
                    if before != after {
                        selection_changed_count += 1;
                    }
                    if before.is_some() && after.is_none() {
                        would_become_unselectable_count += 1;
                    }
                }
                SourceImpactProtocolSummary {
                    downstream_protocol,
                    selection_changed_count,
                    would_become_unselectable_count,
                }
            })
            .collect();

        let deletion_preview = if action == SourceImpactAction::Delete {
            Some(
                cyder_database::provider::UpstreamSourceRepository::preview_delete(
                    &database,
                    source_id,
                    provider_id,
                )
                .await?,
            )
        } else {
            None
        };
        Ok(SourceImpactReport {
            action,
            provider_id,
            source_id,
            inherit_all_model_count,
            explicit_binding_model_count,
            explicit_default_model_count,
            source_variant_count: source_variants.len(),
            model_variant_count: model_variants.len(),
            request_patch_rule_count: source_variants
                .iter()
                .chain(model_variants.iter())
                .map(|variant| variant.rules.len())
                .sum(),
            protocols,
            public_name_impact: deletion_preview
                .as_ref()
                .map(|preview| preview.public_name_impact.clone()),
            state_fingerprint: deletion_preview.map(|preview| preview.state_fingerprint),
        })
    }

    pub async fn create_provider_credential(
        &self,
        provider_id: i64,
        input: CreateProviderCredentialInput,
    ) -> Result<ProviderCredentialSummary, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let _provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, provider_id).await?;
        let current_time = Utc::now().timestamp_millis();
        let key_id = crate::service::id_generator::generate_id();
        let secret = validate_provider_secret(input.api_key)?;
        let (key_prefix, key_last4) = secret_mask_parts(secret.expose());
        let encrypted_secret = self
            .secret_encryption
            .encrypt_current(SecretDomain::ProviderApiKey(key_id), &secret)
            .map_err(|_| ProviderAdminError::CredentialUnavailable)?;
        let secret_hmac = self
            .secret_encryption
            .provider_secret_fingerprint(provider_id, &secret)
            .map_err(|_| ProviderAdminError::CredentialUnavailable)?;
        let new_key_data = NewProviderApiKey {
            id: key_id,
            provider_id,
            description: input.description,
            key_prefix,
            key_last4,
            encrypted_secret: encrypted_secret.to_stored_envelope(),
            secret_hmac: secret_hmac.as_str().to_string(),
            is_enabled: true,
            created_at: current_time,
            updated_at: current_time,
        };
        let created_key = ProviderApiKeyRepository::insert(&database, &new_key_data).await?;

        self.run_provider_key_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
                provider_id,
            }),
            AdminMutationEffect::event(provider_credential_mutation_event("create", &created_key)),
        ])
        .await?;

        Ok(created_key)
    }

    pub async fn update_provider_credential(
        &self,
        provider_id: i64,
        key_id: i64,
        input: UpdateProviderCredentialInput,
    ) -> Result<ProviderCredentialSummary, ProviderAdminError> {
        let key_to_update = self
            .validate_provider_key_membership(provider_id, key_id)
            .await?;
        let update_data = UpdateProviderApiKeyMetadata {
            description: input.description,
            is_enabled: input.is_enabled,
        };
        let database = self.mutation_runner.database();
        let updated_key =
            ProviderApiKeyRepository::update_metadata(&database, provider_id, key_id, &update_data)
                .await?;

        invalidate_vertex_token(key_id);
        self.run_provider_key_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
                provider_id,
            }),
            AdminMutationEffect::event(provider_credential_mutation_event("update", &updated_key)),
        ])
        .await?;

        // Keep the fetched row in scope so membership validation remains explicit.
        let _ = key_to_update;

        Ok(updated_key)
    }

    pub async fn delete_provider_credential(
        &self,
        provider_id: i64,
        key_id: i64,
    ) -> Result<(), ProviderAdminError> {
        let key_to_delete = self
            .validate_provider_key_membership(provider_id, key_id)
            .await?;
        let database = self.mutation_runner.database();
        ProviderApiKeyRepository::soft_delete(&database, provider_id, key_id).await?;

        invalidate_vertex_token(key_id);
        self.run_provider_key_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
                provider_id,
            }),
            AdminMutationEffect::event(provider_credential_mutation_event(
                "delete",
                &key_to_delete,
            )),
        ])
        .await?;

        Ok(())
    }

    pub(crate) async fn decrypt_provider_api_key(
        &self,
        provider_id: i64,
        key_id: i64,
    ) -> Result<SensitiveSecret, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let _provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, provider_id).await?;
        let stored =
            ProviderApiKeyRepository::get_stored_by_id(&database, provider_id, key_id).await?;
        let stored = stored
            .stored_secret()
            .map_err(|_| ProviderAdminError::CredentialUnavailable)?;
        let encrypted = EncryptedSecret::from_stored_envelope(stored.secret().clone())
            .map_err(|_| ProviderAdminError::CredentialUnavailable)?;
        self.secret_encryption
            .decrypt_current(SecretDomain::ProviderApiKey(key_id), &encrypted)
            .map_err(|_| ProviderAdminError::CredentialUnavailable)
    }

    pub async fn list_provider_credentials(
        &self,
        provider_id: i64,
    ) -> Result<Vec<ProviderCredentialSummary>, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let _provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, provider_id).await?;
        Ok(ProviderApiKeyRepository::list_summaries_by_provider_id(&database, provider_id).await?)
    }

    pub async fn get_provider_credential(
        &self,
        provider_id: i64,
        key_id: i64,
    ) -> Result<ProviderCredentialSummary, ProviderAdminError> {
        self.validate_provider_key_membership(provider_id, key_id)
            .await
    }

    pub async fn reveal_provider_credential(
        &self,
        provider_id: i64,
        key_id: i64,
    ) -> Result<ProviderCredentialReveal, ProviderAdminError> {
        let summary = self
            .validate_provider_key_membership(provider_id, key_id)
            .await?;
        let secret = self.decrypt_provider_api_key(provider_id, key_id).await?;
        self.run_post_commit_effects(vec![AdminMutationEffect::event(
            provider_credential_mutation_event("reveal", &summary),
        )])
        .await;
        Ok(ProviderCredentialReveal {
            summary,
            api_key: secret.to_unprotected_string(),
        })
    }

    pub async fn delete_provider(&self, id: i64) -> Result<(), ProviderAdminError> {
        let database = self.mutation_runner.database();
        let (provider_to_delete, provider_key_ids, delete_result) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Provider { provider_id: id },
                async move {
                    let provider_to_delete =
                        cyder_database::provider::ProviderRepository::get_by_id(&database, id)
                            .await?;
                    let provider_key_ids =
                        ProviderApiKeyRepository::list_summaries_by_provider_id(&database, id)
                            .await?
                            .into_iter()
                            .map(|key| key.id)
                            .collect::<Vec<_>>();
                    let delete_result =
                        cyder_database::provider::ProviderRepository::delete_with_dependents(
                            &database, id,
                        )
                        .await
                        .map_err(|error| {
                            match error {
                        cyder_database::provider::ProviderDeleteError::LogicalModelReferences {
                            provider_id,
                            references,
                        } => ProviderAdminError::LogicalModelReferences {
                            provider_id,
                            references,
                        },
                        cyder_database::provider::ProviderDeleteError::Persistence(error) => {
                            ProviderAdminError::Persistence(error)
                        }
                    }
                        })?;
                    Ok((provider_to_delete, provider_key_ids, delete_result))
                },
                |(_, _, result)| result.updated != 0,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "provider", id, None,
                    )
                },
            )
            .await?;

        if delete_result.updated == 0 {
            return Ok(());
        }
        for key_id in provider_key_ids {
            invalidate_vertex_token(key_id);
        }

        let mut effects = vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id,
                key: Some(provider_to_delete.provider_key.clone()),
            }),
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
                provider_id: id,
            }),
        ];
        effects.extend(delete_result.affected_models.into_iter().map(|model| {
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Model {
                id: model.id,
                name: Some(AdminModelCacheName::new(
                    provider_to_delete.provider_key.clone(),
                    model.model_name,
                )),
                previous_name: None,
            })
        }));
        effects.extend(
            delete_result
                .affected_rate_card_ids
                .into_iter()
                .map(|rate_card_id| {
                    AdminMutationEffect::catalog_invalidation(
                        AdminCatalogInvalidation::RateCardTimeline { rate_card_id },
                    )
                }),
        );
        effects.push(AdminMutationEffect::event(provider_mutation_event(
            "delete",
            &provider_to_delete,
        )));

        self.run_runtime_refresh_post_commit(effects).await?;

        Ok(())
    }

    pub async fn bootstrap_provider_persist(
        &self,
        input: BootstrapProviderCommand,
    ) -> Result<BootstrapProviderResult, ProviderAdminError> {
        let source = new_upstream_source(
            input.provider_id,
            input.source,
            Utc::now().timestamp_millis(),
        )?;
        let key_id = crate::service::id_generator::generate_id();
        let secret = validate_provider_secret(input.api_key)?;
        let (key_prefix, key_last4) = secret_mask_parts(secret.expose());
        let encrypted_secret = self
            .secret_encryption
            .encrypt_current(SecretDomain::ProviderApiKey(key_id), &secret)
            .map_err(|_| ProviderAdminError::CredentialUnavailable)?;
        let secret_hmac = self
            .secret_encryption
            .provider_secret_fingerprint(input.provider_id, &secret)
            .map_err(|_| ProviderAdminError::CredentialUnavailable)?;
        let database = self.mutation_runner.database();
        let provider_id = input.provider_id;
        let bootstrap_input = BootstrapProviderInput {
            provider_id,
            provider_key: input.provider_key,
            name: input.name,
            source,
            provider_api_key_mode: input.provider_api_key_mode,
            provider_api_key_id: key_id,
            api_key_description: input.api_key_description,
            key_prefix,
            key_last4,
            encrypted_secret: encrypted_secret.to_stored_envelope(),
            secret_hmac: secret_hmac.as_str().to_string(),
            model_name: input.model_name,
            real_model_name: input.real_model_name,
            model_kind: input.model_kind,
            billing_mode: input.billing_mode,
        };
        let created = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Provider { provider_id },
                async move {
                    Ok(cyder_database::provider::ProviderRepository::bootstrap(
                        &database,
                        &bootstrap_input,
                    )
                    .await?)
                },
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "provider_bootstrap",
                        provider_id,
                        None,
                    )
                },
            )
            .await?;

        self.run_provider_key_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: created.provider.id,
                key: Some(created.provider.provider_key.clone()),
            }),
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
                provider_id: created.provider.id,
            }),
        ])
        .await?;

        Ok(created)
    }

    pub async fn record_bootstrap_event(
        &self,
        created: &BootstrapProviderResult,
        check_success: Option<bool>,
    ) {
        self.run_post_commit_effects(vec![AdminMutationEffect::event(
            provider_bootstrap_mutation_event(created, check_success),
        )])
        .await;
    }

    async fn validate_provider_key_membership(
        &self,
        provider_id: i64,
        key_id: i64,
    ) -> Result<ProviderCredentialSummary, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let _provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, provider_id).await?;
        Ok(ProviderApiKeyRepository::get_summary_by_id(&database, provider_id, key_id).await?)
    }

    async fn run_post_commit_effects(&self, effects: Vec<AdminMutationEffect>) {
        let _ = self.mutation_runner.execute(&effects).await;
    }

    async fn run_catalog_write<T, F, C, R>(
        &self,
        writer: AdminModelsCatalogWriter,
        operation: F,
        changed: C,
        committed_resource: R,
    ) -> Result<T, ProviderAdminError>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, ProviderAdminError>> + Send + 'static,
        C: FnOnce(&T) -> bool + Send + 'static,
        R: FnOnce(&T) -> crate::service::catalog::ModelsCatalogCommittedResource + Send + 'static,
    {
        self.mutation_runner
            .run_models_catalog_write(writer, operation, changed, committed_resource)
            .await
            .map_err(|error| match error {
                AdminCatalogWriteError::Operation(error) => error,
                AdminCatalogWriteError::RuntimeSync {
                    committed_resource, ..
                } => ProviderAdminError::RuntimeSync {
                    receipt: ProviderAdminCommitReceipt {
                        resource_kind: committed_resource.resource_kind,
                        resource_id: committed_resource.resource_id,
                        revision: committed_resource.revision,
                    },
                },
                AdminCatalogWriteError::Internal(_) => ProviderAdminError::RuntimeRefreshFailed,
            })
    }

    async fn run_runtime_refresh_post_commit(
        &self,
        effects: Vec<AdminMutationEffect>,
    ) -> Result<(), ProviderAdminError> {
        let report = self.mutation_runner.execute(&effects).await;
        if report.has_catalog_failures() {
            return Err(ProviderAdminError::RuntimeRefreshFailed);
        }
        Ok(())
    }

    async fn run_provider_key_post_commit(
        &self,
        effects: Vec<AdminMutationEffect>,
    ) -> Result<(), ProviderAdminError> {
        let report = self.mutation_runner.execute(&effects).await;
        if report.has_catalog_failures() {
            return Err(ProviderAdminError::RuntimeRefreshFailed);
        }
        Ok(())
    }
}

fn map_versioned_provider_error(error: ProviderVersionedRepositoryError) -> ProviderAdminError {
    match error {
        ProviderVersionedRepositoryError::Persistence(error) => {
            ProviderAdminError::Persistence(error)
        }
        ProviderVersionedRepositoryError::RevisionConflict
        | ProviderVersionedRepositoryError::Contract(
            cyder_domain::provider::ProviderContractError::RevisionConflict,
        ) => ProviderAdminError::InvalidInput(Some("Provider revision conflict".to_string())),
        other => ProviderAdminError::Invariant(Some(other.to_string())),
    }
}

fn map_provider_update_error(
    error: ProviderVersionedRepositoryError,
    provider_id: i64,
    expected_revision: i64,
) -> ProviderAdminError {
    match error {
        ProviderVersionedRepositoryError::RevisionConflict
        | ProviderVersionedRepositoryError::Contract(
            cyder_domain::provider::ProviderContractError::RevisionConflict,
        ) => ProviderAdminError::RevisionConflict {
            provider_id,
            expected_revision,
        },
        other => map_versioned_provider_error(other),
    }
}

fn project_provider_catalog(aggregate: ProviderCatalogAggregate) -> ProviderAggregate {
    let default_source_id = aggregate.current.default_source_id;
    ProviderAggregate {
        provider: cyder_domain::provider::Provider {
            id: aggregate.root.id,
            revision: aggregate.root.revision,
            provider_key: aggregate.root.provider_key,
            name: aggregate.current.name,
            balance_query_config: aggregate.root.balance_query_config,
            is_enabled: aggregate.current.is_enabled,
            deleted_at: aggregate.root.deleted_at,
            created_at: aggregate.root.created_at,
            updated_at: aggregate.root.updated_at,
            provider_api_key_mode: aggregate.current.credential_selection_mode,
        },
        upstream_sources: aggregate
            .sources
            .into_iter()
            .map(|source| UpstreamSource {
                id: source.root.id,
                revision: source.root.revision,
                provider_id: source.root.provider_id,
                profile_type: source.root.profile_type,
                reported_cost_profile: source.current.reported_cost_profile,
                base_url: source.current.base_url,
                use_proxy: source.current.use_proxy,
                chat_completions_enabled: source.current.chat_completions_enabled,
                chat_completions_path_override: source.current.chat_completions_path_override,
                embeddings_enabled: source.current.embeddings_enabled,
                embeddings_path_override: source.current.embeddings_path_override,
                rerank_enabled: source.current.rerank_enabled,
                rerank_path_override: source.current.rerank_path_override,
                is_enabled: source.current.is_enabled,
                is_default: default_source_id == Some(source.root.id),
                deleted_at: source.root.deleted_at,
                created_at: source.root.created_at,
                updated_at: source.root.updated_at,
            })
            .collect(),
    }
}

fn provider_mutation_event(
    action: &'static str,
    provider: &ProviderAggregate,
) -> AdminMutationEvent {
    let event_name = match action {
        "create" => "manager.provider_created",
        "update" => "manager.provider_updated",
        "delete" => "manager.provider_deleted",
        _ => unreachable!("unsupported provider event action: {action}"),
    };

    AdminMutationEvent::with_fields(
        event_name,
        [
            AdminMutationEventField::new("action", action),
            AdminMutationEventField::new("provider_id", provider.id),
            AdminMutationEventField::new("is_enabled", provider.is_enabled),
            AdminMutationEventField::new("source_count", provider.upstream_sources.len()),
        ],
    )
}

fn provider_bootstrap_mutation_event(
    created: &BootstrapProviderResult,
    check_success: Option<bool>,
) -> AdminMutationEvent {
    let mut fields = vec![
        AdminMutationEventField::new("action", "bootstrap"),
        AdminMutationEventField::new("provider_id", created.provider.id),
        AdminMutationEventField::new("is_enabled", created.provider.is_enabled),
        AdminMutationEventField::new("source_count", created.provider.upstream_sources.len()),
        AdminMutationEventField::new("provider_credential_id", created.created_key.id),
        AdminMutationEventField::new("model_id", created.created_model.id),
        AdminMutationEventField::new("check_performed", check_success.is_some()),
    ];
    fields.extend(AdminMutationEventField::optional(
        "check_success",
        check_success,
    ));
    AdminMutationEvent::with_fields("manager.provider_bootstrapped", fields)
}

fn source_mutation_event(action: &'static str, source: &UpstreamSource) -> AdminMutationEvent {
    let event_name = match action {
        "create" => "manager.provider_source_created",
        "update" => "manager.provider_source_updated",
        "delete" => "manager.provider_source_deleted",
        _ => unreachable!("unsupported source event action: {action}"),
    };
    AdminMutationEvent::with_fields(
        event_name,
        [
            AdminMutationEventField::new("action", action),
            AdminMutationEventField::new("provider_id", source.provider_id),
            AdminMutationEventField::new("upstream_source_id", source.id),
            AdminMutationEventField::new(
                "profile_type",
                upstream_profile_type_name(source.profile_type),
            ),
            AdminMutationEventField::new(
                "reported_cost_profile",
                reported_cost_profile_name(source.reported_cost_profile),
            ),
            AdminMutationEventField::new("is_enabled", source.is_enabled),
            AdminMutationEventField::new("is_default", source.is_default),
        ],
    )
}

fn provider_credential_mutation_event(
    action: &'static str,
    key: &ProviderCredentialSummary,
) -> AdminMutationEvent {
    let event_name = match action {
        "create" => "manager.provider_credential_created",
        "update" => "manager.provider_credential_updated",
        "delete" => "manager.provider_credential_deleted",
        "reveal" => "manager.provider_credential_revealed",
        _ => unreachable!("unsupported Provider Credential event action: {action}"),
    };

    AdminMutationEvent::with_fields(
        event_name,
        [
            AdminMutationEventField::new("action", action),
            AdminMutationEventField::new("provider_id", key.provider_id),
            AdminMutationEventField::new("provider_credential_id", key.id),
            AdminMutationEventField::new("is_enabled", key.is_enabled),
        ],
    )
}

const fn upstream_profile_type_name(profile_type: UpstreamProfileType) -> &'static str {
    match profile_type {
        UpstreamProfileType::Openai => "OPENAI",
        UpstreamProfileType::OpenaiCompatible => "OPENAI_COMPATIBLE",
        UpstreamProfileType::Gemini => "GEMINI",
        UpstreamProfileType::Vertex => "VERTEX",
        UpstreamProfileType::Anthropic => "ANTHROPIC",
        UpstreamProfileType::Responses => "RESPONSES",
        UpstreamProfileType::GeminiOpenai => "GEMINI_OPENAI",
    }
}

const fn reported_cost_profile_name(profile: ReportedCostProfile) -> &'static str {
    match profile {
        ReportedCostProfile::None => "NONE",
        ReportedCostProfile::OpenrouterUsageCostUsd => "OPENROUTER_USAGE_COST_USD",
    }
}

fn validate_provider_secret(value: String) -> Result<SensitiveSecret, ProviderAdminError> {
    if value.trim().is_empty() {
        return Err(ProviderAdminError::InvalidInput(Some(
            "provider API key must not be empty".to_string(),
        )));
    }
    Ok(SensitiveSecret::new(value))
}

pub(crate) fn secret_mask_parts(secret: &str) -> (String, String) {
    let characters = secret.chars().collect::<Vec<_>>();
    let visible_budget = characters.len().saturating_sub(1);
    let prefix_len = visible_budget.div_ceil(2).min(4);
    let suffix_len = visible_budget.saturating_sub(prefix_len).min(4);
    let prefix = characters.iter().take(prefix_len).collect::<String>();
    let last4 = characters
        .iter()
        .rev()
        .take(suffix_len)
        .rev()
        .collect::<String>();
    (prefix, last4)
}

#[cfg(test)]
mod tests;
