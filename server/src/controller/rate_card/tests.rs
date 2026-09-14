use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header::CONTENT_TYPE},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::service::app_state::create_test_app_state;
use cyder_database::TestDatabase;
use cyder_database::rate_card::RateCardV1Repository;

async fn send(state: &Arc<AppState>, payload: Value) -> (StatusCode, Value) {
    let response = create_rate_card_router()
        .with_state(Arc::clone(state))
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/rate-card/preview")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

fn pricing() -> Value {
    json!({
        "standard": {
            "base": {
                "min_total_input_tokens": 0,
                "items": [
                    {
                        "meter": "token.uncached_input",
                        "amount_picos": 1000,
                        "pricing_quantity": 1000,
                        "charge_trigger": null
                    },
                    {
                        "meter": "request.count",
                        "amount_picos": 5,
                        "pricing_quantity": 1,
                        "charge_trigger": "UPSTREAM_DISPATCHED"
                    }
                ]
            },
            "tiers": []
        },
        "scheduled": null
    })
}

#[test]
fn repeated_version_features_are_deduplicated_and_invalid_values_are_rejected() {
    assert_eq!(
        parse_version_features(Some(
            "version_feature=HAS_CURRENT&version_feature=HAS_FUTURE&version_feature=HAS_CURRENT"
        ))
        .unwrap(),
        vec![
            RateCardVersionFeature::HasCurrent,
            RateCardVersionFeature::HasFuture,
        ]
    );
    assert!(parse_version_features(Some("version_feature=HAS_DRAFT")).is_err());
}

#[tokio::test]
async fn create_with_version_persists_a_ready_card_in_one_request() {
    let database = TestDatabase::new_sqlite_default("rate-card-create-with-version.sqlite").await;
    let state = create_test_app_state(database.clone()).await;
    let response = create_rate_card_router()
        .with_state(Arc::clone(&state))
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/rate-card/with-version")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "name": "One-shot card",
                        "description": null,
                        "model_kind": "CHAT",
                        "currency_code": "USD",
                        "effective_from": chrono::Utc::now().timestamp_millis() + 10_000,
                        "pricing_schema_version": 1,
                        "pricing": pricing()
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["name"], "One-shot card");
    assert_eq!(body["data"]["revision"], 1);
    assert_eq!(body["data"]["versions"].as_array().unwrap().len(), 1);
    let cards = RateCardV1Repository::list(&database).await.unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].root.revision, 1);
    assert_eq!(cards[0].versions.len(), 1);
}

#[tokio::test]
async fn r97_create_with_version_rejects_schema_pricing_and_time_before_writes() {
    let database = TestDatabase::new_sqlite_default("r97-rate-card-create-invalid.sqlite").await;
    let state = create_test_app_state(database.clone()).await;
    let invalid_pricing = json!({
        "standard": {
            "base": {
                "min_total_input_tokens": 0,
                "items": []
            },
            "tiers": []
        },
        "scheduled": null
    });
    for (name, schema_version, effective_from, pricing) in [
        (
            "invalid-schema",
            2,
            chrono::Utc::now().timestamp_millis() + 60_000,
            pricing(),
        ),
        (
            "invalid-pricing",
            1,
            chrono::Utc::now().timestamp_millis() + 60_000,
            invalid_pricing,
        ),
        ("invalid-time", 1, -1, pricing()),
    ] {
        let response = create_rate_card_router()
            .with_state(Arc::clone(&state))
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/rate-card/with-version")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "name": name,
                            "description": null,
                            "model_kind": "CHAT",
                            "currency_code": "USD",
                            "effective_from": effective_from,
                            "pricing_schema_version": schema_version,
                            "pricing": pricing
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {body}");
        assert_eq!(body["code"], 1001, "{name}: {body}");
    }
    assert!(
        RateCardV1Repository::list(&database)
            .await
            .unwrap()
            .is_empty(),
        "invalid atomic create inputs must leave no Root or Version"
    );
}

#[tokio::test]
async fn inline_preview_uses_the_runtime_rating_contract_without_writes() {
    let database = TestDatabase::new_sqlite_default("rate-card-inline-preview.sqlite").await;
    let state = create_test_app_state(database.clone()).await;
    let before = RateCardV1Repository::list(&database).await.unwrap().len();

    let (status, body) = send(
        &state,
        json!({
            "source": "INLINE_PRICING",
            "model_kind": "CHAT",
            "currency_code": "USD",
            "pricing_schema_version": 1,
            "pricing": pricing(),
            "usage": {
                "token.uncached_input": 100,
                "request.count": 1
            },
            "pricing_at": 1_700_000_000_000_i64,
            "request_outcome": "UPSTREAM_SUCCESS"
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["source"], "INLINE_PRICING");
    assert_eq!(body["data"]["rate_card_id"], Value::Null);
    assert_eq!(body["data"]["selected_profile"], "STANDARD");
    assert_eq!(body["data"]["coverage"], "USAGE_AWARE");
    assert_eq!(body["data"]["complete"], true);
    assert_eq!(body["data"]["total_amount_picos"], 105);
    assert_eq!(
        RateCardV1Repository::list(&database).await.unwrap().len(),
        before
    );

    let (status, body) = send(
        &state,
        json!({
            "source": "INLINE_PRICING",
            "model_kind": "CHAT",
            "currency_code": "USD",
            "pricing_schema_version": 1,
            "pricing": pricing(),
            "usage": { "request.count": 0 },
            "request_outcome": "UPSTREAM_SUCCESS"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], 1001);
}

#[tokio::test]
async fn persisted_version_preview_uses_the_saved_payload_without_writes() {
    let database = TestDatabase::new_sqlite_default("rate-card-persisted-preview.sqlite").await;
    let state = create_test_app_state(database.clone()).await;
    let card = state
        .admin()
        .rate_card
        .create(CreateRateCardInput {
            name: "Persisted preview".into(),
            description: None,
            model_kind: ModelKind::Chat,
            currency_code: "USD".into(),
        })
        .await
        .unwrap();
    let card = state
        .admin()
        .rate_card
        .create_version(
            card.summary.id,
            CreateRateCardVersionInput {
                expected_revision: card.summary.revision,
                effective_from: chrono::Utc::now().timestamp_millis() + 1_000,
                pricing_schema_version: 1,
                pricing: serde_json::from_value(pricing()).unwrap(),
            },
        )
        .await
        .unwrap();
    let version = card.versions.first().unwrap();
    let before = state.admin().rate_card.get(card.summary.id).await.unwrap();

    let (status, body) = send(
        &state,
        json!({
            "source": "PERSISTED_VERSION",
            "rate_card_id": card.summary.id,
            "version_id": version.summary.id,
            "usage": {
                "token.uncached_input": 100,
                "request.count": 1
            },
            "request_outcome": "UPSTREAM_SUCCESS"
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["source"], "PERSISTED_VERSION");
    assert_eq!(body["data"]["rate_card_id"], card.summary.id);
    assert_eq!(body["data"]["version_id"], version.summary.id);
    assert_eq!(body["data"]["version_no"], version.summary.version_no);
    assert_eq!(body["data"]["selected_profile"], "STANDARD");
    assert_eq!(body["data"]["total_amount_picos"], 105);
    assert_eq!(
        state.admin().rate_card.get(card.summary.id).await.unwrap(),
        before
    );
}
