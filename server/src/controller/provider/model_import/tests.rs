use super::*;
use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn default_import_has_strict_bounded_http_contract_and_per_item_results() {
    let (state, _, provider) =
        crate::service::admin::model::audit_tests::fixture("model-import-controller.sqlite").await;
    let router = super::super::create_provider_router()
        .with_state(state.clone())
        .layer(axum::Extension(
            crate::service::admin::model::audit_tests::actor(
                cyder_domain::user::UserOperation::ProviderManagement,
            ),
        ));
    let path = format!("/provider/{provider}/models/import");
    for (payload,status) in [
        (json!({"expected_provider_revision":0,"upstream_ids":["One"," bad ","One","Two"]}).to_string(),StatusCode::OK),
        (json!({"expected_provider_revision":0,"upstream_ids":[]}).to_string(),StatusCode::BAD_REQUEST),
        (json!({"expected_provider_revision":0,"upstream_ids":vec!["One";101]}).to_string(),StatusCode::BAD_REQUEST),
        (json!({"expected_provider_revision":0,"upstream_ids":["One"],"discovery_token":"not needed"}).to_string(),StatusCode::BAD_REQUEST),
        (json!({"expected_provider_revision":0,"upstream_ids":["One"],"capabilities":["IMAGE_GENERATION"]}).to_string(),StatusCode::BAD_REQUEST),
        (" ".repeat(IMPORT_REQUEST_BYTES+1),StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        let response=router.clone().oneshot(Request::post(&path).header(header::CONTENT_TYPE,"application/json").body(Body::from(payload)).unwrap()).await.unwrap();
        assert_eq!(response.status(),status);
        let body:Value=serde_json::from_slice(&to_bytes(response.into_body(),1024*1024).await.unwrap()).unwrap();
        if status==StatusCode::OK { assert_eq!(body["data"]["results"].as_array().unwrap().len(),3);assert_eq!(body["data"]["results"][0]["status"],"CREATED");assert_eq!(body["data"]["results"][1]["reason"],"INVALID_NAME"); }
        if status==StatusCode::PAYLOAD_TOO_LARGE { assert_eq!(body["symbol"],"MODEL_IMPORT_BODY_TOO_LARGE"); }
    }
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}
