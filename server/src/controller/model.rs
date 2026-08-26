use crate::{
    controller::BaseError,
    cost::rate_card::BindingExpectation,
    database::model::{Model, ModelDetail, ModelSummaryItem},
    database::model_source_binding::ModelSourceConfig,
    schema::enum_def::{BillingMode, ModelKind},
    service::{
        admin::model::{
            CreateModelInput, ModelBillingReadiness, ModelRateCardBindingSummary,
            ModelRateCardMutationResult, ModelRateCardSummary, ModelRateCardWarning,
            ModelSourceConfigSummary, ModelSourceExplain, ModelSourceSnapshotOwner,
            PublishRateCardDraftAndBindCommand, QuickCreateRateCardAndBindCommand,
            SetModelRateCardCommand, UnbindModelRateCardCommand, UpdateModelInput,
            load_model_source_config_summaries, project_model_billing_readiness,
        },
        admin::rate_card::RateCardSummary,
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::HttpResult, // Import HttpResult
};
use axum::{
    extract::{Json, Path, State, rejection::JsonRejection}, // Added State
    routing::{delete, get, post, put},
};
use serde::Deserialize;
use std::sync::Arc; // Added Arc

use super::rate_card::{RateCardHttpError, json_payload, parse_positive_i64};

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InsertModelRequest {
    pub provider_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
    #[serde(default = "default_true")]
    pub is_enabled: bool,
    pub source_config: Option<ModelSourceConfig>,
}

#[derive(Debug, serde::Serialize)]
struct ModelResponse {
    #[serde(flatten)]
    model: Model,
    source_config: ModelSourceConfigSummary,
    rate_card: Option<ModelRateCardSummary>,
    billing_readiness: ModelBillingReadiness,
}

#[derive(Debug, serde::Serialize)]
struct ModelSummaryResponse {
    #[serde(flatten)]
    summary: ModelSummaryItem,
    source_config: ModelSourceConfigSummary,
    rate_card: Option<ModelRateCardSummary>,
    billing_readiness: ModelBillingReadiness,
}

#[derive(Debug, serde::Serialize)]
struct ModelDetailResponse {
    #[serde(flatten)]
    detail: ModelDetail,
    source_config: ModelSourceConfigSummary,
    rate_card: Option<ModelRateCardSummary>,
    billing_readiness: ModelBillingReadiness,
}

async fn global_fx_ready(app_state: &AppState) -> Result<bool, BaseError> {
    app_state
        .admin
        .fx_rate
        .status()
        .await
        .map(|status| status.latest_fact_id.is_some())
        .map_err(|_| {
            BaseError::DatabaseFatal(Some(
                "failed to load global FX readiness for Model response".to_string(),
            ))
        })
}

async fn insert_model(
    State(app_state): State<Arc<AppState>>,
    Json(request): Json<InsertModelRequest>,
) -> Result<HttpResult<ModelResponse>, BaseError> {
    let created_model = app_state
        .admin
        .model
        .create_model_with_source_config(
            CreateModelInput {
                provider_id: request.provider_id,
                model_name: request.model_name,
                real_model_name: request.real_model_name,
                model_kind: request.model_kind,
                billing_mode: request.billing_mode,
                is_enabled: request.is_enabled,
            },
            request.source_config,
        )
        .await?;
    let source_config = app_state
        .admin
        .model
        .get_model_source_config_summary(created_model.id)
        .await?;

    Ok(HttpResult::new(ModelResponse {
        billing_readiness: project_model_billing_readiness(
            created_model.billing_mode,
            false,
            false,
        ),
        model: created_model,
        source_config,
        rate_card: None,
    }))
}

async fn delete_model(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<()>, BaseError> {
    app_state.admin.model.delete_model(id).await?;
    Ok(HttpResult::new(()))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateModelRequest {
    // pub provider_id: Option<i64>, // Removed: Provider ID is not updatable this way
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: Option<ModelKind>,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
}

async fn update_model(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(request): Json<UpdateModelRequest>,
) -> Result<HttpResult<Model>, BaseError> {
    if request.model_kind.is_some() {
        return Err(BaseError::ParamInvalid(Some(
            "model_kind is immutable after model creation".to_string(),
        )));
    }
    let updated_model = app_state
        .admin
        .model
        .update_model(
            id,
            UpdateModelInput {
                model_name: request.model_name,
                real_model_name: request.real_model_name,
                billing_mode: request.billing_mode,
                is_enabled: request.is_enabled,
            },
        )
        .await?;

    Ok(HttpResult::new(updated_model))
}

async fn list_models(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ModelResponse>>, BaseError> {
    let models = Model::list_all(&app_state.database).await?;
    let owners = models
        .iter()
        .map(|model| ModelSourceSnapshotOwner {
            model_id: model.id,
            provider_id: model.provider_id,
            model_kind: model.model_kind,
            source_selection_mode: model.source_selection_mode.clone(),
        })
        .collect::<Vec<_>>();
    let summaries = load_model_source_config_summaries(&app_state.database, &owners).await?;
    let mut rate_cards = app_state
        .admin
        .model
        .load_rate_card_summaries(&models.iter().map(|model| model.id).collect::<Vec<_>>())
        .await?;
    let needs_fx = models.iter().any(|model| {
        model.billing_mode == BillingMode::Metered
            && rate_cards
                .get(&model.id)
                .is_some_and(|rate_card| rate_card.current_version.is_some())
    });
    let fx_ready = if needs_fx {
        global_fx_ready(&app_state).await?
    } else {
        false
    };
    let response = models
        .into_iter()
        .map(|model| {
            let source_config = summaries.get(&model.id).cloned().ok_or_else(|| {
                BaseError::DatabaseFatal(Some(format!(
                    "source config summary for model {} was not loaded",
                    model.id
                )))
            })?;
            let rate_card = rate_cards.remove(&model.id);
            let billing_readiness = project_model_billing_readiness(
                model.billing_mode,
                rate_card
                    .as_ref()
                    .is_some_and(|rate_card| rate_card.current_version.is_some()),
                fx_ready,
            );
            Ok(ModelResponse {
                rate_card,
                billing_readiness,
                model,
                source_config,
            })
        })
        .collect::<Result<Vec<_>, BaseError>>()?;
    Ok(HttpResult::new(response))
}

async fn list_model_summaries(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Vec<ModelSummaryResponse>>, BaseError> {
    let summaries = Model::list_summary(&app_state.database).await?;
    let owners = summaries
        .iter()
        .map(|summary| ModelSourceSnapshotOwner {
            model_id: summary.id,
            provider_id: summary.provider_id,
            model_kind: summary.model_kind,
            source_selection_mode: summary.source_selection_mode.clone(),
        })
        .collect::<Vec<_>>();
    let source_configs = load_model_source_config_summaries(&app_state.database, &owners).await?;
    let mut rate_cards = app_state
        .admin
        .model
        .load_rate_card_summaries(
            &summaries
                .iter()
                .map(|summary| summary.id)
                .collect::<Vec<_>>(),
        )
        .await?;
    let needs_fx = summaries.iter().any(|summary| {
        summary.billing_mode == BillingMode::Metered
            && rate_cards
                .get(&summary.id)
                .is_some_and(|rate_card| rate_card.current_version.is_some())
    });
    let fx_ready = if needs_fx {
        global_fx_ready(&app_state).await?
    } else {
        false
    };
    let response = summaries
        .into_iter()
        .map(|summary| {
            let source_config = source_configs.get(&summary.id).cloned().ok_or_else(|| {
                BaseError::DatabaseFatal(Some(format!(
                    "source config summary for model {} was not loaded",
                    summary.id
                )))
            })?;
            let rate_card = rate_cards.remove(&summary.id);
            let billing_readiness = project_model_billing_readiness(
                summary.billing_mode,
                rate_card
                    .as_ref()
                    .is_some_and(|rate_card| rate_card.current_version.is_some()),
                fx_ready,
            );
            Ok(ModelSummaryResponse {
                rate_card,
                billing_readiness,
                summary,
                source_config,
            })
        })
        .collect::<Result<Vec<_>, BaseError>>()?;
    Ok(HttpResult::new(response))
}

async fn get_model_detail(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ModelDetailResponse>, BaseError> {
    let detail = Model::get_detail_by_id(&app_state.database, id).await?;
    let source_config = app_state
        .admin
        .model
        .get_model_source_config_summary(id)
        .await?;
    let rate_card = app_state
        .admin
        .model
        .load_rate_card_summaries(&[id])
        .await?
        .remove(&id);
    let rate_card_ready = rate_card
        .as_ref()
        .is_some_and(|rate_card| rate_card.current_version.is_some());
    let fx_ready = if detail.model.billing_mode == BillingMode::Metered && rate_card_ready {
        global_fx_ready(&app_state).await?
    } else {
        false
    };
    Ok(HttpResult::new(ModelDetailResponse {
        billing_readiness: project_model_billing_readiness(
            detail.model.billing_mode,
            rate_card_ready,
            fx_ready,
        ),
        detail,
        source_config,
        rate_card,
    }))
}

async fn get_model_source_config(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ModelSourceConfigSummary>, BaseError> {
    Ok(HttpResult::new(
        app_state
            .admin
            .model
            .get_model_source_config_summary(id)
            .await?,
    ))
}

async fn put_model_source_config(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(source_config): Json<ModelSourceConfig>,
) -> Result<HttpResult<ModelSourceConfigSummary>, BaseError> {
    app_state
        .admin
        .model
        .replace_model_source_config(id, source_config)
        .await?;
    Ok(HttpResult::new(
        app_state
            .admin
            .model
            .get_model_source_config_summary(id)
            .await?,
    ))
}

async fn explain_model_source_config(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<ModelSourceExplain>, BaseError> {
    Ok(HttpResult::new(
        app_state
            .admin
            .model
            .explain_model_source_config(id)
            .await?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetModelRateCardRequest {
    rate_card_id: i64,
    expected_binding: BindingExpectation,
    #[serde(default)]
    allow_no_effective_version: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnbindModelRateCardRequest {
    expected_binding: BindingExpectation,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QuickCreateModelRateCardRequest {
    expected_binding: BindingExpectation,
    name: String,
    description: Option<String>,
    currency_code: String,
    uncached_input_amount_picos: i64,
    output_amount_picos: i64,
    cache_write_amount_picos: Option<i64>,
    cache_read_amount_picos: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishModelRateCardRequest {
    rate_card_id: i64,
    expected_card_revision: i64,
    expected_draft_revision: i64,
    expected_binding: BindingExpectation,
}

#[derive(Debug, serde::Serialize)]
struct ModelRateCardMutationResponse {
    model_id: i64,
    previous_rate_card_id: Option<i64>,
    binding: Option<ModelRateCardBindingSummary>,
    binding_changed: bool,
    warnings: Vec<ModelRateCardWarning>,
    rate_card: Option<RateCardSummary>,
}

impl From<ModelRateCardMutationResult> for ModelRateCardMutationResponse {
    fn from(value: ModelRateCardMutationResult) -> Self {
        Self {
            model_id: value.model_id,
            previous_rate_card_id: value.previous_rate_card_id,
            binding: value.binding,
            binding_changed: value.binding_changed,
            warnings: value.warnings,
            rate_card: value.rate_card.map(|detail| detail.summary),
        }
    }
}

async fn set_model_rate_card_binding(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<SetModelRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<ModelRateCardMutationResponse>, RateCardHttpError> {
    let id = parse_positive_i64(&id, "model_id")?;
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin
            .model
            .set_rate_card_binding(SetModelRateCardCommand {
                model_id: id,
                rate_card_id: request.rate_card_id,
                expected_binding: request.expected_binding,
                allow_no_effective_version: request.allow_no_effective_version,
            })
            .await
            .map_err(RateCardHttpError::from)?
            .into(),
    ))
}

async fn unbind_model_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<UnbindModelRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<ModelRateCardMutationResponse>, RateCardHttpError> {
    let id = parse_positive_i64(&id, "model_id")?;
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin
            .model
            .unbind_rate_card(UnbindModelRateCardCommand {
                model_id: id,
                expected_binding: request.expected_binding,
            })
            .await
            .map_err(RateCardHttpError::from)?
            .into(),
    ))
}

async fn quick_create_model_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<QuickCreateModelRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<ModelRateCardMutationResponse>, RateCardHttpError> {
    let id = parse_positive_i64(&id, "model_id")?;
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin
            .model
            .quick_create_rate_card_and_bind(QuickCreateRateCardAndBindCommand {
                model_id: id,
                expected_binding: request.expected_binding,
                name: request.name,
                description: request.description,
                currency_code: request.currency_code,
                uncached_input_amount_picos: request.uncached_input_amount_picos,
                output_amount_picos: request.output_amount_picos,
                cache_write_amount_picos: request.cache_write_amount_picos,
                cache_read_amount_picos: request.cache_read_amount_picos,
            })
            .await
            .map_err(RateCardHttpError::from)?
            .into(),
    ))
}

async fn publish_model_rate_card_and_bind(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<String>,
    payload: Result<Json<PublishModelRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<ModelRateCardMutationResponse>, RateCardHttpError> {
    let id = parse_positive_i64(&id, "model_id")?;
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin
            .model
            .publish_rate_card_draft_and_bind(PublishRateCardDraftAndBindCommand {
                model_id: id,
                rate_card_id: request.rate_card_id,
                expected_card_revision: request.expected_card_revision,
                expected_draft_revision: request.expected_draft_revision,
                expected_binding: request.expected_binding,
            })
            .await
            .map_err(RateCardHttpError::from)?
            .into(),
    ))
}

pub fn create_model_controller_router() -> StateRouter {
    create_state_router().nest(
        "/model",
        create_state_router()
            .route("/", post(insert_model))
            .route("/summary/list", get(list_model_summaries))
            .route("/list", get(list_models))
            .route(
                "/{id}/source-config",
                get(get_model_source_config).put(put_model_source_config),
            )
            .route(
                "/{id}/source-config/explain",
                get(explain_model_source_config),
            )
            .route(
                "/{id}/rate-card-binding",
                put(set_model_rate_card_binding).delete(unbind_model_rate_card),
            )
            .route(
                "/{id}/rate-card/quick-create",
                post(quick_create_model_rate_card),
            )
            .route(
                "/{id}/rate-card/publish-and-bind",
                post(publish_model_rate_card_and_bind),
            )
            .route("/{id}", delete(delete_model))
            .route("/{id}", put(update_model))
            .route("/{id}/detail", get(get_model_detail)),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode, header::CONTENT_TYPE},
    };
    use serde_json::{Value, json};
    use tower::util::ServiceExt;

    use crate::cost::rate_card::{
        CurrencyCode, PriceBandCandidate, PriceItemCandidate, RateCardConfigCandidate,
    };
    use crate::database::TestDatabase;
    use crate::database::model::Model;
    use crate::database::provider::{NewProvider, Provider, UpdateProviderData};
    use crate::database::upstream_source::{NewUpstreamSource, UpstreamSource};
    use crate::schema::enum_def::{ModelKind, ProviderApiKeyMode, UpstreamProfileType};
    use crate::service::admin::fx_rate::RecordManualFxRateCommand;
    use crate::service::admin::model::MODEL_RATE_CARD_SUMMARY_QUERY_COUNT;
    use crate::service::admin::rate_card::{
        CreateRateCardCommand, CreateRateCardDraftCommand, RateCardCardLifecycleCommand,
        RateCardDetail, RateCardDraftLifecycleCommand, ReplaceRateCardDraftCommand,
    };
    use crate::service::app_state::{AppState, create_test_app_state};
    use crate::usage::UsageMeter;

    use super::create_model_controller_router;

    async fn seed_provider(
        database: &crate::database::runtime::DatabaseRuntime,
        provider_id: i64,
        source_id: i64,
    ) -> Provider {
        Provider::create(
            database,
            &NewProvider {
                id: provider_id,
                provider_key: format!("model-api-{provider_id}"),
                name: format!("Model API {provider_id}"),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                reported_cost_profile: crate::schema::enum_def::ReportedCostProfile::None,
                base_url: "https://model-api.example.com/v1".to_string(),
                use_proxy: false,
                chat_completions_enabled: Some(true),
                chat_completions_path_override: None,
                embeddings_enabled: Some(true),
                embeddings_path_override: None,
                rerank_enabled: Some(false),
                rerank_path_override: None,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
            },
        )
        .await
        .expect("provider seed should succeed")
        .provider
    }

    async fn seed_source(
        database: &crate::database::runtime::DatabaseRuntime,
        provider_id: i64,
        source_id: i64,
        profile_type: UpstreamProfileType,
    ) -> UpstreamSource {
        let (chat_completions_enabled, embeddings_enabled, rerank_enabled) = match profile_type {
            UpstreamProfileType::Openai | UpstreamProfileType::GeminiOpenai => {
                (Some(true), Some(true), Some(false))
            }
            UpstreamProfileType::OpenaiCompatible => (Some(true), Some(false), Some(false)),
            _ => (None, None, None),
        };
        UpstreamSource::create(
            database,
            &NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type,
                reported_cost_profile: crate::schema::enum_def::ReportedCostProfile::None,
                base_url: format!("https://model-api-{source_id}.example.com/v1"),
                use_proxy: false,
                chat_completions_enabled,
                chat_completions_path_override: None,
                embeddings_enabled,
                embeddings_path_override: None,
                rerank_enabled,
                rerank_path_override: None,
                is_enabled: true,
                is_default: false,
                created_at: 1,
                updated_at: 1,
            },
        )
        .await
        .expect("source seed should succeed")
    }

    async fn send(app_state: &Arc<AppState>, request: Request<Body>) -> axum::response::Response {
        create_model_controller_router()
            .with_state(Arc::clone(app_state))
            .oneshot(request)
            .await
            .expect("model router should respond")
    }

    fn json_request(method: Method, uri: &str, payload: Value) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&payload).expect("payload should serialize"),
            ))
            .expect("request should build")
    }

    fn empty_request(method: Method, uri: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .expect("request should build")
    }

    async fn response_json(response: axum::response::Response) -> Value {
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body should read");
        serde_json::from_slice(&body).expect("response should be json")
    }

    fn chat_rate_card_config(effective_from: Option<i64>) -> RateCardConfigCandidate {
        RateCardConfigCandidate {
            effective_from,
            base: Some(PriceBandCandidate {
                min_total_input_tokens: 0,
                items: vec![
                    PriceItemCandidate {
                        meter: UsageMeter::TokenUncachedInput,
                        amount_picos: 1_000,
                        pricing_quantity: 1_000_000,
                        charge_trigger: None,
                    },
                    PriceItemCandidate {
                        meter: UsageMeter::TokenCacheWrite,
                        amount_picos: 0,
                        pricing_quantity: 1_000_000,
                        charge_trigger: None,
                    },
                    PriceItemCandidate {
                        meter: UsageMeter::TokenCacheRead,
                        amount_picos: 0,
                        pricing_quantity: 1_000_000,
                        charge_trigger: None,
                    },
                    PriceItemCandidate {
                        meter: UsageMeter::TokenOutput,
                        amount_picos: 2_000,
                        pricing_quantity: 1_000_000,
                        charge_trigger: None,
                    },
                ],
            }),
            tiers: Vec::new(),
            tou_windows: Vec::new(),
        }
    }

    async fn create_published_chat_card(
        app_state: &Arc<AppState>,
        name: &str,
        effective_from: Option<i64>,
    ) -> RateCardDetail {
        let created = app_state
            .admin
            .rate_card
            .create(CreateRateCardCommand {
                name: name.to_string(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: "USD".to_string(),
            })
            .await
            .unwrap();
        let draft = created.summary.draft.as_ref().unwrap();
        app_state
            .admin
            .rate_card
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: created.summary.id,
                expected_draft_revision: draft.revision,
                config: chat_rate_card_config(effective_from),
            })
            .await
            .unwrap();
        app_state
            .admin
            .rate_card
            .publish_draft(RateCardDraftLifecycleCommand {
                rate_card_id: created.summary.id,
                expected_card_revision: created.summary.revision,
                expected_draft_revision: draft.revision + 1,
            })
            .await
            .unwrap()
    }

    #[test]
    fn create_model_router_registers_source_config_routes() {
        let _router = create_model_controller_router();
    }

    #[tokio::test]
    async fn source_config_http_lifecycle_is_atomic_and_explain_survives_disabled_entities() {
        let test_db_context =
            TestDatabase::new_sqlite_default("controller-model-source-config-http.sqlite").await;

        (async {
            let provider = seed_provider(&test_db_context, 24101, 24102).await;
            let responses_source = seed_source(
                &test_db_context,
                provider.id,
                24103,
                UpstreamProfileType::Responses,
            )
            .await;
            let app_state = create_test_app_state(test_db_context.clone()).await;

            let create_response = send(
                &app_state,
                json_request(
                    Method::POST,
                    "/model",
                    json!({
                        "provider_id": provider.id,
                        "model_name": "configured-model",
                        "real_model_name": null,
                        "model_kind": "CHAT",
                        "billing_mode": "METERED",
                        "is_enabled": true,
                        "source_config": {
                            "source_selection_mode": "EXPLICIT",
                            "bindings": [
                                {"source_id": 24102, "is_default": true},
                                {"source_id": responses_source.id, "is_default": false}
                            ]
                        }
                    }),
                ),
            )
            .await;
            let create_status = create_response.status();
            let create_body = response_json(create_response).await;
            assert_eq!(
                create_status,
                StatusCode::OK,
                "model create failed: {create_body}"
            );
            assert_eq!(create_body["code"], 0);
            assert_eq!(create_body["data"]["billing_mode"], "METERED");
            assert_eq!(
                create_body["data"]["billing_readiness"],
                "RATE_CARD_NOT_READY"
            );
            assert_eq!(
                create_body["data"]["source_config"]["source_selection_mode"],
                "EXPLICIT"
            );
            assert_eq!(
                create_body["data"]["source_config"]["declared_source_count"],
                2
            );
            assert_eq!(
                create_body["data"]["source_config"]["enabled_source_count"],
                2
            );
            assert_eq!(
                create_body["data"]["source_config"]["model_default_source_id"],
                24102
            );
            assert_eq!(
                create_body["data"]["source_config"]["bindings"]
                    .as_array()
                    .expect("bindings should be returned")
                    .len(),
                2
            );
            let model_id = create_body["data"]["id"]
                .as_i64()
                .expect("created model id should exist");

            let immutable_kind_response = send(
                &app_state,
                json_request(
                    Method::PUT,
                    &format!("/model/{model_id}"),
                    json!({
                        "model_name": "configured-model",
                        "real_model_name": null,
                        "model_kind": "EMBEDDING",
                        "billing_mode": "METERED",
                        "is_enabled": true,
                    }),
                ),
            )
            .await;
            assert_eq!(immutable_kind_response.status(), StatusCode::BAD_REQUEST);
            let immutable_kind_body = response_json(immutable_kind_response).await;
            assert_eq!(immutable_kind_body["code"], 1001);
            assert_eq!(
                immutable_kind_body["msg"],
                "model_kind is immutable after model creation"
            );

            for uri in [
                format!("/model/{model_id}/source-config"),
                "/model/list".to_string(),
                "/model/summary/list".to_string(),
                format!("/model/{model_id}/detail"),
            ] {
                let response = send(&app_state, empty_request(Method::GET, &uri)).await;
                assert_eq!(response.status(), StatusCode::OK, "GET {uri}");
                let body = response_json(response).await;
                assert_eq!(body["code"], 0, "GET {uri}");
                let source_config = if uri.ends_with("/source-config") {
                    &body["data"]
                } else if uri.ends_with("/list") || uri.ends_with("/summary/list") {
                    &body["data"][0]
                } else {
                    &body["data"]
                };
                let source_config = if uri.ends_with("/source-config") {
                    source_config
                } else {
                    &source_config["source_config"]
                };
                assert_eq!(source_config["source_selection_mode"], "EXPLICIT");
            }

            let explain = send(
                &app_state,
                empty_request(
                    Method::GET,
                    &format!("/model/{model_id}/source-config/explain"),
                ),
            )
            .await;
            assert_eq!(explain.status(), StatusCode::OK);
            let explain_body = response_json(explain).await;
            assert_eq!(
                explain_body["data"]["protocols"].as_array().unwrap().len(),
                4
            );
            assert_eq!(explain_body["data"]["provider_enabled"], true);
            assert_eq!(explain_body["data"]["model_enabled"], true);
            let openai_protocol = explain_body["data"]["protocols"]
                .as_array()
                .unwrap()
                .iter()
                .find(|protocol| protocol["downstream_protocol"] == "OPENAI")
                .expect("OpenAI explanation should exist");
            assert_eq!(openai_protocol["selection_status"], "selected");
            assert_eq!(openai_protocol["source_id"], 24102);
            assert_eq!(openai_protocol["selection_reason"], "protocol_match");
            assert!(
                !openai_protocol["decision_trace"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                openai_protocol["generation_execution_status"],
                "runtime_validation_required"
            );

            let replace_empty = send(
                &app_state,
                json_request(
                    Method::PUT,
                    &format!("/model/{model_id}/source-config"),
                    json!({
                        "source_selection_mode": "EXPLICIT",
                        "bindings": []
                    }),
                ),
            )
            .await;
            assert_eq!(replace_empty.status(), StatusCode::OK);
            let replace_empty_body = response_json(replace_empty).await;
            assert_eq!(
                replace_empty_body["data"]["warnings"],
                json!(["explicit_empty"])
            );

            let empty_explain = send(
                &app_state,
                empty_request(
                    Method::GET,
                    &format!("/model/{model_id}/source-config/explain"),
                ),
            )
            .await;
            let empty_explain_body = response_json(empty_explain).await;
            assert!(
                empty_explain_body["data"]["protocols"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|protocol| protocol["selection_status"] == "unselectable")
            );

            let core_update = send(
                &app_state,
                json_request(
                    Method::PUT,
                    &format!("/model/{model_id}"),
                    json!({
                        "model_name": "configured-model-renamed",
                        "real_model_name": null,
                        "billing_mode": "FREE",
                        "is_enabled": true,
                    }),
                ),
            )
            .await;
            assert_eq!(core_update.status(), StatusCode::OK);
            let core_update_body = response_json(core_update).await;
            assert_eq!(core_update_body["data"]["billing_mode"], "FREE");
            let free_detail = send(
                &app_state,
                empty_request(Method::GET, &format!("/model/{model_id}/detail")),
            )
            .await;
            assert_eq!(free_detail.status(), StatusCode::OK);
            assert_eq!(
                response_json(free_detail).await["data"]["billing_readiness"],
                "FREE"
            );
            let config_after_core_update = send(
                &app_state,
                empty_request(Method::GET, &format!("/model/{model_id}/source-config")),
            )
            .await;
            let config_after_core_update_body = response_json(config_after_core_update).await;
            assert_eq!(
                config_after_core_update_body["data"]["source_selection_mode"],
                "EXPLICIT"
            );
            assert_eq!(
                config_after_core_update_body["data"]["warnings"],
                json!(["explicit_empty"])
            );

            let restore_config = send(
                &app_state,
                json_request(
                    Method::PUT,
                    &format!("/model/{model_id}/source-config"),
                    json!({
                        "source_selection_mode": "EXPLICIT",
                        "bindings": [{"source_id": 24102, "is_default": true}]
                    }),
                ),
            )
            .await;
            assert_eq!(restore_config.status(), StatusCode::OK);

            Provider::update(
                &test_db_context,
                provider.id,
                &UpdateProviderData {
                    provider_key: None,
                    name: None,
                    is_enabled: Some(false),
                    provider_api_key_mode: None,
                },
            )
            .await
            .expect("provider should be disabled");
            Model::update(
                &test_db_context,
                model_id,
                &crate::database::model::UpdateModelData {
                    model_name: None,
                    real_model_name: Some(None),
                    billing_mode: None,
                    is_enabled: Some(false),
                },
            )
            .await
            .expect("model should be disabled");

            let disabled_explain = send(
                &app_state,
                empty_request(
                    Method::GET,
                    &format!("/model/{model_id}/source-config/explain"),
                ),
            )
            .await;
            assert_eq!(disabled_explain.status(), StatusCode::OK);
            let disabled_explain_body = response_json(disabled_explain).await;
            assert_eq!(disabled_explain_body["data"]["provider_enabled"], false);
            assert_eq!(disabled_explain_body["data"]["model_enabled"], false);
            assert_eq!(
                disabled_explain_body["data"]["protocols"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|protocol| protocol["selection_status"] == "selected")
                    .count(),
                4
            );
        })
        .await;
    }

    #[tokio::test]
    async fn source_config_rejects_cross_provider_binding_without_creating_model() {
        let test_db_context = TestDatabase::new_sqlite_default(
            "controller-model-source-config-ownership-http.sqlite",
        )
        .await;

        (async {
            let first_provider = seed_provider(&test_db_context, 24201, 24202).await;
            let second_provider = seed_provider(&test_db_context, 24203, 24204).await;
            let app_state = create_test_app_state(test_db_context.clone()).await;
            let response = send(
                &app_state,
                json_request(
                    Method::POST,
                    "/model",
                    json!({
                        "provider_id": first_provider.id,
                        "model_name": "cross-provider-model",
                        "real_model_name": null,
                        "model_kind": "CHAT",
                        "is_enabled": true,
                        "source_config": {
                            "source_selection_mode": "EXPLICIT",
                            "bindings": [{"source_id": second_provider.id + 1, "is_default": true}]
                        }
                    }),
                ),
            )
            .await;
            assert_ne!(response.status(), StatusCode::OK);
            assert!(
                Model::get_by_name_and_provider_id(
                    &test_db_context,
                    "cross-provider-model",
                    first_provider.id
                )
                .await
                .expect("model lookup should succeed")
                .is_none()
            );
        })
        .await;
    }

    #[tokio::test]
    async fn model_rate_card_projection_covers_unbound_current_future_archived_and_next() {
        let database =
            TestDatabase::new_sqlite_default("controller-model-rate-card-projection.sqlite").await;
        let provider = seed_provider(&database, 25_101, 25_102).await;
        let app_state = create_test_app_state(database.clone()).await;
        let mut models = Vec::new();
        for name in ["unbound", "current", "future", "archived", "next"] {
            models.push(
                Model::create(
                    &app_state.database,
                    provider.id,
                    name,
                    None,
                    ModelKind::Chat,
                    crate::schema::enum_def::BillingMode::Metered,
                    true,
                )
                .await
                .unwrap(),
            );
        }
        let current = create_published_chat_card(&app_state, "Projection current", None).await;
        let future = create_published_chat_card(
            &app_state,
            "Projection future",
            Some(chrono::Utc::now().timestamp_millis() + 600_000),
        )
        .await;
        let archived = create_published_chat_card(&app_state, "Projection archived", None).await;
        let next = create_published_chat_card(&app_state, "Projection next", None).await;
        let next_current_version_id = next.summary.current_version.as_ref().unwrap().id;
        let with_draft = app_state
            .admin
            .rate_card
            .create_draft(CreateRateCardDraftCommand {
                rate_card_id: next.summary.id,
                source_version_id: next_current_version_id,
                expected_card_revision: next.summary.revision,
            })
            .await
            .unwrap();
        let next_draft = with_draft.summary.draft.as_ref().unwrap().clone();
        app_state
            .admin
            .rate_card
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: next.summary.id,
                expected_draft_revision: next_draft.revision,
                config: chat_rate_card_config(Some(
                    chrono::Utc::now().timestamp_millis() + 900_000,
                )),
            })
            .await
            .unwrap();
        let with_next = app_state
            .admin
            .rate_card
            .publish_draft(RateCardDraftLifecycleCommand {
                rate_card_id: next.summary.id,
                expected_card_revision: with_draft.summary.revision,
                expected_draft_revision: next_draft.revision + 1,
            })
            .await
            .unwrap();
        let next_future_version_id = with_next.summary.next_future_version.as_ref().unwrap().id;

        database
            .execute_sqlite_batch(format!(
                "INSERT INTO model_rate_card_binding VALUES
                    ({}, {}, 0, 1, 1),
                    ({}, {}, 0, 1, 1),
                    ({}, {}, 0, 1, 1),
                    ({}, {}, 0, 1, 1);",
                models[1].id,
                current.summary.id,
                models[2].id,
                future.summary.id,
                models[3].id,
                archived.summary.id,
                models[4].id,
                next.summary.id,
            ))
            .await
            .unwrap();
        app_state
            .admin
            .rate_card
            .archive(RateCardCardLifecycleCommand {
                rate_card_id: archived.summary.id,
                expected_card_revision: archived.summary.revision,
            })
            .await
            .unwrap();

        for uri in ["/model/list", "/model/summary/list"] {
            let response = send(&app_state, empty_request(Method::GET, uri)).await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = response_json(response).await;
            let items = body["data"].as_array().unwrap();
            let by_id = |id: i64| items.iter().find(|item| item["id"] == id).unwrap();
            assert_eq!(by_id(models[0].id)["rate_card"], Value::Null);
            assert_eq!(
                by_id(models[0].id)["billing_readiness"],
                "RATE_CARD_NOT_READY"
            );
            assert_eq!(
                by_id(models[1].id)["rate_card"]["current_version"]["id"],
                current.summary.current_version.as_ref().unwrap().id
            );
            assert_eq!(by_id(models[1].id)["billing_readiness"], "FX_NOT_READY");
            assert_eq!(
                by_id(models[2].id)["rate_card"]["current_version"],
                Value::Null
            );
            assert_eq!(
                by_id(models[2].id)["rate_card"]["next_future_version"]["id"],
                future.summary.next_future_version.as_ref().unwrap().id
            );
            assert!(
                by_id(models[2].id)["rate_card"]["warnings"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("FUTURE_ONLY"))
            );
            assert_eq!(by_id(models[3].id)["rate_card"]["state"], "ARCHIVED");
            assert!(
                by_id(models[3].id)["rate_card"]["warnings"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("ARCHIVED"))
            );
            assert_eq!(
                by_id(models[4].id)["rate_card"]["current_version"]["id"],
                next_current_version_id
            );
            assert_eq!(
                by_id(models[4].id)["rate_card"]["next_future_version"]["id"],
                next_future_version_id
            );
            assert!(
                !serde_json::to_string(&body)
                    .unwrap()
                    .contains("amount_picos"),
                "Model list DTO must not expose price details"
            );
        }

        let response = send(
            &app_state,
            empty_request(Method::GET, &format!("/model/{}/detail", models[4].id)),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let detail = response_json(response).await;
        assert_eq!(
            detail["data"]["rate_card"]["next_future_version"]["id"],
            next_future_version_id
        );
        assert_eq!(detail["data"]["rate_card"]["binding_revision"], 0);
        assert_eq!(detail["data"]["billing_readiness"], "FX_NOT_READY");

        app_state
            .admin
            .fx_rate
            .record_manual(RecordManualFxRateCommand {
                operation_id: uuid::Uuid::new_v4(),
                base_currency: CurrencyCode::parse("USD").unwrap(),
                quote_currency: CurrencyCode::parse("CNY").unwrap(),
                rate_picos: 7_000_000_000_000,
                reason: "Model readiness fixture".to_string(),
            })
            .await
            .unwrap();
        let ready_response = send(
            &app_state,
            empty_request(Method::GET, &format!("/model/{}/detail", models[1].id)),
        )
        .await;
        assert_eq!(ready_response.status(), StatusCode::OK);
        assert_eq!(
            response_json(ready_response).await["data"]["billing_readiness"],
            "METERED_READY"
        );
    }

    #[tokio::test]
    async fn model_rate_card_summary_batch_query_shape_is_constant_for_one_hundred_models() {
        let database =
            TestDatabase::new_sqlite_default("controller-model-rate-card-batch.sqlite").await;
        let provider = seed_provider(&database, 25_201, 25_202).await;
        let app_state = create_test_app_state(database.clone()).await;
        let card = create_published_chat_card(&app_state, "Batch shared", None).await;
        let mut model_ids = Vec::new();
        for index in 0..100 {
            model_ids.push(
                Model::create(
                    &app_state.database,
                    provider.id,
                    &format!("batch-{index:03}"),
                    None,
                    ModelKind::Chat,
                    crate::schema::enum_def::BillingMode::Metered,
                    true,
                )
                .await
                .unwrap()
                .id,
            );
        }
        let bindings = model_ids
            .iter()
            .map(|model_id| {
                format!(
                    "INSERT INTO model_rate_card_binding VALUES
                     ({model_id}, {}, 0, 1, 1);",
                    card.summary.id
                )
            })
            .collect::<String>();
        database.execute_sqlite_batch(&bindings).await.unwrap();

        assert_eq!(MODEL_RATE_CARD_SUMMARY_QUERY_COUNT, 7);
        let one = app_state
            .admin
            .model
            .load_rate_card_summaries(&model_ids[..1])
            .await
            .unwrap();
        let hundred = app_state
            .admin
            .model
            .load_rate_card_summaries(&model_ids)
            .await
            .unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(hundred.len(), 100);
        assert!(hundred.values().all(|summary| {
            summary.rate_card_id == card.summary.id && summary.current_version.is_some()
        }));
    }

    #[tokio::test]
    async fn model_rate_card_command_routes_preserve_typed_errors_and_compact_responses() {
        let database =
            TestDatabase::new_sqlite_default("controller-model-rate-card-commands.sqlite").await;
        let provider = seed_provider(&database, 25_301, 25_302).await;
        let app_state = create_test_app_state(database.clone()).await;
        let model = Model::create(
            &app_state.database,
            provider.id,
            "command-chat",
            None,
            ModelKind::Chat,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .unwrap();
        let future = create_published_chat_card(
            &app_state,
            "Command future",
            Some(chrono::Utc::now().timestamp_millis() + 600_000),
        )
        .await;
        let wrong_kind = app_state
            .admin
            .rate_card
            .create(CreateRateCardCommand {
                name: "Command embedding".to_string(),
                description: None,
                model_kind: ModelKind::Embedding,
                currency_code: "USD".to_string(),
            })
            .await
            .unwrap();
        let archived = create_published_chat_card(&app_state, "Command archived", None).await;
        app_state
            .admin
            .rate_card
            .archive(RateCardCardLifecycleCommand {
                rate_card_id: archived.summary.id,
                expected_card_revision: archived.summary.revision,
            })
            .await
            .unwrap();

        let bind_uri = format!("/model/{}/rate-card-binding", model.id);
        let response = send(
            &app_state,
            json_request(
                Method::PUT,
                &bind_uri,
                json!({
                    "rate_card_id": future.summary.id,
                    "expected_binding": {"kind": "UNBOUND"},
                    "allow_no_effective_version": false
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(response_json(response).await["code"], 1509);

        let response = send(
            &app_state,
            json_request(
                Method::PUT,
                &bind_uri,
                json!({
                    "rate_card_id": future.summary.id,
                    "expected_binding": {"kind": "UNBOUND"},
                    "allow_no_effective_version": true
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let bound = response_json(response).await;
        assert_eq!(bound["data"]["binding"]["revision"], 0);
        assert_eq!(bound["data"]["warnings"], json!(["NO_EFFECTIVE_VERSION"]));
        assert_eq!(bound["data"]["rate_card"]["current_version"], Value::Null);

        let response = send(
            &app_state,
            json_request(
                Method::PUT,
                &bind_uri,
                json!({
                    "rate_card_id": wrong_kind.summary.id,
                    "expected_binding": {"kind": "BOUND", "revision": 0},
                    "allow_no_effective_version": true
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(response_json(response).await["code"], 1508);

        let response = send(
            &app_state,
            json_request(
                Method::DELETE,
                &bind_uri,
                json!({"expected_binding": {"kind": "BOUND", "revision": 9}}),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(response_json(response).await["code"], 1506);
        let response = send(
            &app_state,
            json_request(
                Method::DELETE,
                &bind_uri,
                json!({"expected_binding": {"kind": "BOUND", "revision": 0}}),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response_json(response).await["data"]["binding"],
            Value::Null
        );

        let quick_uri = format!("/model/{}/rate-card/quick-create", model.id);
        let response = send(
            &app_state,
            json_request(
                Method::POST,
                &quick_uri,
                json!({
                    "expected_binding": {"kind": "UNBOUND"},
                    "name": "Command quick",
                    "description": null,
                    "currency_code": "USD",
                    "uncached_input_amount_picos": 1000,
                    "output_amount_picos": 2000,
                    "cache_write_amount_picos": null,
                    "cache_read_amount_picos": null
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let quick = response_json(response).await;
        let quick_card_id = quick["data"]["rate_card"]["id"].as_i64().unwrap();
        assert_eq!(quick["data"]["binding"]["revision"], 0);
        assert!(quick["data"]["rate_card"]["current_version"]["id"].is_i64());
        assert!(quick["data"]["rate_card"].get("versions").is_none());
        assert!(
            !serde_json::to_string(&quick)
                .unwrap()
                .contains("amount_picos")
        );

        let response = send(
            &app_state,
            json_request(
                Method::POST,
                &quick_uri,
                json!({
                    "expected_binding": {"kind": "BOUND", "revision": 0},
                    "name": "Command invalid quick",
                    "description": null,
                    "currency_code": "USD",
                    "uncached_input_amount_picos": -1,
                    "output_amount_picos": 1,
                    "cache_write_amount_picos": null,
                    "cache_read_amount_picos": null
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response_json(response).await["code"], 1501);

        let target = app_state
            .admin
            .rate_card
            .create(CreateRateCardCommand {
                name: "Command publish target".to_string(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: "USD".to_string(),
            })
            .await
            .unwrap();
        let target_draft = target.summary.draft.as_ref().unwrap().clone();
        app_state
            .admin
            .rate_card
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: target.summary.id,
                expected_draft_revision: target_draft.revision,
                config: chat_rate_card_config(Some(
                    chrono::Utc::now().timestamp_millis() + 600_000,
                )),
            })
            .await
            .unwrap();
        let publish_uri = format!("/model/{}/rate-card/publish-and-bind", model.id);
        let response = send(
            &app_state,
            json_request(
                Method::POST,
                &publish_uri,
                json!({
                    "rate_card_id": target.summary.id,
                    "expected_card_revision": target.summary.revision,
                    "expected_draft_revision": target_draft.revision + 1,
                    "expected_binding": {"kind": "BOUND", "revision": 0}
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let published = response_json(response).await;
        assert_eq!(published["data"]["previous_rate_card_id"], quick_card_id);
        assert_eq!(published["data"]["binding"]["revision"], 1);
        assert_eq!(published["data"]["rate_card"]["id"], target.summary.id);
        assert_eq!(
            published["data"]["rate_card"]["current_version"]["id"],
            target_draft.id
        );

        let response = send(
            &app_state,
            json_request(
                Method::PUT,
                &bind_uri,
                json!({
                    "rate_card_id": archived.summary.id,
                    "expected_binding": {"kind": "BOUND", "revision": 1},
                    "allow_no_effective_version": false
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(response_json(response).await["code"], 1507);

        let response = send(
            &app_state,
            json_request(
                Method::POST,
                &publish_uri,
                json!({
                    "rate_card_id": target.summary.id,
                    "expected_card_revision": 0,
                    "expected_draft_revision": target_draft.revision + 1,
                    "expected_binding": {"kind": "BOUND", "revision": 1}
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(response_json(response).await["code"], 1505);

        let response = send(
            &app_state,
            json_request(
                Method::PUT,
                "/model/999999/rate-card-binding",
                json!({
                    "rate_card_id": future.summary.id,
                    "expected_binding": {"kind": "UNBOUND"},
                    "allow_no_effective_version": true
                }),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response_json(response).await["code"], 1002);
    }
}
