use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiId},
    enums::RequestOperation,
};

use std::{net::SocketAddr, sync::Arc};

use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{Method, Request, StatusCode},
};
use cyder_database::TestDatabase;
use tower::ServiceExt;

use crate::{
    config::ClientIdentityConfig, ingress::client_identity::ClientIdentityResolver,
    proxy::create_proxy_router, service::app_state::create_test_app_state,
};

fn unauthenticated_request(method: Method, path: &str) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:30000".parse::<SocketAddr>().unwrap(),
    ));
    request
}

fn identity_resolver() -> Arc<ClientIdentityResolver> {
    Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default()))
}

#[test]
fn four_public_generation_contracts_execute_conversation_without_legacy_generation_facts() {
    for contract in [
        ApiRequestContractId::ChatCompletions,
        ApiRequestContractId::Responses,
        ApiRequestContractId::AnthropicMessages,
        ApiRequestContractId::GeminiGenerateContent,
    ] {
        assert!(
            contract
                .implemented_operations()
                .contains(&RequestOperation::Conversation)
        );
    }
}

#[test]
fn utility_contracts_remain_explicit() {
    assert!(
        ApiRequestContractId::OpenaiEmbeddings
            .implemented_operations()
            .contains(&RequestOperation::Embedding)
    );
    assert!(
        ApiRequestContractId::GeminiCountTokens
            .implemented_operations()
            .contains(&RequestOperation::CountTokens)
    );
    assert_eq!(ChannelApiId::Rerank.as_str(), "rerank");
}

#[tokio::test]
async fn four_protocol_generation_routes_reach_current_auth_pipeline() {
    let database = TestDatabase::new_sqlite_default("r102-core-four-protocol.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    for path in [
        "/openai/v1/chat/completions",
        "/responses/v1/responses",
        "/anthropic/v1/messages",
        "/gemini/v1beta/models/example:generateContent",
    ] {
        let response = create_proxy_router(identity_resolver())
            .with_state(Arc::clone(&app_state))
            .oneshot(unauthenticated_request(Method::POST, path))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert!(response.headers().contains_key("x-request-id"), "{path}");
    }
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn utilities_and_image_routes_use_the_current_router_contract() {
    let database = TestDatabase::new_sqlite_default("r102-core-utility-images.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    for path in [
        "/openai/v1/embeddings",
        "/openai/v1/rerank",
        "/openai/v1/images/generations",
        "/openai/v1/images/edits",
    ] {
        let post = create_proxy_router(identity_resolver())
            .with_state(Arc::clone(&app_state))
            .oneshot(unauthenticated_request(Method::POST, path))
            .await
            .unwrap();
        assert_eq!(post.status(), StatusCode::UNAUTHORIZED, "{path}");

        let wrong_method = create_proxy_router(identity_resolver())
            .with_state(Arc::clone(&app_state))
            .oneshot(unauthenticated_request(Method::GET, path))
            .await
            .unwrap();
        assert_eq!(
            wrong_method.status(),
            StatusCode::METHOD_NOT_ALLOWED,
            "{path}"
        );
    }
    database.runtime().close_and_drain().await;
}
