use crate::{
    config::ClientIdentityConfig, ingress::client_identity::ClientIdentityResolver,
    service::provider_balance::tests::Fixture,
};
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use cyder_domain::channel::ChannelType;
use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};
use tower::ServiceExt;

#[tokio::test]
async fn provider_detail_http_missing_and_deleted_are_not_found() {
    let fixture = Fixture::new(HashMap::new(), None, 16, Duration::from_secs(5)).await;
    let token = fixture
        .state
        .auth()
        .bootstrap_admin("sufficiently long test admin password 123")
        .await
        .unwrap()
        .access_token;
    let (id, _) = fixture.seed(ChannelType::Deepseek, &[], false).await;
    cyder_database::provider::ProviderRepository::delete_with_dependents(
        fixture.state.database(),
        id,
    )
    .await
    .unwrap();
    for id in [123, id] {
        let mut request = Request::builder()
            .uri(format!("/api/admin/provider/{id}/detail"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32000))));
        let response = crate::controller::create_application_router(
            fixture.state.clone(),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        )
        .with_state(fixture.state.clone())
        .oneshot(request)
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    assert_eq!(fixture.call_count(), 0);
    fixture.close().await;
}
