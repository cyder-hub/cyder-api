use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use serde::Serialize;

use crate::service::cache::types::{CacheModel, CacheModelSourceBinding, CacheProvider};
use crate::service::source_selector::{
    SourceSelectionTraceEntry, select_source, upstream_wire_family,
};
use cyder_database::error::PersistenceError;
use cyder_database::model::UpdateModelData;
use cyder_database::model_source_binding::{
    ModelSourceBindingRepository, ModelSourceConfigMutationError, ModelSourceConfigMutationPreview,
};
use cyder_database::rate_card::RateCardRepository;
use cyder_database::rate_card::lifecycle::{
    ModelRateCardBindingWriteReceipt, PublishDraftAndBindInput,
    QuickCreatePublishedRateCardAndBindInput, RateCardLifecycleError, RateCardLifecycleRepository,
    SetModelRateCardBindingInput, UnbindModelRateCardInput,
};
use cyder_database::request_patch::RequestPatchVariantRepository;
use cyder_database::runtime::DatabaseRuntime;
use cyder_domain::cost::rate_card::{
    BindingExpectation, CurrencyCode, PriceBandCandidate, PriceItemCandidate,
    RateCardConfigCandidate, RateCardMissingTarget, Revision, validate_card_metadata,
};
use cyder_domain::enums::{
    BillingMode, DownstreamProtocol, ModelKind, UpstreamProfileType, UpstreamProtocol,
};
use cyder_domain::logical_model::LogicalPublicNameImpactFingerprint;
use cyder_domain::model::{Model, ModelSourceConfig, ModelSummaryItem};
use cyder_domain::provider::Provider;
use cyder_domain::usage::UsageMeter;

use super::event::{AdminMutationEvent, AdminMutationEventField};
use super::mutation::{
    AdminCatalogInvalidation, AdminCatalogWriteError, AdminModelCacheName,
    AdminModelsCatalogWriter, AdminMutationEffect, AdminMutationRunner,
};
use super::rate_card::{
    RateCardAdminError, RateCardAdminService, RateCardDetail, RateCardVersionSummary,
    RateCardWarning, project_summary,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelAdminCommitReceipt {
    pub resource_kind: &'static str,
    pub resource_id: i64,
    pub revision: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ModelAdminError {
    #[error("Model persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    SourceConfigMutation(#[from] ModelSourceConfigMutationError),
    #[error("Model {model_id} is still referenced by active Logical Models")]
    LogicalModelReferences {
        model_id: i64,
        logical_model_ids: Vec<i64>,
    },
    #[error("Model administration invariant failed")]
    Invariant(Option<String>),
    #[error("Model mutation committed but Models Catalog synchronization failed")]
    RuntimeSync { receipt: ModelAdminCommitReceipt },
    #[error("Model administration task failed")]
    Internal,
}

#[derive(Debug, Serialize)]
pub struct ModelDetail {
    pub model: Model,
    pub request_patch_variants: Vec<cyder_database::request_patch::RequestPatchVariantAggregate>,
}

#[derive(Debug, Clone)]
pub struct CreateModelInput {
    pub provider_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
}

fn map_binding_model_load_error(model_id: i64, error: PersistenceError) -> RateCardAdminError {
    match error {
        PersistenceError::ParamInvalid(_) | PersistenceError::NotFound(_) => {
            RateCardAdminError::Lifecycle(RateCardLifecycleError::NotFound(
                RateCardMissingTarget::Model(model_id),
            ))
        }
        error => RateCardAdminError::Database {
            operation: "load Model for Rate Card binding",
            message: format!("{error:?}"),
        },
    }
}

async fn binding_invalidation_identity(
    database: &DatabaseRuntime,
    model_id: i64,
) -> Result<(Model, Provider), RateCardAdminError> {
    let model = cyder_database::model::ModelRepository::get_by_id(database, model_id)
        .await
        .map_err(|error| map_binding_model_load_error(model_id, error))?;
    let provider =
        cyder_database::provider::ProviderRepository::get_by_id(database, model.provider_id)
            .await
            .map_err(|error| RateCardAdminError::Database {
                operation: "load Model provider for Rate Card binding",
                message: format!("{error:?}"),
            })?
            .provider;
    Ok((model, provider))
}

mod query;
pub use query::*;

pub struct ModelAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

async fn validate_model_source_config_reactivation(
    database: &DatabaseRuntime,
    model_id: i64,
    source_config: &ModelSourceConfig,
) -> Result<(), ModelAdminError> {
    let model = cyder_database::model::ModelRepository::get_by_id(database, model_id).await?;
    let source_ids = if source_config.source_selection_mode == "EXPLICIT" {
        source_config
            .bindings
            .iter()
            .map(|binding| binding.source_id)
            .collect::<Vec<_>>()
    } else if source_config.source_selection_mode == "INHERIT_ALL" {
        cyder_database::provider::UpstreamSourceRepository::list_active_by_provider_id(
            database,
            model.provider_id,
        )
        .await?
        .into_iter()
        .filter(|source| source.is_enabled)
        .map(|source| source.id)
        .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    for source_id in source_ids {
        RequestPatchVariantRepository::validate_model_source_reactivation(
            database, model_id, source_id,
        )
        .await?;
    }
    Ok(())
}

impl ModelAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn create_model(&self, input: CreateModelInput) -> Result<Model, ModelAdminError> {
        self.create_model_with_source_config(input, None).await
    }

    pub async fn list_models(&self) -> Result<Vec<Model>, ModelAdminError> {
        Ok(
            cyder_database::model::ModelRepository::list_all(&self.mutation_runner.database())
                .await?,
        )
    }

    pub async fn list_model_summaries(&self) -> Result<Vec<ModelSummaryItem>, ModelAdminError> {
        Ok(
            cyder_database::model::ModelRepository::list_summary(&self.mutation_runner.database())
                .await?,
        )
    }

    pub async fn get_model_detail(&self, model_id: i64) -> Result<ModelDetail, ModelAdminError> {
        let detail = cyder_database::model::ModelRepository::get_detail_by_id(
            &self.mutation_runner.database(),
            model_id,
        )
        .await?;
        Ok(ModelDetail {
            model: detail.model,
            request_patch_variants: detail.request_patch_variants,
        })
    }

    pub async fn list_models_by_provider_id(
        &self,
        provider_id: i64,
    ) -> Result<Vec<Model>, ModelAdminError> {
        Ok(cyder_database::model::ModelRepository::list_by_provider_id(
            &self.mutation_runner.database(),
            provider_id,
        )
        .await?)
    }

    pub async fn load_source_config_summaries(
        &self,
        owners: &[ModelSourceSnapshotOwner],
    ) -> Result<HashMap<i64, ModelSourceConfigSummary>, ModelAdminError> {
        load_model_source_config_summaries(&self.mutation_runner.database(), owners).await
    }

    pub async fn create_model_with_source_config(
        &self,
        input: CreateModelInput,
        source_config: Option<ModelSourceConfig>,
    ) -> Result<Model, ModelAdminError> {
        let provider_id = input.provider_id;
        let database = self.mutation_runner.database();
        let committed_source_config = source_config
            .clone()
            .unwrap_or_else(ModelSourceConfig::inherit_all);
        let (provider, created) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::ModelCreate { provider_id },
                async move {
                    let provider = cyder_database::provider::ProviderRepository::get_by_id(
                        &database,
                        provider_id,
                    )
                    .await?;
                    let created =
                        cyder_database::model::ModelRepository::create_with_source_config(
                            &database,
                            provider_id,
                            &input.model_name,
                            input.real_model_name.as_deref(),
                            input.model_kind,
                            input.billing_mode,
                            input.is_enabled,
                            source_config.as_ref(),
                        )
                        .await?;
                    Ok((provider, created))
                },
                |_| true,
                |(_, created)| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model", created.id, None,
                    )
                },
            )
            .await?;

        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Model {
                id: created.id,
                name: Some(model_cache_name(&provider, &created.model_name)),
                previous_name: None,
            }),
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: provider.id,
                key: Some(provider.provider_key.clone()),
            }),
            AdminMutationEffect::event(model_mutation_event("create", &created)),
            AdminMutationEffect::event(model_source_config_mutation_event(
                "create",
                &created,
                &committed_source_config,
            )),
        ])
        .await;

        Ok(created)
    }

    pub async fn get_model_source_config(
        &self,
        model_id: i64,
    ) -> Result<ModelSourceConfig, ModelAdminError> {
        let database = self.mutation_runner.database();
        Ok(ModelSourceBindingRepository::get_config(&database, model_id).await?)
    }

    pub async fn load_rate_card_summaries(
        &self,
        model_ids: &[i64],
    ) -> Result<HashMap<i64, ModelRateCardSummary>, ModelAdminError> {
        if model_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let database = self.mutation_runner.database();
        let bindings = RateCardRepository::load_bindings_for_models(&database, model_ids).await?;
        let rate_card_ids = bindings
            .values()
            .map(|binding| binding.rate_card_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let cards = RateCardRepository::load_many(&database, &rate_card_ids)
            .await?
            .into_iter()
            .map(|aggregate| (aggregate.card.id, aggregate))
            .collect::<BTreeMap<_, _>>();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        bindings
            .into_iter()
            .map(|(model_id, binding)| {
                let aggregate = cards.get(&binding.rate_card_id).ok_or_else(|| {
                    ModelAdminError::Invariant(Some(format!(
                        "Rate Card {} bound to Model {model_id} was not loaded",
                        binding.rate_card_id
                    )))
                })?;
                let summary = project_summary(aggregate, now);
                Ok((
                    model_id,
                    ModelRateCardSummary {
                        rate_card_id: summary.id,
                        binding_revision: binding.revision.get(),
                        name: summary.name,
                        currency_code: summary.currency_code,
                        state: summary.state,
                        current_version: summary.current_version,
                        next_future_version: summary.next_future_version,
                        warnings: summary.warnings,
                    },
                ))
            })
            .collect()
    }

    pub async fn get_model_source_config_summary(
        &self,
        model_id: i64,
    ) -> Result<ModelSourceConfigSummary, ModelAdminError> {
        let database = self.mutation_runner.database();
        let model = cyder_database::model::ModelRepository::get_by_id(&database, model_id).await?;
        let summary = load_model_source_config_summaries(
            &database,
            &[ModelSourceSnapshotOwner {
                model_id: model.id,
                provider_id: model.provider_id,
                model_kind: model.model_kind,
                source_selection_mode: model.source_selection_mode,
            }],
        )
        .await?;
        summary.get(&model.id).cloned().ok_or_else(|| {
            ModelAdminError::Invariant(Some(format!(
                "source config summary for model {} was not loaded",
                model.id
            )))
        })
    }

    pub async fn explain_model_source_config(
        &self,
        model_id: i64,
    ) -> Result<ModelSourceExplain, ModelAdminError> {
        let database = self.mutation_runner.database();
        let model = cyder_database::model::ModelRepository::get_by_id(&database, model_id).await?;
        let provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, model.provider_id)
                .await?;
        let cache_provider = CacheProvider::from(provider);
        let cache_model = load_cache_model_snapshots(&database, std::slice::from_ref(&model))
            .await?
            .remove(&model.id)
            .ok_or_else(|| {
                ModelAdminError::Invariant(Some(format!(
                    "model {} source snapshot was not loaded",
                    model.id
                )))
            })?;
        Ok(build_model_source_explain(&cache_provider, &cache_model))
    }

    pub async fn replace_model_source_config(
        &self,
        model_id: i64,
        source_config: ModelSourceConfig,
    ) -> Result<ModelSourceConfig, ModelAdminError> {
        let database = self.mutation_runner.database();
        let (model, provider, replaced) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::ModelSourceConfig { model_id },
                async move {
                    let model =
                        cyder_database::model::ModelRepository::get_by_id(&database, model_id)
                            .await?;
                    let provider = cyder_database::provider::ProviderRepository::get_by_id(
                        &database,
                        model.provider_id,
                    )
                    .await?;
                    let reactivated_source_ids =
                        if source_config.source_selection_mode == "EXPLICIT" {
                            source_config
                                .bindings
                                .iter()
                                .map(|binding| binding.source_id)
                                .collect::<Vec<_>>()
                        } else if source_config.source_selection_mode == "INHERIT_ALL" {
                            cyder_database::provider::UpstreamSourceRepository::list_active_by_provider_id(
                                &database,
                                provider.id,
                            )
                            .await?
                            .into_iter()
                            .filter(|source| source.is_enabled)
                            .map(|source| source.id)
                            .collect::<Vec<_>>()
                        } else {
                            Vec::new()
                        };
                    for source_id in reactivated_source_ids {
                        RequestPatchVariantRepository::validate_model_source_reactivation(
                            &database, model_id, source_id,
                        )
                        .await?;
                    }
                    let replaced = ModelSourceBindingRepository::replace_for_model(
                        &database,
                        model_id,
                        &source_config,
                    )
                    .await?;
                    Ok((model, provider, replaced))
                },
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model_source_config",
                        model_id,
                        None,
                    )
                },
            )
            .await?;

        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Model {
                id: model.id,
                name: Some(model_cache_name(&provider, &model.model_name)),
                previous_name: None,
            }),
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: provider.id,
                key: Some(provider.provider_key.clone()),
            }),
            AdminMutationEffect::event(model_source_config_mutation_event(
                "replace", &model, &replaced,
            )),
        ])
        .await;

        Ok(replaced)
    }

    pub async fn preview_model_source_config_replacement(
        &self,
        model_id: i64,
        source_config: ModelSourceConfig,
    ) -> Result<ModelSourceConfigMutationPreview, ModelAdminError> {
        let database = self.mutation_runner.database();
        validate_model_source_config_reactivation(&database, model_id, &source_config).await?;
        Ok(ModelSourceBindingRepository::preview_replace_for_model(
            &database,
            model_id,
            &source_config,
        )
        .await?)
    }

    pub async fn apply_model_source_config_replacement(
        &self,
        model_id: i64,
        source_config: ModelSourceConfig,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<ModelSourceConfig, ModelAdminError> {
        let database = self.mutation_runner.database();
        let (model, provider, replaced) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::ModelSourceConfig { model_id },
                async move {
                    let model =
                        cyder_database::model::ModelRepository::get_by_id(&database, model_id)
                            .await?;
                    let provider = cyder_database::provider::ProviderRepository::get_by_id(
                        &database,
                        model.provider_id,
                    )
                    .await?;
                    validate_model_source_config_reactivation(&database, model_id, &source_config)
                        .await?;
                    let replaced = ModelSourceBindingRepository::apply_replace_for_model(
                        &database,
                        model_id,
                        &source_config,
                        contract_version,
                        state_fingerprint,
                    )
                    .await?;
                    Ok((model, provider, replaced))
                },
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model_source_config",
                        model_id,
                        None,
                    )
                },
            )
            .await?;

        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Model {
                id: model.id,
                name: Some(model_cache_name(&provider, &model.model_name)),
                previous_name: None,
            }),
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Provider {
                id: provider.id,
                key: Some(provider.provider_key.clone()),
            }),
            AdminMutationEffect::event(model_source_config_mutation_event(
                "replace", &model, &replaced,
            )),
        ])
        .await;
        Ok(replaced)
    }

    pub async fn update_model(
        &self,
        id: i64,
        input: UpdateModelInput,
    ) -> Result<Model, ModelAdminError> {
        let database = self.mutation_runner.database();
        let (existing, provider, updated) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Model { model_id: id },
                async move {
                    let existing =
                        cyder_database::model::ModelRepository::get_by_id(&database, id).await?;
                    let provider = cyder_database::provider::ProviderRepository::get_by_id(
                        &database,
                        existing.provider_id,
                    )
                    .await?;
                    let updated = cyder_database::model::ModelRepository::update(
                        &database,
                        id,
                        &UpdateModelData {
                            model_name: Some(input.model_name),
                            real_model_name: Some(input.real_model_name),
                            billing_mode: Some(input.billing_mode),
                            is_enabled: Some(input.is_enabled),
                            is_direct_access_enabled: Some(input.is_direct_access_enabled),
                        },
                    )
                    .await?;
                    Ok((existing, provider, updated))
                },
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new("model", id, None)
                },
            )
            .await?;

        let previous_name = if existing.model_name != updated.model_name {
            Some(model_cache_name(&provider, &existing.model_name))
        } else {
            None
        };

        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Model {
                id: updated.id,
                name: Some(model_cache_name(&provider, &updated.model_name)),
                previous_name,
            }),
            AdminMutationEffect::event(model_mutation_event("update", &updated)),
        ])
        .await;

        Ok(updated)
    }

    pub async fn set_rate_card_binding(
        &self,
        command: SetModelRateCardCommand,
    ) -> Result<ModelRateCardMutationResult, RateCardAdminError> {
        let model_id = command.model_id;
        let database = self.mutation_runner.database();
        let (model, provider, receipt) = self
            .run_rate_card_catalog_write(model_id, async move {
                let (model, provider) = binding_invalidation_identity(&database, model_id).await?;
                let receipt = RateCardLifecycleRepository::set_model_binding(
                    &database,
                    SetModelRateCardBindingInput {
                        model_id,
                        rate_card_id: command.rate_card_id,
                        expected_binding: command.expected_binding,
                        allow_no_effective_version: command.allow_no_effective_version,
                    },
                )
                .await?;
                Ok((model, provider, receipt))
            })
            .await?;
        self.finish_rate_card_mutation("bind", &model, &provider, receipt)
            .await
    }

    pub async fn unbind_rate_card(
        &self,
        command: UnbindModelRateCardCommand,
    ) -> Result<ModelRateCardMutationResult, RateCardAdminError> {
        let model_id = command.model_id;
        let database = self.mutation_runner.database();
        let (model, provider, receipt) = self
            .run_rate_card_catalog_write(model_id, async move {
                let (model, provider) = binding_invalidation_identity(&database, model_id).await?;
                let receipt = RateCardLifecycleRepository::unbind_model(
                    &database,
                    UnbindModelRateCardInput {
                        model_id,
                        expected_binding: command.expected_binding,
                    },
                )
                .await?;
                Ok((model, provider, receipt))
            })
            .await?;
        self.finish_rate_card_mutation("unbind", &model, &provider, receipt)
            .await
    }

    pub async fn quick_create_rate_card_and_bind(
        &self,
        command: QuickCreateRateCardAndBindCommand,
    ) -> Result<ModelRateCardMutationResult, RateCardAdminError> {
        let model_id = command.model_id;
        let metadata = validate_card_metadata(command.name, command.description)?;
        let currency = CurrencyCode::parse(&command.currency_code)
            .map_err(|_| RateCardAdminError::InvalidCurrency)?;
        let mut items = vec![
            PriceItemCandidate {
                meter: UsageMeter::TokenUncachedInput,
                amount_picos: command.uncached_input_amount_picos,
                pricing_quantity: 1_000_000,
                charge_trigger: None,
            },
            PriceItemCandidate {
                meter: UsageMeter::TokenOutput,
                amount_picos: command.output_amount_picos,
                pricing_quantity: 1_000_000,
                charge_trigger: None,
            },
        ];
        items.extend(
            command
                .cache_write_amount_picos
                .map(|amount_picos| PriceItemCandidate {
                    meter: UsageMeter::TokenCacheWrite,
                    amount_picos,
                    pricing_quantity: 1_000_000,
                    charge_trigger: None,
                }),
        );
        items.extend(
            command
                .cache_read_amount_picos
                .map(|amount_picos| PriceItemCandidate {
                    meter: UsageMeter::TokenCacheRead,
                    amount_picos,
                    pricing_quantity: 1_000_000,
                    charge_trigger: None,
                }),
        );
        let database = self.mutation_runner.database();
        let (model, provider, receipt) = self
            .run_rate_card_catalog_write(model_id, async move {
                let (model, provider) = binding_invalidation_identity(&database, model_id).await?;
                let receipt = RateCardLifecycleRepository::quick_create_published_and_bind(
                    &database,
                    QuickCreatePublishedRateCardAndBindInput {
                        model_id,
                        expected_binding: command.expected_binding,
                        rate_card_id: crate::service::id_generator::generate_id(),
                        version_id: crate::service::id_generator::generate_id(),
                        metadata,
                        currency,
                        config: RateCardConfigCandidate {
                            effective_from: None,
                            base: Some(PriceBandCandidate {
                                min_total_input_tokens: 0,
                                items,
                            }),
                            tiers: Vec::new(),
                            tou_windows: Vec::new(),
                        },
                    },
                )
                .await?;
                Ok((model, provider, receipt))
            })
            .await?;
        self.finish_rate_card_mutation("quick_create_and_bind", &model, &provider, receipt)
            .await
    }

    pub async fn publish_rate_card_draft_and_bind(
        &self,
        command: PublishRateCardDraftAndBindCommand,
    ) -> Result<ModelRateCardMutationResult, RateCardAdminError> {
        let model_id = command.model_id;
        let input = PublishDraftAndBindInput {
            model_id,
            rate_card_id: command.rate_card_id,
            expected_card_revision: Revision::new(command.expected_card_revision)?,
            expected_draft_revision: Revision::new(command.expected_draft_revision)?,
            expected_binding: command.expected_binding,
        };
        let database = self.mutation_runner.database();
        let (model, provider, receipt) = self
            .run_rate_card_catalog_write(model_id, async move {
                let (model, provider) = binding_invalidation_identity(&database, model_id).await?;
                let receipt =
                    RateCardLifecycleRepository::publish_draft_and_bind(&database, input).await?;
                Ok((model, provider, receipt))
            })
            .await?;
        self.finish_rate_card_mutation("publish_and_bind", &model, &provider, receipt)
            .await
    }

    async fn run_rate_card_catalog_write<F>(
        &self,
        model_id: i64,
        operation: F,
    ) -> Result<(Model, Provider, ModelRateCardBindingWriteReceipt), RateCardAdminError>
    where
        F: std::future::Future<
                Output = Result<
                    (Model, Provider, ModelRateCardBindingWriteReceipt),
                    RateCardAdminError,
                >,
            > + Send
            + 'static,
    {
        self.mutation_runner
            .run_models_catalog_write(
                AdminModelsCatalogWriter::ModelRateCardBinding { model_id },
                operation,
                |(_, _, receipt)| receipt.binding_changed,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model_rate_card_binding",
                        model_id,
                        None,
                    )
                },
            )
            .await
            .map_err(|error| match error {
                AdminCatalogWriteError::Operation(error) => error,
                AdminCatalogWriteError::RuntimeSync { .. }
                | AdminCatalogWriteError::Internal(_) => RateCardAdminError::Database {
                    operation: "synchronize Models Catalog after Rate Card binding",
                    message: "runtime synchronization failed".to_string(),
                },
            })
    }

    async fn finish_rate_card_mutation(
        &self,
        action: &'static str,
        model: &Model,
        provider: &Provider,
        receipt: ModelRateCardBindingWriteReceipt,
    ) -> Result<ModelRateCardMutationResult, RateCardAdminError> {
        self.run_post_commit_effects(model_rate_card_effects(action, model, provider, receipt))
            .await;
        let rate_card = match receipt.rate_card_id {
            Some(rate_card_id) => Some(
                RateCardAdminService::new(Arc::clone(&self.mutation_runner))
                    .detail(rate_card_id)
                    .await?,
            ),
            None => None,
        };
        Ok(ModelRateCardMutationResult {
            model_id: receipt.model_id,
            previous_rate_card_id: receipt.previous_rate_card_id,
            binding: receipt.rate_card_id.zip(receipt.binding_revision).map(
                |(rate_card_id, revision)| ModelRateCardBindingSummary {
                    rate_card_id,
                    revision,
                },
            ),
            binding_changed: receipt.binding_changed,
            warnings: receipt
                .no_effective_version_warning
                .then_some(ModelRateCardWarning::NoEffectiveVersion)
                .into_iter()
                .collect(),
            rate_card,
        })
    }

    pub async fn delete_model(&self, id: i64) -> Result<(), ModelAdminError> {
        let database = self.mutation_runner.database();
        let (model, provider, delete_result) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Model { model_id: id },
                async move {
                    let model =
                        cyder_database::model::ModelRepository::get_by_id(&database, id).await?;
                    let provider = cyder_database::provider::ProviderRepository::get_by_id(
                        &database,
                        model.provider_id,
                    )
                    .await?;
                    let delete_result =
                        cyder_database::model::ModelRepository::delete_with_dependents(
                            &database, id,
                        )
                        .await
                        .map_err(|error| match error {
                            cyder_database::model::ModelDeleteError::LogicalModelReferences {
                                model_id,
                                logical_model_ids,
                            } => ModelAdminError::LogicalModelReferences {
                                model_id,
                                logical_model_ids,
                            },
                            cyder_database::model::ModelDeleteError::Persistence(error) => {
                                ModelAdminError::Persistence(error)
                            }
                        })?;
                    Ok((model, provider, delete_result))
                },
                |(_, _, result)| result.updated != 0,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new("model", id, None)
                },
            )
            .await?;

        if delete_result.updated == 0 {
            return Ok(());
        }

        let mut effects = vec![AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::Model {
                id,
                name: Some(model_cache_name(&provider, &model.model_name)),
                previous_name: None,
            },
        )];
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
        effects.push(AdminMutationEffect::event(model_mutation_event(
            "delete", &model,
        )));

        self.run_post_commit_effects(effects).await;

        Ok(())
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
    ) -> Result<T, ModelAdminError>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, ModelAdminError>> + Send + 'static,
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
                } => ModelAdminError::RuntimeSync {
                    receipt: ModelAdminCommitReceipt {
                        resource_kind: committed_resource.resource_kind,
                        resource_id: committed_resource.resource_id,
                        revision: committed_resource.revision,
                    },
                },
                AdminCatalogWriteError::Internal(_) => ModelAdminError::Internal,
            })
    }
}

fn model_cache_name(provider: &Provider, model_name: &str) -> AdminModelCacheName {
    AdminModelCacheName::new(provider.provider_key.clone(), model_name.to_string())
}

fn model_rate_card_effects(
    action: &'static str,
    model: &Model,
    provider: &Provider,
    receipt: ModelRateCardBindingWriteReceipt,
) -> Vec<AdminMutationEffect> {
    let mut effects = Vec::new();
    if receipt.binding_changed {
        effects.push(AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::Model {
                id: model.id,
                name: Some(model_cache_name(provider, &model.model_name)),
                previous_name: None,
            },
        ));
    }
    let mut rate_card_ids = BTreeSet::new();
    if receipt.binding_changed {
        rate_card_ids.extend(receipt.previous_rate_card_id);
        rate_card_ids.extend(receipt.rate_card_id);
    }
    if let Some(card_receipt) = receipt.card_receipt {
        rate_card_ids.insert(card_receipt.rate_card_id);
        if let Some(version_id) = card_receipt.version_id {
            effects.push(AdminMutationEffect::catalog_invalidation(
                AdminCatalogInvalidation::PublishedRateCardVersion { version_id },
            ));
        }
    }
    effects.extend(rate_card_ids.into_iter().map(|rate_card_id| {
        AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::RateCardTimeline {
            rate_card_id,
        })
    }));
    effects.push(AdminMutationEffect::event(model_rate_card_mutation_event(
        action, receipt,
    )));
    effects
}

fn model_rate_card_mutation_event(
    action: &'static str,
    receipt: ModelRateCardBindingWriteReceipt,
) -> AdminMutationEvent {
    let event_name = match action {
        "bind" => "manager.model_rate_card_bound",
        "unbind" => "manager.model_rate_card_unbound",
        "quick_create_and_bind" => "manager.model_rate_card_quick_created_and_bound",
        "publish_and_bind" => "manager.model_rate_card_draft_published_and_bound",
        _ => unreachable!("unsupported Model Rate Card event action: {action}"),
    };
    let mut fields = vec![
        AdminMutationEventField::new("action", action),
        AdminMutationEventField::new("model_id", receipt.model_id),
        AdminMutationEventField::new("binding_changed", receipt.binding_changed),
        AdminMutationEventField::new(
            "no_effective_version_warning",
            receipt.no_effective_version_warning,
        ),
    ];
    fields.extend(AdminMutationEventField::optional(
        "previous_rate_card_id",
        receipt.previous_rate_card_id,
    ));
    fields.extend(AdminMutationEventField::optional(
        "rate_card_id",
        receipt.rate_card_id,
    ));
    fields.extend(AdminMutationEventField::optional(
        "binding_revision",
        receipt.binding_revision,
    ));
    if let Some(card_receipt) = receipt.card_receipt {
        fields.push(AdminMutationEventField::new(
            "card_revision",
            card_receipt.card_revision,
        ));
        fields.extend(AdminMutationEventField::optional(
            "version_id",
            card_receipt.version_id,
        ));
        fields.extend(AdminMutationEventField::optional(
            "version_revision",
            card_receipt.version_revision,
        ));
        fields.extend(AdminMutationEventField::optional(
            "effective_from",
            card_receipt.effective_from,
        ));
    }
    AdminMutationEvent::with_fields(event_name, fields)
}

fn model_mutation_event(action: &'static str, model: &Model) -> AdminMutationEvent {
    let event_name = match action {
        "create" => "manager.model_created",
        "update" => "manager.model_updated",
        "delete" => "manager.model_deleted",
        _ => unreachable!("unsupported model event action: {action}"),
    };

    let fields = vec![
        AdminMutationEventField::new("action", action),
        AdminMutationEventField::new("model_id", model.id),
        AdminMutationEventField::new("provider_id", model.provider_id),
        AdminMutationEventField::new("is_enabled", model.is_enabled),
    ];
    AdminMutationEvent::with_fields(event_name, fields)
}

fn model_source_config_mutation_event(
    action: &'static str,
    model: &Model,
    config: &ModelSourceConfig,
) -> AdminMutationEvent {
    let event_name = match action {
        "create" => "manager.model_source_config_created",
        "replace" => "manager.model_source_config_replaced",
        _ => unreachable!("unsupported model source config event action: {action}"),
    };
    let mut fields = vec![
        AdminMutationEventField::new("action", action),
        AdminMutationEventField::new("model_id", model.id),
        AdminMutationEventField::new("provider_id", model.provider_id),
        AdminMutationEventField::new("source_selection_mode", &config.source_selection_mode),
        AdminMutationEventField::new("binding_count", config.bindings.len()),
    ];
    fields.extend(AdminMutationEventField::optional(
        "default_upstream_source_id",
        config
            .bindings
            .iter()
            .find(|binding| binding.is_default)
            .map(|binding| binding.source_id),
    ));
    AdminMutationEvent::with_fields(event_name, fields)
}

#[cfg(test)]
mod tests;
