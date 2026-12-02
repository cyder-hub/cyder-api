use super::*;
use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn directory_route_rejects_unknown_fields_body_limit_and_invalid_saved_selections() {
    let (db, state, provider, credential) =
        crate::service::model_discovery::service::tests::fixture(
            "model-discovery-controller.sqlite",
            ChannelType::Openai,
            "http://127.0.0.1:1/v1",
        )
        .await;
    let router = super::super::create_provider_router().with_state(state.clone());
    let path = format!("/provider/{provider}/model-discovery");
    for (body, expected) in [
        (
            json!({"credential_id":credential,"url":"http://arbitrary.example"}).to_string(),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"credential_id":credential,"secret":"never accepted"}).to_string(),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"credential_id":0}).to_string(),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"credential_id":credential+1}).to_string(),
            StatusCode::NOT_FOUND,
        ),
        (
            " ".repeat(DISCOVERY_REQUEST_BYTES + 1),
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::post(&path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        if expected == StatusCode::PAYLOAD_TOO_LARGE {
            assert_eq!(value["symbol"], "MODEL_DISCOVERY_BODY_TOO_LARGE");
        }
    }
    let permit = state
        .infra()
        .model_discovery_admission()
        .try_acquire(provider)
        .unwrap();
    let response = router
        .oneshot(
            Request::post(&path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"credential_id":credential}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let value: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
            .unwrap();
    assert_eq!(value["symbol"], "MODEL_DISCOVERY_BUSY");
    drop(permit);
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}
