use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header::CONTENT_TYPE},
};
use serde_json::{Value, json};
use tower::util::ServiceExt;

use super::create_model_controller_router;
use crate::service::admin::rate_card::CreateRateCardInput;
use crate::service::app_state::{AppState, create_test_app_state};
use cyder_database::TestDatabase;
use cyder_database::provider::{NewProvider, ProviderRepository};
use cyder_domain::channel::{
    CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, KnownApiRootConfig,
};
use cyder_domain::cost::rate_card::{
    PRICING_SCHEMA_VERSION, PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1,
};
use cyder_domain::enums::ProviderApiKeyMode;
use cyder_domain::usage::UsageMeter;

async fn app_state(name: &str) -> Arc<AppState> {
    let database = TestDatabase::new_sqlite_default(name).await;
    ProviderRepository::create(
        &database,
        &NewProvider {
            id: 7_101,
            provider_key: "controller-provider".to_string(),
            name: "Controller Provider".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::Openai,
                ),
                base_url_override: Some("https://controller.example.com/v1".to_string()),
                use_proxy: false,
            }),
        },
    )
    .await
    .expect("provider fixture should persist");
    create_test_app_state(database).await
}

async fn send(
    app_state: &Arc<AppState>,
    method: Method,
    uri: &str,
    payload: Value,
) -> (StatusCode, Value) {
    let response = create_model_controller_router()
        .with_state(Arc::clone(app_state))
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                .unwrap(),
        )
        .await
        .expect("model router should respond");
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (status, body)
}

fn pricing() -> PricingPayloadV1 {
    PricingPayloadV1 {
        standard: Some(PriceProfileV1 {
            base: PriceBandV1 {
                min_total_input_tokens: 0,
                items: vec![PriceItemV1 {
                    meter: UsageMeter::TokenUncachedInput,
                    amount_picos: 1_000,
                    pricing_quantity: 1_000,
                    charge_trigger: None,
                }],
            },
            tiers: Vec::new(),
        }),
        scheduled: None,
    }
}

#[tokio::test]
async fn model_create_endpoint_returns_channel_and_billing_projection() {
    let state = app_state("controller-model-terminal-create.sqlite").await;
    let (status, body) = send(
        &state,
        Method::POST,
        "/model",
        json!({
            "provider_id": 7101,
            "public_name": "controller-model",
            "upstream_model_name": "upstream-model",
            "model_kind": "CHAT",
            "billing_mode": "FREE"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["public_name"], "controller-model");
    assert_eq!(body["data"]["upstream_model_name"], "upstream-model");
    assert_eq!(body["data"]["revision"], 0);
    assert!(
        body["data"]["current_version_id"]
            .as_i64()
            .is_some_and(|id| id > 0)
    );
    assert!(body["data"].get("model_name").is_none());
    assert!(body["data"].get("real_model_name").is_none());
    assert!(body["data"].get("source_config").is_none());
    assert_eq!(body["data"]["channel"]["provider_id"], 7101);
    assert_eq!(body["data"]["channel"]["channel_type"], "OPENAI");
    assert_eq!(body["data"]["channel"]["executable"], true);
    assert_eq!(
        body["data"]["channel"]["candidate_apis"][0]["api_id"],
        "responses"
    );
    assert!(
        body["data"]["channel"]["candidate_apis"]
            .as_array()
            .unwrap()
            .iter()
            .any(|api| api["api_id"] == "chat_completions")
    );
    assert_eq!(body["data"]["billing_readiness"], "FREE");
}

#[tokio::test]
async fn model_rate_card_endpoint_requires_revision_and_returns_terminal_binding() {
    let state = app_state("controller-model-terminal-rate-card.sqlite").await;
    let (_, created) = send(
        &state,
        Method::POST,
        "/model",
        json!({
            "provider_id": 7101,
            "public_name": "billable-model",
            "model_kind": "CHAT",
            "billing_mode": "FREE"
        }),
    )
    .await;
    let model_id = created["data"]["id"].as_i64().unwrap();
    let card = state
        .admin()
        .rate_card
        .create(CreateRateCardInput {
            name: "Controller USD".to_string(),
            description: None,
            model_kind: cyder_domain::enums::ModelKind::Chat,
            currency_code: "USD".to_string(),
        })
        .await
        .unwrap();
    let card = state
        .admin()
        .rate_card
        .create_version_effective_now_for_test(
            card.summary.id,
            card.summary.revision,
            PRICING_SCHEMA_VERSION,
            pricing(),
        )
        .await
        .unwrap();

    let (status, body) = send(
        &state,
        Method::PUT,
        &format!("/model/{model_id}/rate-card"),
        json!({
            "expected_revision": 0,
            "billing_mode": "METERED",
            "current_rate_card_id": card.summary.id
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["revision"], 1);
    assert_eq!(body["data"]["current_rate_card_id"], card.summary.id);
    assert_eq!(
        body["data"]["rate_card"]["current_version"]["version_no"],
        1
    );

    let (stale_status, _) = send(
        &state,
        Method::PUT,
        &format!("/model/{model_id}/rate-card"),
        json!({
            "expected_revision": 0,
            "billing_mode": "FREE",
            "current_rate_card_id": null
        }),
    )
    .await;
    assert_eq!(stale_status, StatusCode::INTERNAL_SERVER_ERROR);
}
