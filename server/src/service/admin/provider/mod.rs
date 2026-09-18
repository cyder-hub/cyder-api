use std::sync::Arc;

use chrono::Utc;
use serde::Serialize;

use crate::service::{
    secret_encryption::{EncryptedSecret, SecretDomain, SecretEncryptionService, SensitiveSecret},
    vertex::invalidate_vertex_token,
};
use cyder_database::{
    error::PersistenceError,
    provider::{
        BootstrapProviderInput, BootstrapProviderResult, NewProvider, NewProviderApiKey,
        ProviderApiKeyRepository, ProviderVersionedRepository, ProviderVersionedRepositoryError,
        UpdateProviderApiKeyMetadata, VersionedWriteOutcome,
    },
    request_patch::RequestPatchVariantRepository,
};
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig,
        ChannelCredentialForm, ChannelType, ClearedChannelField,
    },
    enums::{BillingMode, ModelKind, ProviderApiKeyMode, RequestOperation},
    provider::{
        ProviderAggregate, ProviderCredentialSummary, ProviderVersionDraft,
        balance::ProviderBalanceQueryConfig,
    },
    request_patch::RequestPatchApplicability,
};

use super::{
    event::{AdminMutationEvent, AdminMutationEventField},
    model::ModelAdminError,
    mutation::{
        AdminCatalogInvalidation, AdminCatalogWriteError, AdminModelCacheName,
        AdminModelsCatalogWriter, AdminMutationEffect, AdminMutationRunner,
    },
};

mod query;
pub use query::{
    PrepareProviderCheckInput, ProviderAdminDetail, ProviderCheckContext,
    ProviderCheckDraftChannel, ProviderCheckDraftModel, ProviderModelAdminDetail,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderAdminCommitReceipt {
    pub resource_kind: &'static str,
    pub resource_id: i64,
    pub revision: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderAdminError {
    #[error("Provider persistence operation failed")]
    Persistence(#[from] PersistenceError),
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
    #[error("Provider Credential secret is unavailable")]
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
    pub is_enabled: bool,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub channel_type: ChannelType,
    pub channel_config: ChannelConfig,
}

#[derive(Debug, Clone)]
pub struct ProviderUpdateInput {
    pub expected_revision: i64,
    pub name: String,
    pub is_enabled: bool,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub channel_type: ChannelType,
    pub channel_config: ChannelConfig,
    pub balance_query_config: Option<Option<ProviderBalanceQueryConfig>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelSwitchModelImpact {
    pub model_id: i64,
    pub model_kind: ModelKind,
    pub operation: RequestOperation,
    pub model_enabled: bool,
    pub channel_compatible: bool,
    pub executable: bool,
    pub failure_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelSwitchPatchImpact {
    pub variant_id: i64,
    pub request_contract: ApiRequestContractId,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub enabled: bool,
    pub expose_in_models: bool,
    pub current_applicability: RequestPatchApplicability,
    pub current_api_enabled: bool,
    pub api_enabled: bool,
    pub applicability: RequestPatchApplicability,
    pub public_name_reserved: bool,
    pub directory_visibility_may_change: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelSwitchGenerationPolicyImpact {
    pub policy: cyder_domain::channel::GenerationApiPolicy,
    pub cleared_apis: Vec<cyder_domain::channel::ChannelApiId>,
    pub default_reset: bool,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelSwitchPreview {
    pub provider_id: i64,
    pub current_channel_type: ChannelType,
    pub target_channel_type: ChannelType,
    pub proposed_config: ChannelConfig,
    pub generation_policy_switch: ChannelSwitchGenerationPolicyImpact,
    pub cleared_fields: Vec<ClearedChannelField>,
    pub expected_credential_form: ChannelCredentialForm,
    pub incompatible_credential_ids: Vec<i64>,
    pub models: Vec<ChannelSwitchModelImpact>,
    pub patches: Vec<ChannelSwitchPatchImpact>,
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
    pub channel_type: ChannelType,
    pub channel_config: ChannelConfig,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub credential: String,
    pub credential_description: Option<String>,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
}

pub struct ProviderAdminService {
    pub(super) mutation_runner: Arc<AdminMutationRunner>,
    secret_encryption: Arc<SecretEncryptionService>,
}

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
        validate_provider_input(input.channel_type, &input.channel_config)?;
        let now = Utc::now().timestamp_millis();
        let provider_id = crate::service::id_generator::generate_id();
        let database = self.mutation_runner.database();
        let created = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Provider { provider_id },
                async move {
                    Ok(cyder_database::provider::ProviderRepository::create(
                        &database,
                        &NewProvider {
                            id: provider_id,
                            provider_key: input.key,
                            name: input.name,
                            is_enabled: input.is_enabled,
                            created_at: now,
                            updated_at: now,
                            credential_selection_mode: input.credential_selection_mode,
                            channel_type: input.channel_type,
                            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                            channel_config: input.channel_config,
                        },
                    )
                    .await?)
                },
                |_| true,
                move |provider| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "provider",
                        provider.id,
                        Some(provider.revision),
                    )
                },
            )
            .await?;
        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: created.id,
                key: Some(created.provider_key.clone()),
            }),
            AdminMutationEffect::event(provider_mutation_event("create", &created)),
        ])
        .await;
        Ok(created)
    }

    pub async fn update_provider(
        &self,
        provider_id: i64,
        input: ProviderUpdateInput,
    ) -> Result<ProviderAggregate, ProviderAdminError> {
        validate_provider_input(input.channel_type, &input.channel_config)?;
        let database = self.mutation_runner.database();
        let updated = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Provider { provider_id },
                async move {
                    let current = ProviderVersionedRepository::get(&database, provider_id)
                        .await
                        .map_err(|error| {
                            map_provider_update_error(error, provider_id, input.expected_revision)
                        })?;
                    let balance = input
                        .balance_query_config
                        .unwrap_or_else(|| current.root.balance_query_config.clone());
                    let outcome = ProviderVersionedRepository::update_provider(
                        &database,
                        provider_id,
                        input.expected_revision,
                        database.id_generator().generate_id(),
                        Utc::now().timestamp_millis(),
                        ProviderVersionDraft {
                            name: input.name,
                            is_enabled: input.is_enabled,
                            credential_selection_mode: input.credential_selection_mode,
                            channel_type: input.channel_type,
                            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                            channel_config: input.channel_config,
                        },
                        balance,
                    )
                    .await
                    .map_err(|error| {
                        map_provider_update_error(error, provider_id, input.expected_revision)
                    })?;
                    let provider = cyder_database::provider::ProviderRepository::get_by_id(
                        &database,
                        provider_id,
                    )
                    .await?;
                    Ok((outcome, provider))
                },
                |(outcome, _)| !matches!(outcome, VersionedWriteOutcome::Noop),
                move |(_, provider)| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "provider",
                        provider_id,
                        Some(provider.revision),
                    )
                },
            )
            .await?;
        let provider = updated.1;
        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: provider.id,
                key: Some(provider.provider_key.clone()),
            }),
            AdminMutationEffect::event(provider_mutation_event("update", &provider)),
        ])
        .await;
        Ok(provider)
    }

    pub async fn preview_channel_switch(
        &self,
        provider_id: i64,
        target_channel_config: ChannelConfig,
    ) -> Result<ChannelSwitchPreview, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, provider_id).await?;
        let proposal = provider
            .channel_config
            .plan_type_switch_to(target_channel_config)
            .map_err(|error| ProviderAdminError::InvalidInput(Some(error.to_string())))?;
        let target_channel_type = proposal.config.channel_type();
        let definition = target_channel_type.definition();
        let policy_failure = proposal
            .config
            .generation_api_policy()
            .validate_for(target_channel_type)
            .err()
            .map(|error| format!("generation_api_policy: {error}"));
        let incompatible_credential_ids =
            ProviderApiKeyRepository::list_summaries_by_provider_id(&database, provider_id)
                .await?
                .into_iter()
                .filter(|credential| credential.credential_form != definition.credential_form)
                .map(|credential| credential.id)
                .collect();
        let models =
            cyder_database::model::ModelRepository::list_by_provider_id(&database, provider_id)
                .await?
                .into_iter()
                .map(|model| {
                    let operation = model_operation(model.model_kind);
                    let validation =
                        definition.validate_model_operation(model.model_kind, operation);
                    let channel_failure = validation.as_ref().err().map(|error| error.to_string());
                    let channel_compatible = validation.is_ok();
                    ChannelSwitchModelImpact {
                        model_id: model.id,
                        model_kind: model.model_kind,
                        operation,
                        model_enabled: model.is_enabled,
                        channel_compatible,
                        executable: provider.is_enabled
                            && model.is_enabled
                            && channel_compatible
                            && policy_failure.is_none(),
                        failure_reason: if !provider.is_enabled {
                            Some("Provider is disabled".to_string())
                        } else if !model.is_enabled {
                            Some("Model is disabled".to_string())
                        } else {
                            policy_failure.clone().or(channel_failure)
                        },
                    }
                })
                .collect();
        let patches = RequestPatchVariantRepository::list_by_provider(&database, provider_id)
            .await?
            .into_iter()
            .map(crate::service::cache::types::catalog_request_patch_variant)
            .map(|variant| {
                let current_applicability = variant.applicability(provider.channel_type);
                let applicability = variant.applicability(target_channel_type);
                let api_enabled_for = |channel: ChannelType, config: &ChannelConfig| {
                    channel.definition().apis.iter().any(|api| {
                        api.request_contract == variant.request_contract
                            && (api.operation != cyder_domain::enums::RequestOperation::Generation
                                || config.generation_api_policy().is_enabled(channel, api.id))
                    })
                };
                let current_api_enabled =
                    api_enabled_for(provider.channel_type, &provider.channel_config);
                let api_enabled = api_enabled_for(target_channel_type, &proposal.config);
                ChannelSwitchPatchImpact {
                    variant_id: variant.id,
                    request_contract: variant.request_contract,
                    model_id: variant.model_id,
                    suffix: variant.suffix.clone(),
                    enabled: variant.enabled,
                    expose_in_models: variant.expose_in_models,
                    current_applicability,
                    current_api_enabled,
                    api_enabled,
                    applicability,
                    public_name_reserved: variant.suffix.is_some(),
                    directory_visibility_may_change: variant.enabled
                        && variant.expose_in_models
                        && (current_applicability != applicability
                            || current_api_enabled != api_enabled),
                }
            })
            .collect();
        Ok(ChannelSwitchPreview {
            provider_id,
            current_channel_type: provider.channel_type,
            target_channel_type,
            generation_policy_switch: ChannelSwitchGenerationPolicyImpact {
                policy: proposal.generation_policy_switch.policy,
                cleared_apis: proposal.generation_policy_switch.cleared_apis,
                default_reset: proposal.generation_policy_switch.default_reset,
                issues: proposal
                    .generation_policy_switch
                    .issues
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
            },
            proposed_config: proposal.config,
            cleared_fields: proposal.cleared_fields,
            expected_credential_form: definition.credential_form,
            incompatible_credential_ids,
            models,
            patches,
        })
    }

    pub async fn create_provider_credential(
        &self,
        provider_id: i64,
        input: CreateProviderCredentialInput,
    ) -> Result<ProviderCredentialSummary, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let provider =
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
        let created = ProviderApiKeyRepository::insert(
            &database,
            &NewProviderApiKey {
                id: key_id,
                provider_id,
                credential_form: provider.channel_type.definition().credential_form,
                description: input.description,
                key_prefix,
                key_last4,
                encrypted_secret: encrypted_secret.to_stored_envelope(),
                secret_hmac: secret_hmac.as_str().to_string(),
                is_enabled: true,
                created_at: current_time,
                updated_at: current_time,
            },
        )
        .await?;
        self.run_provider_key_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
                provider_id,
            }),
            AdminMutationEffect::event(provider_credential_mutation_event("create", &created)),
        ])
        .await?;
        Ok(created)
    }

    pub async fn update_provider_credential(
        &self,
        provider_id: i64,
        key_id: i64,
        input: UpdateProviderCredentialInput,
    ) -> Result<ProviderCredentialSummary, ProviderAdminError> {
        self.validate_provider_key_membership(provider_id, key_id)
            .await?;
        let updated = ProviderApiKeyRepository::update_metadata(
            &self.mutation_runner.database(),
            provider_id,
            key_id,
            &UpdateProviderApiKeyMetadata {
                description: input.description,
                is_enabled: input.is_enabled,
            },
        )
        .await?;
        invalidate_vertex_token(key_id);
        self.run_provider_key_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
                provider_id,
            }),
            AdminMutationEffect::event(provider_credential_mutation_event("update", &updated)),
        ])
        .await?;
        Ok(updated)
    }

    pub async fn delete_provider_credential(
        &self,
        provider_id: i64,
        key_id: i64,
    ) -> Result<(), ProviderAdminError> {
        let summary = self
            .validate_provider_key_membership(provider_id, key_id)
            .await?;
        ProviderApiKeyRepository::soft_delete(
            &self.mutation_runner.database(),
            provider_id,
            key_id,
        )
        .await?;
        invalidate_vertex_token(key_id);
        self.run_provider_key_post_commit(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
                provider_id,
            }),
            AdminMutationEffect::event(provider_credential_mutation_event("delete", &summary)),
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
        let _ =
            cyder_database::provider::ProviderRepository::get_by_id(&database, provider_id).await?;
        let stored = ProviderApiKeyRepository::get_stored_by_id(&database, provider_id, key_id)
            .await?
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
        let _ =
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
        let (provider, credential_ids, result) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Provider { provider_id: id },
                async move {
                    let provider =
                        cyder_database::provider::ProviderRepository::get_by_id(&database, id)
                            .await?;
                    let credential_ids =
                        ProviderApiKeyRepository::list_summaries_by_provider_id(&database, id)
                            .await?
                            .into_iter()
                            .map(|credential| credential.id)
                            .collect::<Vec<_>>();
                    let result =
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
                    Ok((provider, credential_ids, result))
                },
                |(_, _, result)| result.updated != 0,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "provider", id, None,
                    )
                },
            )
            .await?;
        if result.updated == 0 {
            return Ok(());
        }
        for key_id in credential_ids {
            invalidate_vertex_token(key_id);
        }
        let mut effects = vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id,
                key: Some(provider.provider_key.clone()),
            }),
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
                provider_id: id,
            }),
            AdminMutationEffect::event(provider_mutation_event("delete", &provider)),
        ];
        effects.extend(result.affected_models.into_iter().map(|model| {
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Model {
                id: model.id,
                name: Some(AdminModelCacheName::new(
                    provider.provider_key.clone(),
                    model.model_name,
                )),
                previous_name: None,
            })
        }));
        effects.extend(
            result
                .affected_rate_card_ids
                .into_iter()
                .map(|rate_card_id| {
                    AdminMutationEffect::catalog_invalidation(
                        AdminCatalogInvalidation::RateCardTimeline { rate_card_id },
                    )
                }),
        );
        self.run_runtime_refresh_post_commit(effects).await?;
        Ok(())
    }

    pub async fn bootstrap_provider_persist(
        &self,
        input: BootstrapProviderCommand,
    ) -> Result<BootstrapProviderResult, ProviderAdminError> {
        validate_provider_input(input.channel_type, &input.channel_config)?;
        let credential_form = input.channel_type.definition().credential_form;
        let credential_id = crate::service::id_generator::generate_id();
        let secret = validate_provider_secret(input.credential)?;
        let (key_prefix, key_last4) = secret_mask_parts(secret.expose());
        let encrypted_secret = self
            .secret_encryption
            .encrypt_current(SecretDomain::ProviderApiKey(credential_id), &secret)
            .map_err(|_| ProviderAdminError::CredentialUnavailable)?;
        let secret_hmac = self
            .secret_encryption
            .provider_secret_fingerprint(input.provider_id, &secret)
            .map_err(|_| ProviderAdminError::CredentialUnavailable)?;
        let provider_id = input.provider_id;
        let database = self.mutation_runner.database();
        let bootstrap = BootstrapProviderInput {
            provider_id,
            provider_key: input.provider_key,
            name: input.name,
            channel_type: input.channel_type,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: input.channel_config,
            credential_form,
            credential_selection_mode: input.credential_selection_mode,
            credential_id,
            credential_description: input.credential_description,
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
                        &database, &bootstrap,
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
        let _ =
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
        if self
            .mutation_runner
            .execute(&effects)
            .await
            .has_catalog_failures()
        {
            Err(ProviderAdminError::RuntimeRefreshFailed)
        } else {
            Ok(())
        }
    }

    async fn run_provider_key_post_commit(
        &self,
        effects: Vec<AdminMutationEffect>,
    ) -> Result<(), ProviderAdminError> {
        self.run_runtime_refresh_post_commit(effects).await
    }
}

fn validate_provider_input(
    channel_type: ChannelType,
    channel_config: &ChannelConfig,
) -> Result<(), ProviderAdminError> {
    channel_type.definition().validate().map_err(|error| {
        ProviderAdminError::Invariant(Some(format!("Channel definition is invalid: {error}")))
    })?;
    channel_config
        .validate_version(channel_type, CHANNEL_CONFIG_STRUCTURE_VERSION)
        .map_err(|error| {
            let field =
                if let cyder_domain::channel::ChannelConfigError::InvalidGenerationApiPolicy(
                    issue,
                ) = &error
                {
                    use cyder_domain::channel::GenerationApiPolicyError as E;
                    match issue {
                        E::DefaultDisabled { .. } => "generation_api_policy.default_api",
                        E::UnknownApi { api } | E::UtilityApi { api }
                            if *api == channel_config.generation_api_policy().default_api() =>
                        {
                            "generation_api_policy.default_api"
                        }
                        _ => "generation_api_policy.disabled_apis",
                    }
                } else {
                    "channel_config"
                };
            ProviderAdminError::InvalidInput(Some(format!("{field}: {error}")))
        })
}

const fn model_operation(kind: ModelKind) -> RequestOperation {
    match kind {
        ModelKind::Chat => RequestOperation::Generation,
        ModelKind::Embedding => RequestOperation::Embedding,
        ModelKind::Rerank => RequestOperation::Rerank,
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
        ProviderVersionedRepositoryError::Persistence(error) => {
            ProviderAdminError::Persistence(error)
        }
        other => ProviderAdminError::Invariant(Some(other.to_string())),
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
        _ => unreachable!("unsupported Provider event action: {action}"),
    };
    AdminMutationEvent::with_fields(
        event_name,
        [
            AdminMutationEventField::new("action", action),
            AdminMutationEventField::new("provider_id", provider.id),
            AdminMutationEventField::new("is_enabled", provider.is_enabled),
            AdminMutationEventField::new("channel_type", format!("{:?}", provider.channel_type)),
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
        AdminMutationEventField::new(
            "channel_type",
            format!("{:?}", created.provider.channel_type),
        ),
        AdminMutationEventField::new("provider_credential_id", created.created_credential.id),
        AdminMutationEventField::new("model_id", created.created_model.id),
        AdminMutationEventField::new("check_performed", check_success.is_some()),
    ];
    fields.extend(AdminMutationEventField::optional(
        "check_success",
        check_success,
    ));
    AdminMutationEvent::with_fields("manager.provider_bootstrapped", fields)
}

fn provider_credential_mutation_event(
    action: &'static str,
    credential: &ProviderCredentialSummary,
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
            AdminMutationEventField::new("provider_id", credential.provider_id),
            AdminMutationEventField::new("provider_credential_id", credential.id),
            AdminMutationEventField::new("is_enabled", credential.is_enabled),
        ],
    )
}

fn validate_provider_secret(value: String) -> Result<SensitiveSecret, ProviderAdminError> {
    if value.trim().is_empty() {
        return Err(ProviderAdminError::InvalidInput(Some(
            "Provider Credential must not be empty".to_string(),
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
