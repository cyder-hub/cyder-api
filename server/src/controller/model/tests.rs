use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header::CONTENT_TYPE},
};
use serde_json::{Value, json};
use tower::util::ServiceExt;

use crate::service::admin::fx_rate::RecordManualFxRateCommand;
use crate::service::admin::model::MODEL_RATE_CARD_SUMMARY_QUERY_COUNT;
use crate::service::admin::rate_card::{
    CreateRateCardCommand, CreateRateCardDraftCommand, RateCardCardLifecycleCommand,
    RateCardDetail, RateCardDraftLifecycleCommand, ReplaceRateCardDraftCommand,
};
use crate::service::app_state::{AppState, create_test_app_state};
use cyder_database::TestDatabase;
use cyder_database::provider::{NewProvider, NewUpstreamSource, UpdateProviderData};
use cyder_domain::cost::rate_card::{
    CurrencyCode, PriceBandCandidate, PriceItemCandidate, RateCardConfigCandidate,
};
use cyder_domain::enums::{ModelKind, ProviderApiKeyMode, UpstreamProfileType};
use cyder_domain::provider::{Provider, UpstreamSource};
use cyder_domain::usage::UsageMeter;

use super::create_model_controller_router;

async fn seed_provider(
    database: &cyder_database::runtime::DatabaseRuntime,
    provider_id: i64,
    source_id: i64,
) -> Provider {
    cyder_database::provider::ProviderRepository::create(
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
            reported_cost_profile: cyder_domain::enums::ReportedCostProfile::None,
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
    database: &cyder_database::runtime::DatabaseRuntime,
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
    cyder_database::provider::UpstreamSourceRepository::create(
        database,
        &NewUpstreamSource {
            id: source_id,
            provider_id,
            profile_type,
            reported_cost_profile: cyder_domain::enums::ReportedCostProfile::None,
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

async fn preview_and_apply_source_config(
    app_state: &Arc<AppState>,
    model_id: i64,
    source_config: Value,
) -> axum::response::Response {
    let preview = send(
        app_state,
        json_request(
            Method::POST,
            &format!("/model/{model_id}/source-config/preview"),
            source_config.clone(),
        ),
    )
    .await;
    let status = preview.status();
    let preview = response_json(preview).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "Source Config Preview failed: {preview}"
    );
    send(
        app_state,
        json_request(
            Method::POST,
            &format!("/model/{model_id}/source-config/apply"),
            json!({
                "source_config": source_config,
                "contract_version": preview["data"]["public_name_impact"]["contract_version"],
                "state_fingerprint": preview["data"]["state_fingerprint"]
            }),
        ),
    )
    .await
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
        .admin()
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
        .admin()
        .rate_card
        .replace_draft(ReplaceRateCardDraftCommand {
            rate_card_id: created.summary.id,
            expected_draft_revision: draft.revision,
            config: chat_rate_card_config(effective_from),
        })
        .await
        .unwrap();
    app_state
        .admin()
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
        assert_eq!(create_body["data"]["is_direct_access_enabled"], true);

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
                    "is_direct_access_enabled": true,
                }),
            ),
        )
        .await;
        assert_eq!(immutable_kind_response.status(), StatusCode::BAD_REQUEST);
        let immutable_kind_body = response_json(immutable_kind_response).await;
        assert_eq!(immutable_kind_body["code"], 1001);
        assert!(
            immutable_kind_body["msg"]
                .as_str()
                .is_some_and(|message| message.contains("unknown field `model_kind`"))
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
            if !uri.ends_with("/source-config") {
                let model_data = if uri.ends_with("/list") || uri.ends_with("/summary/list") {
                    &body["data"][0]
                } else if uri.ends_with("/detail") {
                    &body["data"]["model"]
                } else {
                    &body["data"]
                };
                assert_eq!(model_data["is_direct_access_enabled"], true);
            }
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

        let direct_replace = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/model/{model_id}/source-config"),
                json!({"source_selection_mode": "EXPLICIT", "bindings": []}),
            ),
        )
        .await;
        assert_eq!(direct_replace.status(), StatusCode::METHOD_NOT_ALLOWED);

        let replace_empty = preview_and_apply_source_config(
            &app_state,
            model_id,
            json!({"source_selection_mode": "EXPLICIT", "bindings": []}),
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
                    "is_direct_access_enabled": false,
                }),
            ),
        )
        .await;
        assert_eq!(core_update.status(), StatusCode::OK);
        let core_update_body = response_json(core_update).await;
        assert_eq!(core_update_body["data"]["billing_mode"], "FREE");
        assert_eq!(core_update_body["data"]["is_direct_access_enabled"], false);
        let free_detail = send(
            &app_state,
            empty_request(Method::GET, &format!("/model/{model_id}/detail")),
        )
        .await;
        assert_eq!(free_detail.status(), StatusCode::OK);
        let free_detail_body = response_json(free_detail).await;
        assert_eq!(free_detail_body["data"]["billing_readiness"], "FREE");
        assert_eq!(
            free_detail_body["data"]["model"]["is_direct_access_enabled"], false,
            "Manager detail must continue exposing a direct-disabled Model"
        );
        let explain_after_direct_close = send(
            &app_state,
            empty_request(
                Method::GET,
                &format!("/model/{model_id}/source-config/explain"),
            ),
        )
        .await;
        assert_eq!(
            explain_after_direct_close.status(),
            StatusCode::OK,
            "Source Explain must remain available when downstream direct access is closed"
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

        let restore_config = preview_and_apply_source_config(
            &app_state,
            model_id,
            json!({
                "source_selection_mode": "EXPLICIT",
                "bindings": [{"source_id": 24102, "is_default": true}]
            }),
        )
        .await;
        assert_eq!(restore_config.status(), StatusCode::OK);

        cyder_database::provider::ProviderRepository::update(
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
        cyder_database::model::ModelRepository::update(
            &test_db_context,
            model_id,
            &cyder_database::model::UpdateModelData {
                model_name: None,
                real_model_name: Some(None),
                billing_mode: None,
                is_enabled: Some(false),
                is_direct_access_enabled: None,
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
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-model-source-config-ownership-http.sqlite")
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
            cyder_database::model::ModelRepository::get_by_name_and_provider_id(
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
            cyder_database::model::ModelRepository::create(
                &app_state.database(),
                provider.id,
                name,
                None,
                ModelKind::Chat,
                cyder_domain::enums::BillingMode::Metered,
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
        .admin()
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
        .admin()
        .rate_card
        .replace_draft(ReplaceRateCardDraftCommand {
            rate_card_id: next.summary.id,
            expected_draft_revision: next_draft.revision,
            config: chat_rate_card_config(Some(chrono::Utc::now().timestamp_millis() + 900_000)),
        })
        .await
        .unwrap();
    let with_next = app_state
        .admin()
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
        .admin()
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
        .admin()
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
            cyder_database::model::ModelRepository::create(
                &app_state.database(),
                provider.id,
                &format!("batch-{index:03}"),
                None,
                ModelKind::Chat,
                cyder_domain::enums::BillingMode::Metered,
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
        .admin()
        .model
        .load_rate_card_summaries(&model_ids[..1])
        .await
        .unwrap();
    let hundred = app_state
        .admin()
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
    let model = cyder_database::model::ModelRepository::create(
        &app_state.database(),
        provider.id,
        "command-chat",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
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
        .admin()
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
        .admin()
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
        .admin()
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
        .admin()
        .rate_card
        .replace_draft(ReplaceRateCardDraftCommand {
            rate_card_id: target.summary.id,
            expected_draft_revision: target_draft.revision,
            config: chat_rate_card_config(Some(chrono::Utc::now().timestamp_millis() + 600_000)),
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
