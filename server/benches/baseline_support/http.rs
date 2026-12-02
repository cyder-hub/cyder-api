use super::seed::Fixture;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Method, Request, StatusCode},
};
use cyder_api::{
    config::CONFIG,
    controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver,
    service::app_state::{AppState, create_app_state},
};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
};
use tower::ServiceExt;

pub struct Application {
    pub state: Arc<AppState>,
    pub router: Router,
}
impl Application {
    pub async fn new(fixture: &Fixture) -> Self {
        let generator = fixture.database.runtime().id_generator().clone();
        static ID: OnceLock<()> = OnceLock::new();
        ID.get_or_init(|| {
            assert!(
                cyder_api::service::id_generator::install_process_id_generator(generator.clone())
                    .is_ok()
            )
        });
        let state = create_app_state(fixture.database.runtime(), generator).await;
        let router = create_application_router(
            state.clone(),
            Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
        )
        .with_state(state.clone());
        Self { state, router }
    }
    pub async fn login(&self, fixture: &Fixture, index: usize) -> String {
        let username = if index == 0 {
            "admin".into()
        } else {
            format!("benchmark_{index:02}")
        };
        let response = self
            .call(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":username,"password":fixture.password})),
            )
            .await
            .unwrap();
        response["access_token"].as_str().unwrap().into()
    }
    pub async fn call(
        &self,
        method: Method,
        path: &str,
        access: Option<&str>,
        body: Option<Value>,
    ) -> Result<Value, String> {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("origin", "http://127.0.0.1:29528")
            .header("sec-fetch-site", "same-origin")
            .header("x-cyder-auth", "1");
        if let Some(access) = access {
            builder = builder.header("authorization", format!("Bearer {access}"));
        }
        let mut request = if let Some(body) = body {
            builder
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        } else {
            builder.body(Body::empty()).unwrap()
        };
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32100))));
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .map_err(|_| "HTTP router failed".to_string())?;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .map_err(|_| "response body failed".to_string())?;
        let response: Value =
            serde_json::from_slice(&bytes).map_err(|_| "invalid JSON response".to_string())?;
        if status != StatusCode::OK {
            return Err(format!(
                "HTTP {} code {}",
                status.as_u16(),
                response["code"]
            ));
        }
        if response["data"].is_null() {
            return Err("missing HTTP result data".into());
        }
        Ok(response["data"].clone())
    }
    pub async fn close(self) {
        self.state.shutdown_persistence().await;
        drop(self.router);
        drop(self.state);
    }
}
