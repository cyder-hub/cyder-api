use super::*;
use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn strict_batch_payload_rejects_null_duplicate_mixed_and_card_fields_with_bounded_http() {
    let (state, _, provider) =
        crate::service::admin::model::audit_tests::fixture("batch-http.sqlite").await;
    let imported = state
        .admin()
        .model
        .import_models(
            provider,
            crate::service::admin::model::import_models::ImportModelsRequest {
                expected_provider_revision: 0,
                upstream_ids: vec!["One".into()],
            },
        )
        .await
        .unwrap();
    let id = imported.results[0].model_id.unwrap();
    let router = super::super::create_model_controller_router()
        .with_state(state.clone())
        .layer(axum::Extension(
            crate::service::admin::model::audit_tests::actor(
                cyder_domain::user::UserOperation::ModelManagement,
            ),
        ));
    let valid = json!({"kind":"MODEL_STATE","targets":[{"model_id":id,"expected_revision":0}],"patch":{"is_enabled":false}});
    let mut invalid = Vec::new();
    for patch in [
        json!({}),
        json!({"is_enabled":null}),
        json!({"is_enabled":false,"rate_card_id":123}),
        json!({"wallet_debit_enabled":false}),
        json!({"is_enabled":"false"}),
    ] {
        let mut value = valid.clone();
        value["patch"] = patch;
        invalid.push(value);
    }
    let mut duplicate = valid.clone();
    duplicate["targets"] =
        json!([{"model_id":id,"expected_revision":0},{"model_id":id,"expected_revision":0}]);
    invalid.push(duplicate);
    let mut mixed = valid.clone();
    mixed["scene"] = json!("CONVERSATION");
    invalid.push(mixed);
    let mut missing = valid.clone();
    missing["targets"] = json!([{"model_id":id}]);
    invalid.push(missing);
    let mut too_many = valid.clone();
    too_many["targets"] = json!(
        (1..=101)
            .map(|model_id| json!({"model_id":model_id,"expected_revision":0}))
            .collect::<Vec<_>>()
    );
    invalid.push(too_many);
    invalid.push(json!({"kind":"ACCOUNTING","targets":[{"model_id":id,"expected_revision":0}],"scene":"CONVERSATION","patch":{"cost_included":false}}));
    invalid.push(json!({"kind":"ACCOUNTING","targets":[{"model_id":id,"expected_revision":0,"expected_profile_revision":0}],"scene":"CONVERSATION","patch":{"wallet_debit_enabled":null}}));
    for path in ["/model/batch-update/preview", "/model/batch-update"] {
        for payload in &invalid {
            let response = router
                .clone()
                .oneshot(
                    Request::post(path)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(payload.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{payload}");
        }
        let response = router
            .clone()
            .oneshot(
                Request::post(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(" ".repeat(BATCH_REQUEST_BYTES + 1)))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(body["symbol"], "MODEL_BATCH_BODY_TOO_LARGE");
        let response = router
            .clone()
            .oneshot(
                Request::post(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(valid.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(
            body["data"]["results"][0]["status"],
            if path.ends_with("preview") {
                "READY"
            } else {
                "APPLIED"
            }
        );
    }
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}
