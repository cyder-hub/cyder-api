use super::*;
use crate::service::app_state::create_test_app_state;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn price_simulation_http_rejects_unknown_fields_limits_and_returns_exact_draft_lines() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (db, _) =
        crate::service::price_simulation::tests::fixture("price-simulation-route.sqlite").await;
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("mock upstream must bind; never skip this regression");
    let address = listener.local_addr().unwrap();
    let upstream = axum::Router::new().fallback(move || {
        let counter = counter.clone();
        async move {
            counter.fetch_add(1, Ordering::SeqCst);
            axum::Json(json!({"unexpected_generation":true}))
        }
    });
    let task = tokio::spawn(async move {
        axum::serve(listener, upstream).await.unwrap();
    });
    let config = json!({"base_url_override":format!("http://{address}/v1"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}});
    db.execute_batch(format!("BEGIN; INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(3,1,TRUE,'QUEUE',2,'DEEPSEEK',2,'{}'); UPDATE provider SET current_version_id=3,revision=1,updated_at=2 WHERE id=1; COMMIT;",config.to_string().replace('\'',"''"))).await.unwrap();
    let state = create_test_app_state(db.clone()).await;
    let router = create_price_simulation_router().with_state(state.clone());
    let pricing = json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":"0","items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":"7"},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null});
    let draft = json!({"scene":"CONVERSATION","currency":"USD","pricing_at":1,"pricing_payload":pricing,"schedule_id":null,"usage":{}});
    let model = json!({"expected_model_revision":0,"expected_profile_revision":0,"scene":"CONVERSATION","pricing_at":10,"usage":{"quantities":[{"key":cyder_domain::usage::v2::TOKEN_INPUT_STANDARD,"value":{"state":"KNOWN","quantity":"3"}}]}});
    for (body, status) in [
        (model.clone(), StatusCode::OK),
        (
            {
                let mut value = model.clone();
                value["expected_model_revision"] = json!(1);
                value
            },
            StatusCode::CONFLICT,
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::post("/model/10/price-simulation")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        let response: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        if status == StatusCode::OK {
            assert_eq!(response["data"]["subtotal_after_adjustment_picos"], "10");
            assert_eq!(response["data"]["context"]["kind"], "MODEL_BINDING");
        } else {
            assert_eq!(response["symbol"], "PRICE_SIMULATION_CONTEXT_CONFLICT");
        }
    }
    for (body, expected) in [
        (draft.clone(), StatusCode::OK),
        (
            {
                let mut v = draft.clone();
                v["wallet_debit_enabled"] = json!(true);
                v
            },
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::post("/rate-card/price-simulation")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        if expected == StatusCode::OK {
            assert_eq!(body["data"]["subtotal_after_adjustment_picos"], "7");
            assert_eq!(body["data"]["context"]["kind"], "DRAFT");
            assert!(body["data"].get("wallet").is_none());
        }
    }
    let response = router
        .oneshot(
            Request::post("/rate-card/price-simulation")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(" ".repeat(PRICE_SIMULATION_BODY_BYTES + 1)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "both real HTTP price routes must remain independent of upstream calls"
    );
    task.abort();
    let _ = task.await;
    db.runtime().close_and_drain().await;
}

#[test]
fn price_simulation_openapi_matches_closed_requests_response_and_string_amounts() {
    let rate: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-rate-card.openapi.yaml"
    ))
    .unwrap();
    let model: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../docs/openapi/manager-provider.openapi.yaml"
    ))
    .unwrap();
    assert!(rate["paths"]["/api/admin/rate-card/price-simulation"]["post"].is_mapping());
    assert!(model["paths"]["/api/admin/model/{id}/price-simulation"]["post"].is_mapping());
    for name in [
        "ModelPriceSimulationRequest",
        "DraftPriceSimulationRequest",
        "SimulationUsage",
        "PriceSimulationResponse",
        "PriceSimulationContext",
        "PriceSimulationLine",
        "PriceSimulationIssue",
    ] {
        assert_eq!(
            rate["components"]["schemas"][name]["additionalProperties"].as_bool(),
            Some(false)
        );
    }
    assert!(
        rate["components"]["schemas"]["PriceSimulationLine"]["properties"]["pricing_quantity"]
            .is_null()
    );
    for name in ["quantity", "unit_amount_picos", "amount_picos"] {
        assert_eq!(
            rate["components"]["schemas"]["PriceSimulationLine"]["properties"][name]["type"]
                .as_str(),
            Some("string")
        );
    }
    assert_eq!(
        rate["components"]["schemas"]["SimulationUsage"]["properties"]["quantities"]["maxItems"]
            .as_u64(),
        Some(32)
    );
    assert_eq!(
        rate["components"]["schemas"]["SimulationUsage"]["properties"]["images"]["maxItems"]
            .as_u64(),
        Some(32)
    );
}
