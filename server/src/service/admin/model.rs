use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use serde::Serialize;

use crate::controller::BaseError;
use crate::cost::rate_card::{
    BindingExpectation, CurrencyCode, PriceBandCandidate, PriceItemCandidate,
    RateCardConfigCandidate, Revision, validate_card_metadata,
};
use crate::database::model::{Model, UpdateModelData};
use crate::database::model_source_binding::{
    ModelSourceConfig, get_config as get_model_source_config, list_visible_by_model_ids,
    replace_for_model as replace_model_source_config,
};
use crate::database::provider::Provider;
use crate::database::rate_card::RateCardRepository;
use crate::database::rate_card_lifecycle::{
    ModelRateCardBindingWriteReceipt, PublishDraftAndBindInput,
    QuickCreatePublishedRateCardAndBindInput, RateCardLifecycleError, RateCardLifecycleRepository,
    RateCardMissingTarget, SetModelRateCardBindingInput, UnbindModelRateCardInput,
};
use crate::database::request_patch::RequestPatchVariantRepository;
use crate::database::runtime::DatabaseRuntime;
use crate::database::upstream_source::UpstreamSource;
use crate::schema::enum_def::{
    BillingMode, DownstreamProtocol, ModelKind, UpstreamProfileType, UpstreamProtocol,
};
use crate::service::cache::types::{CacheModel, CacheModelSourceBinding, CacheProvider};
use crate::service::source_selector::{
    SourceSelectionTraceEntry, select_source, upstream_wire_family,
};
use crate::usage::UsageMeter;
use crate::utils::ID_GENERATOR;

use super::audit::{AdminAuditEvent, AdminAuditField};
use super::mutation::{
    AdminCatalogInvalidation, AdminModelCacheName, AdminMutationEffect, AdminMutationRunner,
};
use super::rate_card::{
    RateCardAdminError, RateCardAdminService, RateCardDetail, RateCardVersionSummary,
    RateCardWarning, project_summary,
};

#[derive(Debug, Clone)]
pub struct CreateModelInput {
    pub provider_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
}

fn map_binding_model_load_error(model_id: i64, error: BaseError) -> RateCardAdminError {
    match error {
        BaseError::ParamInvalid(_) | BaseError::NotFound(_) => RateCardAdminError::Lifecycle(
            RateCardLifecycleError::NotFound(RateCardMissingTarget::Model(model_id)),
        ),
        error => RateCardAdminError::Database {
            operation: "load Model for Rate Card binding",
            message: format!("{error:?}"),
        },
    }
}

#[derive(Debug, Clone)]
pub struct UpdateModelInput {
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSourceBindingSummary {
    pub source_id: i64,
    pub is_default: bool,
    pub profile_type: UpstreamProfileType,
    pub is_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSourceConfigSummary {
    pub source_selection_mode: String,
    pub bindings: Vec<ModelSourceBindingSummary>,
    pub declared_source_count: usize,
    pub enabled_source_count: usize,
    pub model_default_source_id: Option<i64>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSourceProtocolExplain {
    pub downstream_protocol: DownstreamProtocol,
    pub selection_status: String,
    pub source_id: Option<i64>,
    pub profile_type: Option<UpstreamProfileType>,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub selection_reason: Option<String>,
    pub transform_required: Option<bool>,
    pub decision_trace: Vec<SourceSelectionTraceEntry>,
    pub failure_reason: Option<String>,
    pub generation_execution_status: String,
    pub generation_execution_reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSourceExplain {
    pub model_id: i64,
    pub provider_id: i64,
    pub source_selection_mode: String,
    pub provider_enabled: bool,
    pub model_enabled: bool,
    pub declared_source_count: usize,
    pub enabled_source_count: usize,
    pub model_default_source_id: Option<i64>,
    pub warnings: Vec<String>,
    pub protocols: Vec<ModelSourceProtocolExplain>,
}

#[derive(Debug, Clone)]
pub struct SetModelRateCardCommand {
    pub model_id: i64,
    pub rate_card_id: i64,
    pub expected_binding: BindingExpectation,
    pub allow_no_effective_version: bool,
}

#[derive(Debug, Clone)]
pub struct UnbindModelRateCardCommand {
    pub model_id: i64,
    pub expected_binding: BindingExpectation,
}

#[derive(Debug, Clone)]
pub struct QuickCreateRateCardAndBindCommand {
    pub model_id: i64,
    pub expected_binding: BindingExpectation,
    pub name: String,
    pub description: Option<String>,
    pub currency_code: String,
    pub uncached_input_amount_picos: i64,
    pub output_amount_picos: i64,
    pub cache_write_amount_picos: Option<i64>,
    pub cache_read_amount_picos: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct PublishRateCardDraftAndBindCommand {
    pub model_id: i64,
    pub rate_card_id: i64,
    pub expected_card_revision: i64,
    pub expected_draft_revision: i64,
    pub expected_binding: BindingExpectation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelRateCardWarning {
    NoEffectiveVersion,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelRateCardBindingSummary {
    pub rate_card_id: i64,
    pub revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelRateCardMutationResult {
    pub model_id: i64,
    pub previous_rate_card_id: Option<i64>,
    pub binding: Option<ModelRateCardBindingSummary>,
    pub binding_changed: bool,
    pub warnings: Vec<ModelRateCardWarning>,
    pub rate_card: Option<RateCardDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelRateCardSummary {
    pub rate_card_id: i64,
    pub binding_revision: i64,
    pub name: String,
    pub currency_code: String,
    pub state: crate::cost::rate_card::CardState,
    pub current_version: Option<RateCardVersionSummary>,
    pub next_future_version: Option<RateCardVersionSummary>,
    pub warnings: Vec<RateCardWarning>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelBillingReadiness {
    Free,
    MeteredReady,
    RateCardNotReady,
    FxNotReady,
}

pub const fn project_model_billing_readiness(
    billing_mode: BillingMode,
    rate_card_ready: bool,
    global_fx_ready: bool,
) -> ModelBillingReadiness {
    match (billing_mode, rate_card_ready, global_fx_ready) {
        (BillingMode::Free, _, _) => ModelBillingReadiness::Free,
        (BillingMode::Metered, false, _) => ModelBillingReadiness::RateCardNotReady,
        (BillingMode::Metered, true, false) => ModelBillingReadiness::FxNotReady,
        (BillingMode::Metered, true, true) => ModelBillingReadiness::MeteredReady,
    }
}

pub const MODEL_RATE_CARD_SUMMARY_QUERY_COUNT: usize = 7;

#[derive(Debug, Clone)]
pub struct ModelSourceSnapshotOwner {
    pub model_id: i64,
    pub provider_id: i64,
    pub model_kind: ModelKind,
    pub source_selection_mode: String,
}

pub async fn load_cache_model_snapshots(
    database: &DatabaseRuntime,
    models: &[Model],
) -> Result<HashMap<i64, CacheModel>, BaseError> {
    let model_ids = models.iter().map(|model| model.id).collect::<Vec<_>>();
    let bindings_by_model = list_visible_by_model_ids(database, &model_ids).await?;
    let rate_card_bindings =
        RateCardRepository::load_bindings_for_models(database, &model_ids).await?;
    Ok(models
        .iter()
        .map(|model| {
            let source_bindings = bindings_by_model
                .get(&model.id)
                .into_iter()
                .flatten()
                .map(|binding| CacheModelSourceBinding {
                    source_id: binding.source_id,
                    is_default: binding.is_default,
                })
                .collect();
            (
                model.id,
                CacheModel {
                    id: model.id,
                    provider_id: model.provider_id,
                    model_name: model.model_name.clone(),
                    real_model_name: model.real_model_name.clone(),
                    model_kind: model.model_kind,
                    billing_mode: model.billing_mode,
                    source_selection_mode: model.source_selection_mode.clone(),
                    source_bindings,
                    rate_card_binding: rate_card_bindings.get(&model.id).map(|binding| {
                        crate::service::cache::types::CacheModelRateCardBinding {
                            rate_card_id: binding.rate_card_id,
                            revision: binding.revision.get(),
                        }
                    }),
                    is_enabled: model.is_enabled,
                },
            )
        })
        .collect())
}

pub async fn load_model_source_config_summaries(
    database: &DatabaseRuntime,
    owners: &[ModelSourceSnapshotOwner],
) -> Result<HashMap<i64, ModelSourceConfigSummary>, BaseError> {
    if owners.is_empty() {
        return Ok(HashMap::new());
    }

    let models = owners
        .iter()
        .map(|owner| Model {
            id: owner.model_id,
            provider_id: owner.provider_id,
            model_name: String::new(),
            real_model_name: None,
            model_kind: owner.model_kind,
            source_selection_mode: owner.source_selection_mode.clone(),
            billing_mode: BillingMode::Metered,
            deleted_at: None,
            is_enabled: true,
            created_at: 0,
            updated_at: 0,
        })
        .collect::<Vec<_>>();
    let snapshots = load_cache_model_snapshots(database, &models).await?;
    let providers = Provider::list_all(database)
        .await?
        .into_iter()
        .map(|aggregate| (aggregate.id, CacheProvider::from(aggregate)))
        .collect::<HashMap<_, _>>();

    owners
        .iter()
        .map(|owner| {
            let provider = providers.get(&owner.provider_id).ok_or_else(|| {
                BaseError::DatabaseFatal(Some(format!(
                    "provider {} for model {} was not found while loading source config",
                    owner.provider_id, owner.model_id
                )))
            })?;
            let model = snapshots.get(&owner.model_id).ok_or_else(|| {
                BaseError::DatabaseFatal(Some(format!(
                    "model {} source snapshot was not loaded",
                    owner.model_id
                )))
            })?;
            Ok((
                owner.model_id,
                build_model_source_config_summary(provider, model),
            ))
        })
        .collect()
}

pub fn build_model_source_config_summary(
    provider: &CacheProvider,
    model: &CacheModel,
) -> ModelSourceConfigSummary {
    let mut warnings = BTreeSet::new();
    let explicit = model.source_selection_mode == "EXPLICIT";
    let inherit = model.source_selection_mode == "INHERIT_ALL";
    if !explicit && !inherit {
        warnings.insert("invalid_mode_binding_state".to_string());
    }
    if inherit && !model.source_bindings.is_empty() {
        warnings.insert("invalid_mode_binding_state".to_string());
    }

    let source_by_id = provider
        .upstream_sources
        .iter()
        .map(|source| (source.id, source))
        .collect::<HashMap<_, _>>();
    let declared_sources = if inherit {
        provider.upstream_sources.iter().collect::<Vec<_>>()
    } else {
        model
            .source_bindings
            .iter()
            .filter_map(|binding| source_by_id.get(&binding.source_id).copied())
            .collect::<Vec<_>>()
    };
    if explicit && model.source_bindings.is_empty() {
        warnings.insert("explicit_empty".to_string());
    }
    if declared_sources.is_empty() && !explicit {
        warnings.insert("no_visible_source".to_string());
    }

    let enabled_source_count = declared_sources
        .iter()
        .filter(|source| source.is_enabled)
        .count();
    if !declared_sources.is_empty() && enabled_source_count == 0 {
        warnings.insert("no_enabled_source".to_string());
    }

    let model_default_source_id = if explicit {
        model
            .source_bindings
            .iter()
            .find(|binding| binding.is_default)
            .map(|binding| binding.source_id)
    } else {
        None
    };
    if let Some(default_source_id) = model_default_source_id {
        if source_by_id
            .get(&default_source_id)
            .is_some_and(|source| !source.is_enabled)
        {
            warnings.insert("model_default_unavailable".to_string());
        }
    }

    let bindings = if explicit {
        model
            .source_bindings
            .iter()
            .filter_map(|binding| {
                source_by_id
                    .get(&binding.source_id)
                    .map(|source| ModelSourceBindingSummary {
                        source_id: binding.source_id,
                        is_default: binding.is_default,
                        profile_type: source.profile_type,
                        is_enabled: source.is_enabled,
                    })
            })
            .collect()
    } else {
        Vec::new()
    };

    ModelSourceConfigSummary {
        source_selection_mode: model.source_selection_mode.clone(),
        bindings,
        declared_source_count: declared_sources.len(),
        enabled_source_count,
        model_default_source_id,
        warnings: warnings.into_iter().collect(),
    }
}

pub fn build_model_source_explain(
    provider: &CacheProvider,
    model: &CacheModel,
) -> ModelSourceExplain {
    let summary = build_model_source_config_summary(provider, model);
    let protocols = DownstreamProtocol::ALL
        .into_iter()
        .map(|downstream_protocol| {
            match select_source(provider, model, downstream_protocol) {
                Ok(selection) => ModelSourceProtocolExplain {
                    downstream_protocol,
                    selection_status: "selected".to_string(),
                    source_id: Some(selection.source.id),
                    profile_type: Some(selection.source.profile_type),
                    upstream_protocol: Some(upstream_wire_family(&selection.source)),
                    selection_reason: Some(selection.reason.as_key().to_string()),
                    transform_required: Some(selection.transform_required),
                    decision_trace: selection.trace,
                    failure_reason: None,
                    generation_execution_status: "runtime_validation_required".to_string(),
                    generation_execution_reason: "Gateway Materializer, credential, Circuit, and upstream checks run after Source selection and do not participate in selection.".to_string(),
                },
                Err(error) => ModelSourceProtocolExplain {
                    downstream_protocol,
                    selection_status: "unselectable".to_string(),
                    source_id: None,
                    profile_type: None,
                    upstream_protocol: None,
                    selection_reason: None,
                    transform_required: None,
                    decision_trace: error.trace,
                    failure_reason: Some(error.failure.as_key().to_string()),
                    generation_execution_status: "not_reached".to_string(),
                    generation_execution_reason: "Source selection failed before gateway generation execution could be evaluated.".to_string(),
                },
            }
        })
        .collect();

    ModelSourceExplain {
        model_id: model.id,
        provider_id: model.provider_id,
        source_selection_mode: summary.source_selection_mode.clone(),
        provider_enabled: provider.is_enabled,
        model_enabled: model.is_enabled,
        declared_source_count: summary.declared_source_count,
        enabled_source_count: summary.enabled_source_count,
        model_default_source_id: summary.model_default_source_id,
        warnings: summary.warnings,
        protocols,
    }
}

pub struct ModelAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl ModelAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn create_model(&self, input: CreateModelInput) -> Result<Model, BaseError> {
        self.create_model_with_source_config(input, None).await
    }

    pub async fn create_model_with_source_config(
        &self,
        input: CreateModelInput,
        source_config: Option<ModelSourceConfig>,
    ) -> Result<Model, BaseError> {
        let database = self.mutation_runner.database();
        let provider = Provider::get_by_id(&database, input.provider_id).await?;
        let created = Model::create_with_source_config(
            &database,
            input.provider_id,
            &input.model_name,
            input.real_model_name.as_deref(),
            input.model_kind,
            input.billing_mode,
            input.is_enabled,
            source_config.as_ref(),
        )
        .await?;
        let committed_source_config = source_config
            .clone()
            .unwrap_or_else(ModelSourceConfig::inherit_all);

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
            AdminMutationEffect::audit(model_audit_event("create", &created)),
            AdminMutationEffect::audit(model_source_config_audit_event(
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
    ) -> Result<ModelSourceConfig, BaseError> {
        let database = self.mutation_runner.database();
        Ok(get_model_source_config(&database, model_id).await?)
    }

    pub async fn load_rate_card_summaries(
        &self,
        model_ids: &[i64],
    ) -> Result<HashMap<i64, ModelRateCardSummary>, BaseError> {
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
                    BaseError::DatabaseFatal(Some(format!(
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
    ) -> Result<ModelSourceConfigSummary, BaseError> {
        let database = self.mutation_runner.database();
        let model = Model::get_by_id(&database, model_id).await?;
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
            BaseError::DatabaseFatal(Some(format!(
                "source config summary for model {} was not loaded",
                model.id
            )))
        })
    }

    pub async fn explain_model_source_config(
        &self,
        model_id: i64,
    ) -> Result<ModelSourceExplain, BaseError> {
        let database = self.mutation_runner.database();
        let model = Model::get_by_id(&database, model_id).await?;
        let provider = Provider::get_by_id(&database, model.provider_id).await?;
        let cache_provider = CacheProvider::from(provider);
        let cache_model = load_cache_model_snapshots(&database, std::slice::from_ref(&model))
            .await?
            .remove(&model.id)
            .ok_or_else(|| {
                BaseError::DatabaseFatal(Some(format!(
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
    ) -> Result<ModelSourceConfig, BaseError> {
        let database = self.mutation_runner.database();
        let model = Model::get_by_id(&database, model_id).await?;
        let provider = Provider::get_by_id(&database, model.provider_id).await?;
        let reactivated_source_ids = if source_config.source_selection_mode == "EXPLICIT" {
            source_config
                .bindings
                .iter()
                .map(|binding| binding.source_id)
                .collect::<Vec<_>>()
        } else if source_config.source_selection_mode == "INHERIT_ALL" {
            UpstreamSource::list_active_by_provider_id(&database, provider.id)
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
        let replaced = replace_model_source_config(&database, model_id, &source_config).await?;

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
            AdminMutationEffect::audit(model_source_config_audit_event(
                "replace", &model, &replaced,
            )),
        ])
        .await;

        Ok(replaced)
    }

    pub async fn update_model(&self, id: i64, input: UpdateModelInput) -> Result<Model, BaseError> {
        let database = self.mutation_runner.database();
        let existing = Model::get_by_id(&database, id).await?;
        let provider = Provider::get_by_id(&database, existing.provider_id).await?;
        let updated = Model::update(
            &database,
            id,
            &UpdateModelData {
                model_name: Some(input.model_name),
                real_model_name: Some(input.real_model_name),
                billing_mode: Some(input.billing_mode),
                is_enabled: Some(input.is_enabled),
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
            AdminMutationEffect::audit(model_audit_event("update", &updated)),
        ])
        .await;

        Ok(updated)
    }

    pub async fn set_rate_card_binding(
        &self,
        command: SetModelRateCardCommand,
    ) -> Result<ModelRateCardMutationResult, RateCardAdminError> {
        let (model, provider) = self.binding_invalidation_identity(command.model_id).await?;
        let receipt = RateCardLifecycleRepository::set_model_binding(
            &self.mutation_runner.database(),
            SetModelRateCardBindingInput {
                model_id: command.model_id,
                rate_card_id: command.rate_card_id,
                expected_binding: command.expected_binding,
                allow_no_effective_version: command.allow_no_effective_version,
            },
        )
        .await?;
        self.finish_rate_card_mutation("bind", &model, &provider, receipt)
            .await
    }

    pub async fn unbind_rate_card(
        &self,
        command: UnbindModelRateCardCommand,
    ) -> Result<ModelRateCardMutationResult, RateCardAdminError> {
        let (model, provider) = self.binding_invalidation_identity(command.model_id).await?;
        let receipt = RateCardLifecycleRepository::unbind_model(
            &self.mutation_runner.database(),
            UnbindModelRateCardInput {
                model_id: command.model_id,
                expected_binding: command.expected_binding,
            },
        )
        .await?;
        self.finish_rate_card_mutation("unbind", &model, &provider, receipt)
            .await
    }

    pub async fn quick_create_rate_card_and_bind(
        &self,
        command: QuickCreateRateCardAndBindCommand,
    ) -> Result<ModelRateCardMutationResult, RateCardAdminError> {
        let (model, provider) = self.binding_invalidation_identity(command.model_id).await?;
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
        let receipt = RateCardLifecycleRepository::quick_create_published_and_bind(
            &self.mutation_runner.database(),
            QuickCreatePublishedRateCardAndBindInput {
                model_id: command.model_id,
                expected_binding: command.expected_binding,
                rate_card_id: ID_GENERATOR.generate_id(),
                version_id: ID_GENERATOR.generate_id(),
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
        self.finish_rate_card_mutation("quick_create_and_bind", &model, &provider, receipt)
            .await
    }

    pub async fn publish_rate_card_draft_and_bind(
        &self,
        command: PublishRateCardDraftAndBindCommand,
    ) -> Result<ModelRateCardMutationResult, RateCardAdminError> {
        let (model, provider) = self.binding_invalidation_identity(command.model_id).await?;
        let receipt = RateCardLifecycleRepository::publish_draft_and_bind(
            &self.mutation_runner.database(),
            PublishDraftAndBindInput {
                model_id: command.model_id,
                rate_card_id: command.rate_card_id,
                expected_card_revision: Revision::new(command.expected_card_revision)?,
                expected_draft_revision: Revision::new(command.expected_draft_revision)?,
                expected_binding: command.expected_binding,
            },
        )
        .await?;
        self.finish_rate_card_mutation("publish_and_bind", &model, &provider, receipt)
            .await
    }

    async fn binding_invalidation_identity(
        &self,
        model_id: i64,
    ) -> Result<(Model, Provider), RateCardAdminError> {
        let database = self.mutation_runner.database();
        let model = Model::get_by_id(&database, model_id)
            .await
            .map_err(|error| map_binding_model_load_error(model_id, error))?;
        let provider = Provider::get_by_id(&database, model.provider_id)
            .await
            .map_err(|error| RateCardAdminError::Database {
                operation: "load Model provider for Rate Card binding",
                message: format!("{error:?}"),
            })?
            .provider;
        Ok((model, provider))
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

    pub async fn delete_model(&self, id: i64) -> Result<(), BaseError> {
        let database = self.mutation_runner.database();
        let model = Model::get_by_id(&database, id).await?;
        let provider = Provider::get_by_id(&database, model.provider_id).await?;
        let delete_result = Model::delete_with_dependents(&database, id).await?;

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
        effects.push(AdminMutationEffect::audit(model_audit_event(
            "delete", &model,
        )));

        self.run_post_commit_effects(effects).await;

        Ok(())
    }

    async fn run_post_commit_effects(&self, effects: Vec<AdminMutationEffect>) {
        let _ = self.mutation_runner.execute(&effects).await;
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
    effects.push(AdminMutationEffect::audit(model_rate_card_audit_event(
        action, receipt,
    )));
    effects
}

fn model_rate_card_audit_event(
    action: &'static str,
    receipt: ModelRateCardBindingWriteReceipt,
) -> AdminAuditEvent {
    let event_name = match action {
        "bind" => "manager.model_rate_card_bound",
        "unbind" => "manager.model_rate_card_unbound",
        "quick_create_and_bind" => "manager.model_rate_card_quick_created_and_bound",
        "publish_and_bind" => "manager.model_rate_card_draft_published_and_bound",
        _ => unreachable!("unsupported Model Rate Card audit action: {action}"),
    };
    let mut fields = vec![
        AdminAuditField::new("action", action),
        AdminAuditField::new("model_id", receipt.model_id),
        AdminAuditField::new("binding_changed", receipt.binding_changed),
        AdminAuditField::new(
            "no_effective_version_warning",
            receipt.no_effective_version_warning,
        ),
    ];
    fields.extend(AdminAuditField::optional(
        "previous_rate_card_id",
        receipt.previous_rate_card_id,
    ));
    fields.extend(AdminAuditField::optional(
        "rate_card_id",
        receipt.rate_card_id,
    ));
    fields.extend(AdminAuditField::optional(
        "binding_revision",
        receipt.binding_revision,
    ));
    if let Some(card_receipt) = receipt.card_receipt {
        fields.push(AdminAuditField::new(
            "card_revision",
            card_receipt.card_revision,
        ));
        fields.extend(AdminAuditField::optional(
            "version_id",
            card_receipt.version_id,
        ));
        fields.extend(AdminAuditField::optional(
            "version_revision",
            card_receipt.version_revision,
        ));
        fields.extend(AdminAuditField::optional(
            "effective_from",
            card_receipt.effective_from,
        ));
    }
    AdminAuditEvent::with_fields(event_name, fields)
}

fn model_audit_event(action: &'static str, model: &Model) -> AdminAuditEvent {
    let event_name = match action {
        "create" => "manager.model_created",
        "update" => "manager.model_updated",
        "delete" => "manager.model_deleted",
        _ => unreachable!("unsupported model audit action: {action}"),
    };

    let mut fields = vec![
        AdminAuditField::new("action", action),
        AdminAuditField::new("model_id", model.id),
        AdminAuditField::new("provider_id", model.provider_id),
        AdminAuditField::new("model_name", &model.model_name),
        AdminAuditField::new("is_enabled", model.is_enabled),
    ];
    fields.extend(AdminAuditField::optional(
        "real_model_name",
        model.real_model_name.as_deref(),
    ));
    AdminAuditEvent::with_fields(event_name, fields)
}

fn model_source_config_audit_event(
    action: &'static str,
    model: &Model,
    config: &ModelSourceConfig,
) -> AdminAuditEvent {
    let event_name = match action {
        "create" => "manager.model_source_config_created",
        "replace" => "manager.model_source_config_replaced",
        _ => unreachable!("unsupported model source config audit action: {action}"),
    };
    let mut fields = vec![
        AdminAuditField::new("action", action),
        AdminAuditField::new("model_id", model.id),
        AdminAuditField::new("provider_id", model.provider_id),
        AdminAuditField::new("source_selection_mode", &config.source_selection_mode),
        AdminAuditField::new("binding_count", config.bindings.len()),
    ];
    fields.extend(AdminAuditField::optional(
        "default_source_id",
        config
            .bindings
            .iter()
            .find(|binding| binding.is_default)
            .map(|binding| binding.source_id),
    ));
    AdminAuditEvent::with_fields(event_name, fields)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::cost::rate_card::{
        CardState, CurrencyCode, RateCardConfigCandidate, VersionState, validate_card_metadata,
    };
    use crate::database::TestDatabase;
    use crate::database::model_source_binding::{ModelSourceBindingInput, ModelSourceConfig};
    use crate::database::provider::{NewProvider, Provider};
    use crate::database::rate_card::{
        CreateEmptyRateCardInput, RateCardListFilter, RateCardRepository,
    };
    use crate::database::request_patch::{
        RequestPatchRuleInput, RequestPatchVariantInput, RequestPatchVariantRepository,
    };
    use crate::database::upstream_source::{NewUpstreamSource, UpstreamSource};
    use crate::schema::enum_def::{
        ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, UpstreamProfileType,
    };
    use crate::service::cache::repository::FailingCacheRepository;
    use crate::service::catalog::CatalogService;

    use super::super::rate_card::{RateCardAdminService, ReplaceRateCardDraftCommand};

    #[test]
    fn manager_model_billing_readiness_is_server_owned_and_closed() {
        assert_eq!(
            project_model_billing_readiness(BillingMode::Free, false, false),
            ModelBillingReadiness::Free
        );
        assert_eq!(
            project_model_billing_readiness(BillingMode::Free, true, true),
            ModelBillingReadiness::Free
        );
        assert_eq!(
            project_model_billing_readiness(BillingMode::Metered, false, true),
            ModelBillingReadiness::RateCardNotReady
        );
        assert_eq!(
            project_model_billing_readiness(BillingMode::Metered, true, false),
            ModelBillingReadiness::FxNotReady
        );
        assert_eq!(
            project_model_billing_readiness(BillingMode::Metered, true, true),
            ModelBillingReadiness::MeteredReady
        );
        assert_eq!(
            serde_json::to_value(ModelBillingReadiness::Free).unwrap(),
            serde_json::json!("FREE")
        );
        assert_eq!(
            serde_json::to_value(ModelBillingReadiness::MeteredReady).unwrap(),
            serde_json::json!("METERED_READY")
        );
        assert_eq!(
            serde_json::to_value(ModelBillingReadiness::RateCardNotReady).unwrap(),
            serde_json::json!("RATE_CARD_NOT_READY")
        );
        assert_eq!(
            serde_json::to_value(ModelBillingReadiness::FxNotReady).unwrap(),
            serde_json::json!("FX_NOT_READY")
        );
    }

    #[test]
    fn binding_model_preflight_preserves_database_failures() {
        assert!(matches!(
            map_binding_model_load_error(
                41,
                BaseError::ParamInvalid(Some("Model with id 41 not found".to_string())),
            ),
            RateCardAdminError::Lifecycle(RateCardLifecycleError::NotFound(
                RateCardMissingTarget::Model(41)
            ))
        ));

        let error = map_binding_model_load_error(
            41,
            BaseError::DatabaseFatal(Some("pool timed out".to_string())),
        );
        match error {
            RateCardAdminError::Database { operation, message } => {
                assert_eq!(operation, "load Model for Rate Card binding");
                assert!(message.contains("pool timed out"));
            }
            error => panic!("database failure was misclassified: {error:?}"),
        }
    }

    fn provider_input() -> NewProvider {
        NewProvider {
            id: 8101,
            provider_key: "admin-provider".to_string(),
            name: "Admin Provider".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        }
    }

    fn source_input() -> NewUpstreamSource {
        NewUpstreamSource {
            id: 8102,
            provider_id: 8101,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://admin.example.com/v1".to_string(),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        }
    }

    fn explicit_config() -> ModelSourceConfig {
        ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
            source_id: 8102,
            is_default: true,
        }])
    }

    async fn seed_admin_model_rate_card_binding(
        database: &TestDatabase,
        card_id: i64,
        draft_id: i64,
    ) -> Model {
        let runtime = database.runtime();
        Provider::create(&runtime, &provider_input(), &source_input())
            .await
            .unwrap();
        let model = Model::create(
            &runtime,
            8101,
            "rate-card-bound-model",
            None,
            crate::schema::enum_def::ModelKind::Chat,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .unwrap();
        RateCardRepository::create_empty(
            &runtime,
            CreateEmptyRateCardInput {
                rate_card_id: card_id,
                draft_version_id: draft_id,
                metadata: validate_card_metadata("Admin model cleanup", None).unwrap(),
                model_kind: crate::schema::enum_def::ModelKind::Chat,
                currency: CurrencyCode::parse("USD").unwrap(),
                created_at: 1,
            },
        )
        .await
        .unwrap();
        database
            .execute_sqlite_batch(format!(
                "INSERT INTO model_rate_card_binding (
                    model_id, rate_card_id, revision, created_at, updated_at
                 ) VALUES ({}, {card_id}, 0, 1, 1);",
                model.id
            ))
            .await
            .unwrap();
        model
    }

    #[tokio::test]
    async fn admin_model_source_config_is_atomic_and_core_update_preserves_it() {
        let db = TestDatabase::new_sqlite_default("admin-model-source-config.sqlite").await;
        let database = db.runtime();
        (async {
            Provider::create(&database, &provider_input(), &source_input())
                .await
                .expect("provider should seed");
            let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
            let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
            let service = ModelAdminService::new(Arc::clone(&runner));

            let model = service
                .create_model_with_source_config(
                    CreateModelInput {
                        provider_id: 8101,
                        model_name: "admin-model".to_string(),
                        real_model_name: None,
                        model_kind: crate::schema::enum_def::ModelKind::Chat,
                        billing_mode: crate::schema::enum_def::BillingMode::Metered,
                        is_enabled: true,
                    },
                    Some(explicit_config()),
                )
                .await
                .expect("model create should commit with source config");
            assert_eq!(
                service
                    .get_model_source_config(model.id)
                    .await
                    .expect("source config should load"),
                explicit_config()
            );
            let cached_before = catalog
                .get_model_by_id(model.id)
                .await
                .expect("model cache should load")
                .expect("created model should be cacheable");
            assert_eq!(
                cached_before.source_selection_mode, "EXPLICIT",
                "cache should include the committed source mode"
            );

            service
                .update_model(
                    model.id,
                    UpdateModelInput {
                        model_name: "admin-model-renamed".to_string(),
                        real_model_name: None,
                        billing_mode: crate::schema::enum_def::BillingMode::Metered,
                        is_enabled: true,
                    },
                )
                .await
                .expect("core update should commit");
            assert_eq!(
                service
                    .get_model_source_config(model.id)
                    .await
                    .expect("source config should remain"),
                explicit_config()
            );

            service
                .replace_model_source_config(model.id, ModelSourceConfig::inherit_all())
                .await
                .expect("source config replacement should commit");
            let cached_after = catalog
                .get_model_by_id(model.id)
                .await
                .expect("invalidated model cache should reload")
                .expect("model should remain cacheable");
            assert_eq!(
                cached_after.source_selection_mode, "INHERIT_ALL",
                "source config replacement must invalidate the model snapshot"
            );
            assert_eq!(
                service
                    .get_model_source_config(model.id)
                    .await
                    .expect("replaced config should load"),
                ModelSourceConfig::inherit_all()
            );
            let audit_events = runner.drain_audit_events();
            let source_config_event = audit_events
                .iter()
                .find(|event| event.event_name() == "manager.model_source_config_replaced")
                .expect("source config replacement should be audited");
            for (key, value) in [
                ("model_id", model.id.to_string()),
                ("provider_id", "8101".to_string()),
                ("source_selection_mode", "INHERIT_ALL".to_string()),
                ("binding_count", "0".to_string()),
            ] {
                assert!(
                    source_config_event
                        .fields()
                        .iter()
                        .any(|field| field.key() == key && field.value() == value)
                );
            }
            assert!(
                !source_config_event
                    .fields()
                    .iter()
                    .any(|field| field.key() == "endpoint" || field.key() == "api_key")
            );
        })
        .await;
    }

    #[tokio::test]
    async fn inherit_all_rejects_dormant_model_variant_without_effective_suffix_rules() {
        let db =
            TestDatabase::new_sqlite_default("admin-model-inherit-all-request-patch.sqlite").await;
        let database = db.runtime();
        (async {
            Provider::create(&database, &provider_input(), &source_input())
                .await
                .expect("provider should seed");
            let second_source = UpstreamSource::create(
                &database,
                &NewUpstreamSource {
                    id: 8103,
                    provider_id: 8101,
                    profile_type: UpstreamProfileType::Anthropic,
                    base_url: "https://secondary.example.com/v1".to_string(),
                    use_proxy: false,
                    is_enabled: true,
                    is_default: false,
                    created_at: 1,
                    updated_at: 1,
                    ..NewUpstreamSource::test_defaults(UpstreamProfileType::Anthropic)
                },
            )
            .await
            .expect("second Source should seed");
            let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
            let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
            let service = ModelAdminService::new(Arc::clone(&runner));
            let model = service
                .create_model_with_source_config(
                    CreateModelInput {
                        provider_id: 8101,
                        model_name: "inherit-all-model".to_string(),
                        real_model_name: None,
                        model_kind: crate::schema::enum_def::ModelKind::Chat,
                        billing_mode: crate::schema::enum_def::BillingMode::Metered,
                        is_enabled: true,
                    },
                    Some(ModelSourceConfig::inherit_all()),
                )
                .await
                .expect("Model should be created in INHERIT_ALL mode");
            let source_variant = RequestPatchVariantRepository::create(
                &database,
                &RequestPatchVariantInput {
                    source_id: second_source.id,
                    model_id: None,
                    suffix: Some("fast".to_string()),
                    enabled: true,
                    expose_in_models: true,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/options/temperature".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(serde_json::json!(0.2))),
                        description: None,
                    }],
                },
            )
            .await
            .expect("Source suffix should be created");
            RequestPatchVariantRepository::create(
                &database,
                &RequestPatchVariantInput {
                    source_id: second_source.id,
                    model_id: Some(model.id),
                    suffix: Some("fast".to_string()),
                    enabled: true,
                    expose_in_models: false,
                    rules: Vec::new(),
                },
            )
            .await
            .expect("empty Model suffix should inherit Source Rules");

            service
                .replace_model_source_config(model.id, explicit_config())
                .await
                .expect("switching to the primary explicit Source should make S2 dormant");
            RequestPatchVariantRepository::soft_delete(&database, source_variant.variant.id)
                .await
                .expect("dormant Source suffix may be removed");

            assert!(
                service
                    .replace_model_source_config(model.id, ModelSourceConfig::inherit_all())
                    .await
                    .is_err(),
                "INHERIT_ALL must preflight the reactivated S2 Model Variant"
            );
            assert_eq!(
                service
                    .get_model_source_config(model.id)
                    .await
                    .expect("failed replacement must preserve source config"),
                explicit_config()
            );
        })
        .await;
    }

    #[tokio::test]
    async fn rate_card_binding_cleanup_model_admin_refreshes_exact_cache_snapshots() {
        let db = TestDatabase::new_sqlite_default("admin-model-rate-card-cleanup.sqlite").await;
        let database = db.runtime();
        let model = seed_admin_model_rate_card_binding(&db, 82_001, 82_101).await;
        let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = ModelAdminService::new(Arc::clone(&runner));

        assert!(matches!(
            service.delete_model(i64::MAX).await,
            Err(BaseError::ParamInvalid(_))
        ));

        assert_eq!(
            catalog
                .get_model_by_id(model.id)
                .await
                .unwrap()
                .unwrap()
                .rate_card_binding
                .map(|binding| binding.rate_card_id),
            Some(82_001)
        );
        assert!(
            catalog
                .get_models_catalog()
                .await
                .unwrap()
                .models
                .iter()
                .any(|candidate| candidate.id == model.id)
        );
        assert_eq!(
            catalog
                .get_rate_card_timeline(82_001)
                .await
                .unwrap()
                .unwrap()
                .state,
            "ACTIVE"
        );
        db.execute_sqlite_batch("UPDATE rate_card SET state = 'ARCHIVED' WHERE id = 82001;")
            .await
            .unwrap();

        service.delete_model(model.id).await.unwrap();

        assert!(
            RateCardRepository::load_bindings_for_models(&database, &[model.id])
                .await
                .unwrap()
                .is_empty()
        );
        assert!(catalog.get_model_by_id(model.id).await.unwrap().is_none());
        assert!(
            !catalog
                .get_models_catalog()
                .await
                .unwrap()
                .models
                .iter()
                .any(|candidate| candidate.id == model.id)
        );
        assert_eq!(
            catalog
                .get_rate_card_timeline(82_001)
                .await
                .unwrap()
                .unwrap()
                .state,
            "ARCHIVED"
        );
    }

    #[tokio::test]
    async fn rate_card_binding_cleanup_model_commit_survives_cache_failure() {
        let db =
            TestDatabase::new_sqlite_default("admin-model-rate-card-cache-failure.sqlite").await;
        let database = db.runtime();
        let model = seed_admin_model_rate_card_binding(&db, 83_001, 83_101).await;
        let mut catalog = CatalogService::new(Arc::clone(&database), true).await;
        catalog.set_rate_card_timeline_cache_for_test(Arc::new(FailingCacheRepository));
        let catalog = Arc::new(catalog);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = ModelAdminService::new(runner);

        service
            .delete_model(model.id)
            .await
            .expect("a post-commit cache failure must not roll back model deletion");
        assert!(Model::get_by_id(&database, model.id).await.is_err());
        assert!(
            RateCardRepository::load_bindings_for_models(&database, &[model.id])
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn admin_model_rate_card_commands_project_warnings_and_refresh_cache() {
        let db = TestDatabase::new_sqlite_default("admin-model-rate-card-commands.sqlite").await;
        let database = db.runtime();
        Provider::create(&database, &provider_input(), &source_input())
            .await
            .unwrap();
        let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = ModelAdminService::new(Arc::clone(&runner));
        let model = service
            .create_model(CreateModelInput {
                provider_id: 8101,
                model_name: "priced-chat".to_string(),
                real_model_name: None,
                model_kind: ModelKind::Chat,
                billing_mode: crate::schema::enum_def::BillingMode::Metered,
                is_enabled: true,
            })
            .await
            .unwrap();
        let no_current_card = 84_001;
        RateCardRepository::create_empty(
            &database,
            CreateEmptyRateCardInput {
                rate_card_id: no_current_card,
                draft_version_id: 84_101,
                metadata: validate_card_metadata("No current", None).unwrap(),
                model_kind: ModelKind::Chat,
                currency: CurrencyCode::parse("USD").unwrap(),
                created_at: 1,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            catalog
                .get_model_by_id(model.id)
                .await
                .unwrap()
                .unwrap()
                .rate_card_binding
                .map(|binding| binding.rate_card_id),
            None
        );
        let _ = catalog.get_models_catalog().await.unwrap();

        assert!(matches!(
            service
                .set_rate_card_binding(SetModelRateCardCommand {
                    model_id: model.id,
                    rate_card_id: no_current_card,
                    expected_binding: BindingExpectation::Unbound,
                    allow_no_effective_version: false,
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::NoEffectiveVersion { rate_card_id }
            )) if rate_card_id == no_current_card
        ));
        let bound = service
            .set_rate_card_binding(SetModelRateCardCommand {
                model_id: model.id,
                rate_card_id: no_current_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: true,
            })
            .await
            .unwrap();
        assert_eq!(
            bound.binding,
            Some(ModelRateCardBindingSummary {
                rate_card_id: no_current_card,
                revision: 0,
            })
        );
        assert_eq!(
            bound.warnings,
            vec![ModelRateCardWarning::NoEffectiveVersion]
        );
        assert_eq!(bound.rate_card.unwrap().bindings[0].model_id, model.id);
        assert_eq!(
            catalog
                .get_model_by_id(model.id)
                .await
                .unwrap()
                .unwrap()
                .rate_card_binding
                .map(|binding| binding.rate_card_id),
            Some(no_current_card)
        );
        assert_eq!(
            catalog
                .get_models_catalog()
                .await
                .unwrap()
                .models
                .iter()
                .find(|candidate| candidate.id == model.id)
                .unwrap()
                .rate_card_binding
                .map(|binding| binding.rate_card_id),
            Some(no_current_card)
        );

        let unbound = service
            .unbind_rate_card(UnbindModelRateCardCommand {
                model_id: model.id,
                expected_binding: BindingExpectation::Bound {
                    revision: Revision::new(0).unwrap(),
                },
            })
            .await
            .unwrap();
        assert!(unbound.binding.is_none());
        assert_eq!(
            catalog
                .get_model_by_id(model.id)
                .await
                .unwrap()
                .unwrap()
                .rate_card_binding
                .map(|binding| binding.rate_card_id),
            None
        );
        let events = runner.drain_audit_events();
        let binding_events = events
            .iter()
            .filter(|event| event.event_name().starts_with("manager.model_rate_card_"))
            .collect::<Vec<_>>();
        assert_eq!(binding_events.len(), 2);
        assert!(
            binding_events
                .iter()
                .flat_map(|event| event.fields())
                .all(|field| {
                    !matches!(
                        field.key(),
                        "amount_picos" | "pricing_quantity" | "currency_code"
                    )
                })
        );
    }

    #[tokio::test]
    async fn admin_model_rate_card_atomic_workflows_commit_or_roll_back_together() {
        let db = TestDatabase::new_sqlite_default("admin-model-rate-card-atomic.sqlite").await;
        let database = db.runtime();
        Provider::create(&database, &provider_input(), &source_input())
            .await
            .unwrap();
        let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = ModelAdminService::new(Arc::clone(&runner));
        let rate_card_service = RateCardAdminService::new(Arc::clone(&runner));
        let model = service
            .create_model(CreateModelInput {
                provider_id: 8101,
                model_name: "atomic-chat".to_string(),
                real_model_name: None,
                model_kind: ModelKind::Chat,
                billing_mode: crate::schema::enum_def::BillingMode::Metered,
                is_enabled: true,
            })
            .await
            .unwrap();
        let quick = service
            .quick_create_rate_card_and_bind(QuickCreateRateCardAndBindCommand {
                model_id: model.id,
                expected_binding: BindingExpectation::Unbound,
                name: "Quick service card".to_string(),
                description: Some("atomic".to_string()),
                currency_code: "USD".to_string(),
                uncached_input_amount_picos: 1_000,
                output_amount_picos: 2_000,
                cache_write_amount_picos: Some(1_500),
                cache_read_amount_picos: Some(500),
            })
            .await
            .unwrap();
        let quick_card = quick.binding.as_ref().unwrap().rate_card_id;
        let quick_detail = quick.rate_card.unwrap();
        assert_eq!(quick_detail.summary.state, CardState::Active);
        assert_eq!(quick_detail.summary.revision, 1);
        assert!(quick_detail.summary.current_version.is_some());
        let quick_version = quick_detail
            .versions
            .iter()
            .find(|version| version.summary.state == VersionState::Published)
            .unwrap();
        let base = quick_version.config.base.as_ref().unwrap();
        assert_eq!(base.items.len(), 4);
        assert!(
            base.items
                .iter()
                .all(|item| item.pricing_quantity == 1_000_000)
        );
        assert!(quick_version.config.tiers.is_empty());
        assert!(quick_version.config.tou_windows.is_empty());
        assert_eq!(
            base.items
                .iter()
                .map(|item| (item.meter, item.amount_picos))
                .collect::<std::collections::BTreeMap<_, _>>(),
            std::collections::BTreeMap::from([
                (UsageMeter::TokenUncachedInput, 1_000),
                (UsageMeter::TokenCacheWrite, 1_500),
                (UsageMeter::TokenCacheRead, 500),
                (UsageMeter::TokenOutput, 2_000),
            ])
        );
        assert_eq!(
            catalog
                .get_model_by_id(model.id)
                .await
                .unwrap()
                .unwrap()
                .rate_card_binding
                .map(|binding| binding.rate_card_id),
            Some(quick_card)
        );

        let count_before = rate_card_service
            .list(RateCardListFilter {
                limit: 100,
                ..RateCardListFilter::default()
            })
            .await
            .unwrap()
            .total;
        assert!(matches!(
            service
                .quick_create_rate_card_and_bind(QuickCreateRateCardAndBindCommand {
                    model_id: model.id,
                    expected_binding: BindingExpectation::Unbound,
                    name: "Rolled back quick".to_string(),
                    description: None,
                    currency_code: "USD".to_string(),
                    uncached_input_amount_picos: 1,
                    output_amount_picos: 1,
                    cache_write_amount_picos: None,
                    cache_read_amount_picos: None,
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::BindingConflict { .. }
            ))
        ));
        assert_eq!(
            rate_card_service
                .list(RateCardListFilter {
                    limit: 100,
                    ..RateCardListFilter::default()
                })
                .await
                .unwrap()
                .total,
            count_before
        );

        let target_card = 85_001;
        let target_draft = 85_101;
        RateCardRepository::create_empty(
            &database,
            CreateEmptyRateCardInput {
                rate_card_id: target_card,
                draft_version_id: target_draft,
                metadata: validate_card_metadata("Copied draft target", None).unwrap(),
                model_kind: ModelKind::Chat,
                currency: CurrencyCode::parse("USD").unwrap(),
                created_at: 1,
            },
        )
        .await
        .unwrap();
        rate_card_service
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: target_card,
                expected_draft_revision: 0,
                config: RateCardConfigCandidate {
                    effective_from: Some(chrono::Utc::now().timestamp_millis() + 600_000),
                    base: Some(PriceBandCandidate {
                        min_total_input_tokens: 0,
                        items: vec![
                            PriceItemCandidate {
                                meter: UsageMeter::TokenUncachedInput,
                                amount_picos: 3_000,
                                pricing_quantity: 1_000_000,
                                charge_trigger: None,
                            },
                            PriceItemCandidate {
                                meter: UsageMeter::TokenOutput,
                                amount_picos: 6_000,
                                pricing_quantity: 1_000_000,
                                charge_trigger: None,
                            },
                        ],
                    }),
                    tiers: Vec::new(),
                    tou_windows: Vec::new(),
                },
            })
            .await
            .unwrap();
        let before_publish = chrono::Utc::now().timestamp_millis();
        let published = service
            .publish_rate_card_draft_and_bind(PublishRateCardDraftAndBindCommand {
                model_id: model.id,
                rate_card_id: target_card,
                expected_card_revision: 0,
                expected_draft_revision: 1,
                expected_binding: BindingExpectation::Bound {
                    revision: Revision::new(0).unwrap(),
                },
            })
            .await
            .unwrap();
        let after_publish = chrono::Utc::now().timestamp_millis();
        assert_eq!(published.previous_rate_card_id, Some(quick_card));
        assert_eq!(published.binding.as_ref().unwrap().revision, 1);
        let published_detail = published.rate_card.unwrap();
        assert!(
            (before_publish..=after_publish).contains(
                &published_detail
                    .summary
                    .current_version
                    .unwrap()
                    .effective_from
                    .unwrap()
            )
        );
        assert_eq!(
            catalog
                .get_model_by_id(model.id)
                .await
                .unwrap()
                .unwrap()
                .rate_card_binding
                .map(|binding| binding.rate_card_id),
            Some(target_card)
        );

        let invalid_card = 85_002;
        RateCardRepository::create_empty(
            &database,
            CreateEmptyRateCardInput {
                rate_card_id: invalid_card,
                draft_version_id: 85_102,
                metadata: validate_card_metadata("Invalid publish target", None).unwrap(),
                model_kind: ModelKind::Chat,
                currency: CurrencyCode::parse("USD").unwrap(),
                created_at: 1,
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            service
                .publish_rate_card_draft_and_bind(PublishRateCardDraftAndBindCommand {
                    model_id: model.id,
                    rate_card_id: invalid_card,
                    expected_card_revision: 0,
                    expected_draft_revision: 0,
                    expected_binding: BindingExpectation::Bound {
                        revision: Revision::new(1).unwrap(),
                    },
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::Validation(_)
            ))
        ));
        assert_eq!(
            RateCardRepository::load(&database, invalid_card)
                .await
                .unwrap()
                .unwrap()
                .card
                .revision
                .get(),
            0
        );
        assert_eq!(
            RateCardRepository::load_bindings_for_models(&database, &[model.id])
                .await
                .unwrap()
                .get(&model.id)
                .unwrap()
                .rate_card_id,
            target_card
        );
    }

    #[test]
    fn admin_model_rate_card_effects_are_exact_and_same_card_noop_only_audits() {
        let provider = Provider {
            id: 1,
            provider_key: "provider".to_string(),
            name: "Provider".to_string(),
            is_enabled: true,
            deleted_at: None,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        };
        let model = Model {
            id: 2,
            provider_id: 1,
            model_name: "model".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            source_selection_mode: "INHERIT_ALL".to_string(),
            billing_mode: BillingMode::Metered,
            deleted_at: None,
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
        };
        let changed = model_rate_card_effects(
            "publish_and_bind",
            &model,
            &provider,
            ModelRateCardBindingWriteReceipt {
                model_id: model.id,
                previous_rate_card_id: Some(10),
                rate_card_id: Some(20),
                binding_revision: Some(1),
                binding_changed: true,
                no_effective_version_warning: false,
                card_receipt: Some(crate::database::rate_card_lifecycle::RateCardWriteReceipt {
                    rate_card_id: 20,
                    card_revision: 1,
                    version_id: Some(30),
                    version_revision: Some(2),
                    effective_from: Some(40),
                }),
            },
        );
        assert_eq!(changed.len(), 5);
        assert!(matches!(
            changed[0],
            AdminMutationEffect::CatalogInvalidation(AdminCatalogInvalidation::Model { id: 2, .. })
        ));
        assert!(changed.iter().any(|effect| matches!(
            effect,
            AdminMutationEffect::CatalogInvalidation(
                AdminCatalogInvalidation::PublishedRateCardVersion { version_id: 30 }
            )
        )));
        assert_eq!(
            changed
                .iter()
                .filter_map(|effect| match effect {
                    AdminMutationEffect::CatalogInvalidation(
                        AdminCatalogInvalidation::RateCardTimeline { rate_card_id },
                    ) => Some(*rate_card_id),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            vec![10, 20]
        );

        let noop = model_rate_card_effects(
            "bind",
            &model,
            &provider,
            ModelRateCardBindingWriteReceipt {
                model_id: model.id,
                previous_rate_card_id: Some(20),
                rate_card_id: Some(20),
                binding_revision: Some(1),
                binding_changed: false,
                no_effective_version_warning: false,
                card_receipt: None,
            },
        );
        assert_eq!(noop.len(), 1);
        assert!(matches!(noop[0], AdminMutationEffect::Audit(_)));
    }
}
