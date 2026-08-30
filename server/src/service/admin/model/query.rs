use super::*;

#[derive(Debug, Clone)]
pub struct UpdateModelInput {
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
    pub is_direct_access_enabled: bool,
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
    pub state: cyder_domain::cost::rate_card::CardState,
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
) -> Result<HashMap<i64, CacheModel>, ModelAdminError> {
    let model_ids = models.iter().map(|model| model.id).collect::<Vec<_>>();
    let bindings_by_model =
        ModelSourceBindingRepository::list_visible_by_model_ids(database, &model_ids).await?;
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
                    is_direct_access_enabled: model.is_direct_access_enabled,
                },
            )
        })
        .collect())
}

pub async fn load_model_source_config_summaries(
    database: &DatabaseRuntime,
    owners: &[ModelSourceSnapshotOwner],
) -> Result<HashMap<i64, ModelSourceConfigSummary>, ModelAdminError> {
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
            is_direct_access_enabled: true,
            created_at: 0,
            updated_at: 0,
        })
        .collect::<Vec<_>>();
    let snapshots = load_cache_model_snapshots(database, &models).await?;
    let providers = cyder_database::provider::ProviderRepository::list_all(database)
        .await?
        .into_iter()
        .map(|aggregate| (aggregate.id, CacheProvider::from(aggregate)))
        .collect::<HashMap<_, _>>();

    owners
        .iter()
        .map(|owner| {
            let provider = providers.get(&owner.provider_id).ok_or_else(|| {
                ModelAdminError::Invariant(Some(format!(
                    "provider {} for model {} was not found while loading source config",
                    owner.provider_id, owner.model_id
                )))
            })?;
            let model = snapshots.get(&owner.model_id).ok_or_else(|| {
                ModelAdminError::Invariant(Some(format!(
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
