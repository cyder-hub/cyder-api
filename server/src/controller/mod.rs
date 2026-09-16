use crate::ingress::{
    client_identity::{ClientIdentityRequestError, ClientIdentityResolver, resolve_http_request},
    web_security::manager_web_security_middleware,
};
use crate::proxy::create_proxy_router_for_app_state;
use crate::service::app_state::{AppState, StateRouter, create_state_router};
use crate::utils::auth::authorization_access_middleware;
use account_balance::create_account_balance_router;
use api_key::create_api_key_management_router;
use auth::create_auth_router;
use axum::{
    body::Body,
    extract::{Request, State},
    http,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use cost_analysis::create_cost_analysis_router;
use credit_account::create_credit_account_router;
use fx_rate::create_fx_rate_router;
use logical_model::create_logical_model_router;
use metrics::create_metrics_router;
use model::create_model_controller_router;
use portable_config::create_portable_config_router;
use pricing_adjustment::create_pricing_adjustment_router;
use provider::create_provider_router;
use provider_runtime::create_provider_runtime_router;
use rate_card::create_rate_card_router;
use request_patch::create_request_patch_router;
use request_record::create_request_record_router;
use stat::routes as create_stat_router;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tower_http::services::{ServeDir, ServeFile};

mod auth;
#[cfg(test)]
mod cost_analysis_end_to_end;
mod error;
mod metrics;

mod account_balance;
mod api_key;
mod cost_analysis;
mod credit_account;
mod fx_rate;
mod lifecycle;
mod logical_model;
mod model;
mod portable_config;
mod pricing_adjustment;
mod prometheus;
mod provider;
mod provider_runtime;
mod rate_card;
mod request_patch;
mod request_record;
mod stat;
mod system;

pub(crate) use error::ManagerApiError;
pub(crate) use prometheus::create_prometheus_router;
pub use prometheus::log_anonymous_access_warning;
pub use system::create_system_router;

pub fn create_application_router(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
    base_path: &str,
) -> StateRouter {
    let application = create_state_router()
        .merge(create_system_router())
        .merge(create_account_balance_router())
        .merge(create_manager_router(
            Arc::clone(&app_state),
            Arc::clone(&client_identity_resolver),
        ))
        .merge(create_proxy_router_for_app_state(
            client_identity_resolver,
            &app_state,
        ))
        .fallback(handle_404);
    let mut router = if base_path == "/" {
        create_state_router().merge(application)
    } else {
        create_state_router().nest(base_path, application)
    };
    if let Some(exporter) = app_state.prometheus_exporter() {
        router = router.merge(create_prometheus_router(Arc::clone(exporter)));
    }
    router
}

pub fn create_manager_router(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
) -> StateRouter {
    create_manager_router_with_public_dir(app_state, client_identity_resolver, "public")
}

fn create_manager_router_with_public_dir(
    app_state: Arc<AppState>,
    client_identity_resolver: Arc<ClientIdentityResolver>,
    public_dir: impl AsRef<Path>,
) -> StateRouter {
    let public_dir = PathBuf::from(public_dir.as_ref());
    let serve_dir =
        ServeDir::new(&public_dir).fallback(ServeFile::new(public_dir.join("index.html")));
    let serve_vendor_dir = ServeDir::new(public_dir.join("assets"));

    let ui_router = create_state_router()
        .nest_service("/ui", serve_dir.clone())
        .nest_service("/ui/assets", serve_vendor_dir);

    let auth_router = create_auth_router(Arc::clone(&app_state));
    let api_router = create_state_router().nest(
        "/api",
        create_state_router()
            .merge(create_request_record_router())
            .merge(create_cost_analysis_router())
            .merge(create_credit_account_router())
            .merge(create_fx_rate_router())
            .merge(create_provider_router())
            .merge(create_provider_runtime_router())
            .merge(create_portable_config_router())
            .merge(create_rate_card_router())
            .merge(create_pricing_adjustment_router())
            .merge(create_api_key_management_router())
            .merge(create_logical_model_router())
            .merge(create_model_controller_router())
            .merge(create_request_patch_router())
            .merge(create_metrics_router())
            .merge(create_stat_router())
            .layer(middleware::from_fn_with_state(
                app_state,
                authorization_access_middleware,
            ))
            .merge(auth_router),
    );

    create_state_router().nest(
        "/manager",
        create_state_router()
            .merge(api_router)
            .merge(ui_router)
            .fallback(handle_404)
            .layer(middleware::from_fn_with_state(
                client_identity_resolver,
                manager_client_identity_middleware,
            ))
            .layer(middleware::from_fn(manager_web_security_middleware)),
    )
}

pub async fn handle_404() -> impl IntoResponse {
    (http::StatusCode::NOT_FOUND, "not found")
}

async fn manager_client_identity_middleware(
    State(resolver): State<Arc<ClientIdentityResolver>>,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    match resolve_http_request(&resolver, &request, "manager") {
        Ok(identity) => {
            request.extensions_mut().insert(identity);
            next.run(request).await
        }
        Err(ClientIdentityRequestError::MissingConnectInfo) => {
            ManagerApiError::InternalServerError(Some("client identity unavailable".to_string()))
                .into_response()
        }
        Err(ClientIdentityRequestError::InvalidForwardingMetadata) => {
            ManagerApiError::ParamInvalid(Some("invalid client forwarding metadata".to_string()))
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, net::SocketAddr, path::Path, sync::Arc};

    use axum::{
        body::{Body, to_bytes},
        extract::ConnectInfo,
        http::{HeaderValue, Method, Request, StatusCode, header},
    };
    use serde_json::json;
    use tower::ServiceExt;

    use crate::service::app_state::create_test_app_state;
    use crate::{
        config::ClientIdentityConfig,
        ingress::client_identity::ClientIdentityResolver,
        ingress::web_security::{MANAGER_CONTENT_SECURITY_POLICY, MANAGER_PERMISSIONS_POLICY},
        service::admin::auth::ManagerTotpVerificationError,
        utils::auth::decode_access_token,
    };
    use cyder_database::{TestDatabase, rate_card::RateCardV1Repository};

    use super::{
        create_manager_router, create_manager_router_with_public_dir, create_system_router,
    };

    async fn send(
        app_state: &Arc<crate::service::app_state::AppState>,
        request: Request<Body>,
    ) -> axum::response::Response {
        send_with_resolver(
            app_state,
            request,
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            Some(SocketAddr::from(([127, 0, 0, 1], 31_200))),
        )
        .await
    }

    async fn send_with_resolver(
        app_state: &Arc<crate::service::app_state::AppState>,
        mut request: Request<Body>,
        resolver: Arc<ClientIdentityResolver>,
        peer_addr: Option<SocketAddr>,
    ) -> axum::response::Response {
        if let Some(peer_addr) = peer_addr {
            request.extensions_mut().insert(ConnectInfo(peer_addr));
        }
        create_manager_router(Arc::clone(app_state), resolver)
            .with_state(Arc::clone(app_state))
            .oneshot(request)
            .await
            .expect("manager router should respond")
    }

    #[tokio::test]
    async fn restart_required_manager_gate_preserves_auth_inspect_and_ui_access() {
        let database =
            TestDatabase::new_sqlite_default("manager-portable-config-restart-required.sqlite")
                .await;
        let app_state = create_test_app_state(database).await;
        let tokens = app_state
            .admin()
            .auth
            .bootstrap("manager portable config restart required")
            .await
            .expect("manager bootstrap should succeed");
        let public_dir = tempfile::tempdir().expect("manager public fixture should create");
        fs::write(
            public_dir.path().join("index.html"),
            "<html>portable config</html>",
        )
        .expect("index fixture should write");
        app_state.portable_config_runtime().mark_restart_required();

        let blocked = send(
            &app_state,
            request(
                Method::GET,
                "/manager/api/system/overview",
                Some(&tokens.access_token),
                Body::empty(),
            ),
        )
        .await;
        assert_eq!(blocked.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_no_store(&blocked);
        assert_manager_security(&blocked);
        let blocked_body = to_bytes(blocked.into_body(), usize::MAX)
            .await
            .expect("restart-required manager body should read");
        let blocked_body: serde_json::Value =
            serde_json::from_slice(&blocked_body).expect("restart-required body should be JSON");
        assert_eq!(blocked_body["code"], 1559);
        assert_eq!(blocked_body["symbol"], "PORTABLE_CONFIG_RESTART_REQUIRED");

        let auth_status = send(
            &app_state,
            request(
                Method::GET,
                "/manager/api/auth/bootstrap/status",
                None,
                Body::empty(),
            ),
        )
        .await;
        assert_eq!(auth_status.status(), StatusCode::OK);
        assert_no_store(&auth_status);

        let inspect = send(
            &app_state,
            request(
                Method::POST,
                "/manager/api/portable-config/inspect",
                Some(&tokens.access_token),
                Body::empty(),
            ),
        )
        .await;
        assert_ne!(inspect.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_no_store(&inspect);

        let apply = send(
            &app_state,
            request(
                Method::POST,
                "/manager/api/portable-config/import/apply",
                Some(&tokens.access_token),
                Body::empty(),
            ),
        )
        .await;
        assert_ne!(apply.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_no_store(&apply);

        let blocked_export = send(
            &app_state,
            request(
                Method::POST,
                "/manager/api/portable-config/export",
                Some(&tokens.access_token),
                Body::empty(),
            ),
        )
        .await;
        assert_eq!(blocked_export.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_no_store(&blocked_export);

        let ui = send_with_public_dir(
            &app_state,
            request(Method::GET, "/manager/ui/", None, Body::empty()),
            public_dir.path(),
        )
        .await;
        assert_eq!(ui.status(), StatusCode::OK);
        assert_eq!(
            to_bytes(ui.into_body(), usize::MAX)
                .await
                .expect("manager UI body should read"),
            "<html>portable config</html>"
        );
    }

    #[tokio::test]
    async fn client_identity_http_manager_fails_closed_and_ignores_untrusted_metadata() {
        let database =
            TestDatabase::new_sqlite_default("manager-client-identity-http.sqlite").await;
        (async {
            let app_state = create_test_app_state(database.clone()).await;
            let resolver = Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig {
                trusted_proxy_cidrs: vec!["10.0.0.0/8".parse().expect("test CIDR should parse")],
                max_forwarded_hops: 8,
            }));

            let missing = send_with_resolver(
                &app_state,
                request(
                    Method::GET,
                    "/manager/api/auth/bootstrap/status",
                    None,
                    Body::empty(),
                ),
                Arc::clone(&resolver),
                None,
            )
            .await;
            assert_eq!(missing.status(), StatusCode::INTERNAL_SERVER_ERROR);
            assert_manager_security(&missing);
            assert_no_store(&missing);
            let body = to_bytes(missing.into_body(), usize::MAX)
                .await
                .expect("manager error body should read");
            let body: serde_json::Value =
                serde_json::from_slice(&body).expect("manager error should be JSON");
            assert_eq!(body["code"], 0);

            let mut invalid_request = request(
                Method::GET,
                "/manager/api/auth/bootstrap/status",
                None,
                Body::empty(),
            );
            invalid_request
                .headers_mut()
                .insert("forwarded", HeaderValue::from_static("not-valid"));
            let invalid = send_with_resolver(
                &app_state,
                invalid_request,
                Arc::clone(&resolver),
                Some(SocketAddr::from(([10, 0, 0, 9], 31_201))),
            )
            .await;
            assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
            assert_manager_security(&invalid);
            assert_no_store(&invalid);
            let body = to_bytes(invalid.into_body(), usize::MAX)
                .await
                .expect("manager error body should read");
            let body: serde_json::Value =
                serde_json::from_slice(&body).expect("manager error should be JSON");
            assert_eq!(body["code"], 1001);

            let mut forged_request = request(
                Method::GET,
                "/manager/api/auth/bootstrap/status",
                None,
                Body::empty(),
            );
            forged_request
                .headers_mut()
                .insert("forwarded", HeaderValue::from_static("not-valid"));
            let ignored = send_with_resolver(
                &app_state,
                forged_request,
                resolver,
                Some(SocketAddr::from(([192, 0, 2, 9], 31_202))),
            )
            .await;
            assert_eq!(ignored.status(), StatusCode::OK);

            let system = create_system_router()
                .with_state(Arc::clone(&app_state))
                .oneshot(
                    Request::builder()
                        .method(Method::GET)
                        .uri("/health")
                        .body(Body::empty())
                        .expect("system request should build"),
                )
                .await
                .expect("system router should respond without ConnectInfo");
            assert_eq!(system.status(), StatusCode::OK);
            assert!(
                system
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                    .is_none()
            );
        })
        .await;
    }

    fn request(method: Method, uri: &str, token: Option<&str>, body: Body) -> Request<Body> {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(token) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        builder.body(body).expect("manager request should build")
    }

    fn r97_rate_card_with_version_body(name: &str) -> Body {
        Body::from(
            serde_json::to_vec(&json!({
                "name": name,
                "description": null,
                "model_kind": "CHAT",
                "currency_code": "USD",
                "effective_from": chrono::Utc::now().timestamp_millis() + 60_000,
                "pricing_schema_version": 1,
                "pricing": {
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
                }
            }))
            .expect("R9.7 Rate Card payload should serialize"),
        )
    }

    fn assert_no_store(response: &axum::response::Response) {
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
    }

    fn assert_manager_security(response: &axum::response::Response) {
        let expected = [
            ("x-content-type-options", "nosniff"),
            ("x-frame-options", "DENY"),
            ("referrer-policy", "no-referrer"),
            ("permissions-policy", MANAGER_PERMISSIONS_POLICY),
            ("content-security-policy", MANAGER_CONTENT_SECURITY_POLICY),
        ];
        for (name, value) in expected {
            assert_eq!(
                response
                    .headers()
                    .get(name)
                    .and_then(|header| header.to_str().ok()),
                Some(value),
                "unexpected {name}"
            );
        }
        assert!(
            response
                .headers()
                .get("access-control-allow-origin")
                .is_none()
        );
        assert!(
            response
                .headers()
                .get("access-control-allow-credentials")
                .is_none()
        );
    }

    fn assert_cache_control(response: &axum::response::Response, expected: &str) {
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some(expected)
        );
    }

    async fn send_with_public_dir(
        app_state: &Arc<crate::service::app_state::AppState>,
        mut request: Request<Body>,
        public_dir: &Path,
    ) -> axum::response::Response {
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_203))));
        create_manager_router_with_public_dir(
            Arc::clone(app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            public_dir,
        )
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .expect("manager router should respond")
    }

    async fn send_with_public_dir_at_base_path(
        app_state: &Arc<crate::service::app_state::AppState>,
        mut request: Request<Body>,
        public_dir: &Path,
    ) -> axum::response::Response {
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_204))));
        let manager_router = create_manager_router_with_public_dir(
            Arc::clone(app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            public_dir,
        );
        crate::service::app_state::create_state_router()
            .nest("/ai", manager_router)
            .with_state(Arc::clone(app_state))
            .oneshot(request)
            .await
            .expect("base-path manager router should respond")
    }

    #[tokio::test]
    async fn manager_api_overrides_cache_control_for_get_secret_post_and_errors() {
        let database = TestDatabase::new_sqlite_default("manager-api-no-store.sqlite").await;
        (async {
            let app_state = create_test_app_state(database.clone()).await;
            app_state
                .start_background_workers()
                .await
                .expect("manager route fixture should satisfy the startup barrier");
            let tokens = app_state
                .admin()
                .auth
                .bootstrap("manager no-store contract password")
                .await
                .expect("manager bootstrap should succeed");

            let response = send(
                &app_state,
                request(
                    Method::GET,
                    "/manager/api/api_key/list",
                    Some(&tokens.access_token),
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_no_store(&response);

            let response = send(
                &app_state,
                request(
                    Method::GET,
                    "/manager/api/request-evidence/runtime",
                    Some(&tokens.access_token),
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_no_store(&response);

            let response = send(
                &app_state,
                request(
                    Method::GET,
                    "/manager/api/request-evidence/runtime",
                    None,
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_no_store(&response);

            let response = send(
                &app_state,
                request(
                    Method::GET,
                    "/manager/api/provider/list",
                    Some(&tokens.access_token),
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_no_store(&response);

            let response = send(
                &app_state,
                request(
                    Method::GET,
                    "/manager/api/provider/list",
                    None,
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_no_store(&response);

            for uri in [
                "/manager/api/system/dashboard",
                "/manager/api/system/overview",
                "/manager/api/provider/runtime/snapshot",
            ] {
                let response = send(
                    &app_state,
                    request(
                        Method::GET,
                        uri,
                        Some(&tokens.access_token),
                        Body::empty(),
                    ),
                )
                .await;
                assert_eq!(response.status(), StatusCode::OK, "{uri}");
                assert_no_store(&response);

                let response = send(
                    &app_state,
                    request(Method::GET, uri, None, Body::empty()),
                )
                .await;
                assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
                assert_no_store(&response);
            }

            for uri in [
                "/manager/api/system/dashboard?state=FAILED",
                "/manager/api/system/overview?task_id=private",
            ] {
                let response = send(
                    &app_state,
                    request(
                        Method::GET,
                        uri,
                        Some(&tokens.access_token),
                        Body::empty(),
                    ),
                )
                .await;
                assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri}");
                assert_no_store(&response);
            }

            let cost_facts_uri = "/manager/api/request-records/00000000-0000-0000-0000-000000000099/cost-facts";
            let response = send(
                &app_state,
                request(
                    Method::GET,
                    cost_facts_uri,
                    Some(&tokens.access_token),
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert_no_store(&response);

            let response = send(
                &app_state,
                request(Method::GET, cost_facts_uri, None, Body::empty()),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_no_store(&response);

            let response = send(
                &app_state,
                request(
                    Method::POST,
                    "/manager/api/pricing-adjustment",
                    Some(&tokens.access_token),
                    Body::from("{"),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_no_store(&response);

            for (method, uri) in [
                (Method::DELETE, "/manager/api/promotion/1"),
                (Method::POST, "/manager/api/promotion/bulk"),
                (Method::GET, "/manager/api/promotion/list"),
                (Method::GET, "/manager/api/cost"),
                (Method::GET, "/manager/api/cost-catalog"),
                (
                    Method::POST,
                    "/manager/api/request-records/00000000-0000-0000-0000-000000000099/cost-facts/bulk",
                ),
                (
                    Method::POST,
                    "/manager/api/request-records/00000000-0000-0000-0000-000000000099/cost-facts/override",
                ),
            ] {
                let response = send(
                    &app_state,
                    request(
                        method.clone(),
                        uri,
                        Some(&tokens.access_token),
                        Body::empty(),
                    ),
                )
                .await;
                assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {uri}");
                assert_no_store(&response);
            }

            let response = send(
                &app_state,
                request(
                    Method::POST,
                    "/manager/api/api_key",
                    Some(&tokens.access_token),
                    Body::from(
                        serde_json::to_vec(&json!({
                            "name": "missing-required-credit-account"
                        }))
                        .expect("invalid create payload should serialize"),
                    ),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_no_store(&response);
            assert_manager_security(&response);
            let invalid_body = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("invalid API key response should read");
            let invalid_body: serde_json::Value = serde_json::from_slice(&invalid_body)
                .expect("invalid API key response should be JSON");
            assert_eq!(invalid_body["code"], 1001);

            let response = send(
                &app_state,
                request(
                    Method::POST,
                    "/manager/api/api_key",
                    Some(&tokens.access_token),
                    Body::from(
                        serde_json::to_vec(&json!({
                            "name": "manager-no-store-secret",
                            "default_action": "ALLOW",
                            "credit_account": {
                                "currency_code": "CNY",
                                "opening_balance_micros": 0,
                                "replenishment_plan": null
                            }
                        }))
                        .expect("create payload should serialize"),
                    ),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_no_store(&response);
            assert_manager_security(&response);
            let body = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("created API key response should read");
            let body: serde_json::Value = serde_json::from_slice(&body)
                .expect("created API key response should be JSON");
            let account_id = body["data"]["detail"]["credit_account"]["id"]
                .as_i64()
                .expect("created API key should embed its credit account");

            let response = send(
                &app_state,
                request(
                    Method::GET,
                    &format!("/manager/api/credit-accounts/{account_id}"),
                    Some(&tokens.access_token),
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_no_store(&response);
            assert_manager_security(&response);

            let response = send(
                &app_state,
                request(
                    Method::GET,
                    &format!("/manager/api/credit-accounts/{account_id}"),
                    None,
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_no_store(&response);
            assert_manager_security(&response);

            let response = send(
                &app_state,
                request(
                    Method::GET,
                    "/manager/api/api_key/list",
                    None,
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_no_store(&response);

            let response = send(
                &app_state,
                request(Method::GET, "/manager/ui/missing", None, Body::empty()),
            )
            .await;
            assert_eq!(
                response
                    .headers()
                    .get(header::CACHE_CONTROL)
                    .and_then(|value| value.to_str().ok()),
                Some("no-store")
            );
            app_state.shutdown_persistence().await;
        })
        .await;
    }

    #[tokio::test]
    async fn manager_web_security_applies_exact_headers_cache_matrix_and_no_cors() {
        let database = TestDatabase::new_sqlite_default("manager-web-security.sqlite").await;
        (async {
            let app_state = create_test_app_state(database.clone()).await;
            let public_dir = tempfile::tempdir().expect("manager public fixture should create");
            fs::create_dir(public_dir.path().join("assets"))
                .expect("asset fixture directory should create");
            fs::write(
                public_dir.path().join("index.html"),
                "<!doctype html><html><body><div id=\"app\"></div></body></html>",
            )
            .expect("index fixture should write");
            fs::write(
                public_dir.path().join("assets/app-ABC123.js"),
                "console.log('fixture')",
            )
            .expect("fingerprinted asset fixture should write");
            fs::write(public_dir.path().join("robots.txt"), "User-agent: *")
                .expect("static fixture should write");

            let cases = [
                (
                    Method::GET,
                    "/manager/ui/",
                    Body::empty(),
                    StatusCode::OK,
                    "no-cache, no-store, must-revalidate",
                ),
                (
                    Method::GET,
                    "/manager/ui/spa/route",
                    Body::empty(),
                    StatusCode::OK,
                    "no-cache, no-store, must-revalidate",
                ),
                (
                    Method::GET,
                    "/manager/ui/assets/app-ABC123.js",
                    Body::empty(),
                    StatusCode::OK,
                    "public, max-age=31536000, immutable",
                ),
                (
                    Method::GET,
                    "/manager/ui/robots.txt",
                    Body::empty(),
                    StatusCode::OK,
                    "no-cache",
                ),
                (
                    Method::GET,
                    "/manager/ui/assets/missing.js",
                    Body::empty(),
                    StatusCode::NOT_FOUND,
                    "no-store",
                ),
                (
                    Method::GET,
                    "/manager/api/auth/bootstrap/status",
                    Body::empty(),
                    StatusCode::OK,
                    "no-store",
                ),
                (
                    Method::GET,
                    "/manager/api/system/overview",
                    Body::empty(),
                    StatusCode::UNAUTHORIZED,
                    "no-store",
                ),
                (
                    Method::POST,
                    "/manager/api/auth/login/password",
                    Body::from("{"),
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "no-store",
                ),
                (
                    Method::POST,
                    "/manager/api/auth/login/totp",
                    Body::from("{"),
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "no-store",
                ),
                (
                    Method::GET,
                    "/manager/api/auth/totp/status",
                    Body::empty(),
                    StatusCode::UNAUTHORIZED,
                    "no-store",
                ),
                (
                    Method::GET,
                    "/manager/api/missing",
                    Body::empty(),
                    StatusCode::NOT_FOUND,
                    "no-store",
                ),
                (
                    Method::GET,
                    "/manager/missing",
                    Body::empty(),
                    StatusCode::NOT_FOUND,
                    "no-store",
                ),
            ];

            for (method, uri, body, status, cache_control) in cases {
                let response = send_with_public_dir(
                    &app_state,
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .header(header::CONTENT_TYPE, "application/json")
                        .header(header::ORIGIN, "http://127.0.0.1:29528")
                        .header("sec-fetch-site", "same-origin")
                        .header("x-cyder-manager-auth", "1")
                        .body(body)
                        .expect("manager matrix request should build"),
                    public_dir.path(),
                )
                .await;
                assert_eq!(response.status(), status, "{uri}");
                assert_manager_security(&response);
                assert_cache_control(&response, cache_control);
            }

            let preflight = send_with_public_dir(
                &app_state,
                Request::builder()
                    .method(Method::OPTIONS)
                    .uri("/manager/api/auth/login/password")
                    .header(header::ORIGIN, "https://external.example")
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .body(Body::empty())
                    .expect("manager preflight request should build"),
                public_dir.path(),
            )
            .await;
            assert_eq!(preflight.status(), StatusCode::METHOD_NOT_ALLOWED);
            assert_manager_security(&preflight);
            assert_no_store(&preflight);
        })
        .await;
    }

    #[tokio::test]
    async fn manager_web_security_preserves_cache_policy_under_configured_base_path() {
        let database =
            TestDatabase::new_sqlite_default("manager-web-security-base-path.sqlite").await;
        (async {
            let app_state = create_test_app_state(database.clone()).await;
            app_state
                .admin()
                .auth
                .bootstrap("manager base path no-store password")
                .await
                .expect("manager bootstrap should succeed");

            let public_dir = tempfile::tempdir().expect("manager public fixture should create");
            fs::create_dir(public_dir.path().join("assets"))
                .expect("asset fixture directory should create");
            fs::write(
                public_dir.path().join("assets/app-ABC123.js"),
                "console.log('fixture')",
            )
            .expect("fingerprinted asset fixture should write");

            let login = send_with_public_dir_at_base_path(
                &app_state,
                Request::builder()
                    .method(Method::POST)
                    .uri("/ai/manager/api/auth/login/password")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, "http://127.0.0.1:29528")
                    .header("sec-fetch-site", "same-origin")
                    .header("x-cyder-manager-auth", "1")
                    .body(Body::from(
                        r#"{"password":"manager base path no-store password"}"#,
                    ))
                    .expect("manager login request should build"),
                public_dir.path(),
            )
            .await;
            assert_eq!(login.status(), StatusCode::OK);
            assert_manager_security(&login);
            assert_no_store(&login);
            let login_body = to_bytes(login.into_body(), usize::MAX)
                .await
                .expect("manager login body should read");
            let login_body: serde_json::Value =
                serde_json::from_slice(&login_body).expect("manager login body should be JSON");
            assert!(login_body["data"]["access_token"].as_str().is_some());

            let asset = send_with_public_dir_at_base_path(
                &app_state,
                Request::builder()
                    .method(Method::GET)
                    .uri("/ai/manager/ui/assets/app-ABC123.js")
                    .body(Body::empty())
                    .expect("manager asset request should build"),
                public_dir.path(),
            )
            .await;
            assert_eq!(asset.status(), StatusCode::OK);
            assert_manager_security(&asset);
            assert_cache_control(&asset, "public, max-age=31536000, immutable");
        })
        .await;
    }

    #[tokio::test]
    async fn manager_router_does_not_register_retired_control_plane_routes() {
        let database =
            TestDatabase::new_sqlite_default("manager-portable-routes-removed.sqlite").await;
        (async {
            let app_state = create_test_app_state(database.clone()).await;
            let tokens = app_state
                .admin()
                .auth
                .bootstrap("manager removed portable route password")
                .await
                .expect("manager bootstrap should succeed");

            for (method, uri) in [
                (Method::GET, "/manager/api/system/portable/modules"),
                (Method::POST, "/manager/api/system/portable/export"),
                (Method::POST, "/manager/api/system/portable/import/preview"),
                (Method::POST, "/manager/api/system/portable/import/apply"),
                (Method::GET, "/manager/api/cost/template/list"),
                (Method::POST, "/manager/api/cost/template/import"),
                (Method::POST, "/manager/api/cost/catalog"),
                (Method::GET, "/manager/api/cost/catalog/list"),
                (Method::GET, "/manager/api/cost/version/1"),
                (Method::POST, "/manager/api/cost/preview"),
                (Method::GET, "/manager/api/cost/catalog"),
                (Method::GET, "/manager/api/cost/preview"),
                (Method::GET, "/manager/api/model/1/prices"),
                (Method::PUT, "/manager/api/model/1/prices"),
                (Method::GET, "/manager/api/model/1/price"),
                (Method::PUT, "/manager/api/model/1/price"),
            ] {
                let response = send(
                    &app_state,
                    request(method, uri, Some(&tokens.access_token), Body::empty()),
                )
                .await;
                assert_eq!(response.status(), StatusCode::NOT_FOUND);
            }
        })
        .await;
    }

    #[tokio::test]
    async fn r97_manager_new_entries_require_current_session_without_secret_governance_grant() {
        let database = TestDatabase::new_sqlite_default("r97-manager-new-entry-auth.sqlite").await;
        let initial_state = create_test_app_state(database.clone()).await;
        let initial = initial_state
            .admin()
            .auth
            .bootstrap("R9.7 manager entry authorization password")
            .await
            .expect("manager bootstrap should succeed");

        let unauthorized_create = send(
            &initial_state,
            request(
                Method::POST,
                "/manager/api/rate-card/with-version",
                None,
                r97_rate_card_with_version_body("unauthorized card"),
            ),
        )
        .await;
        assert_eq!(unauthorized_create.status(), StatusCode::UNAUTHORIZED);
        assert_no_store(&unauthorized_create);
        assert_manager_security(&unauthorized_create);
        assert!(
            RateCardV1Repository::list(&database)
                .await
                .expect("Rate Cards should list after unauthorized create")
                .is_empty(),
            "the full Manager middleware must reject before either atomic write"
        );

        let unauthorized_list = send(
            &initial_state,
            request(
                Method::GET,
                "/manager/api/request-records?page=1&page_size=20",
                None,
                Body::empty(),
            ),
        )
        .await;
        assert_eq!(unauthorized_list.status(), StatusCode::UNAUTHORIZED);
        assert_no_store(&unauthorized_list);
        assert_manager_security(&unauthorized_list);

        let initial_context = decode_access_token(&initial.access_token)
            .expect("bootstrap access token should decode");
        let restarted_state = create_test_app_state(database.clone()).await;
        let current_access = restarted_state
            .admin()
            .auth
            .access_for_session(
                initial_context.login_instance_id,
                initial_context.credential_epoch,
            )
            .await
            .expect("restart should rebuild access for the persisted session");
        let current_context =
            decode_access_token(&current_access).expect("rebuilt access token should decode");
        assert_eq!(
            restarted_state
                .admin()
                .auth
                .authorize_secret_governance(&current_context),
            Err(ManagerTotpVerificationError::ReauthRequired),
            "the successful calls below must not rely on a secret-governance grant"
        );

        let authorized_create = send(
            &restarted_state,
            request(
                Method::POST,
                "/manager/api/rate-card/with-version",
                Some(&current_access),
                r97_rate_card_with_version_body("authorized card"),
            ),
        )
        .await;
        assert_eq!(authorized_create.status(), StatusCode::OK);
        assert_no_store(&authorized_create);
        assert_manager_security(&authorized_create);
        assert_eq!(
            RateCardV1Repository::list(&database)
                .await
                .expect("authorized Rate Card should list")
                .len(),
            1
        );

        let authorized_list = send(
            &restarted_state,
            request(
                Method::GET,
                "/manager/api/request-records?page=1&page_size=20",
                Some(&current_access),
                Body::empty(),
            ),
        )
        .await;
        assert_eq!(authorized_list.status(), StatusCode::OK);
        assert_no_store(&authorized_list);
        assert_manager_security(&authorized_list);

        restarted_state
            .admin()
            .auth
            .logout_session(
                current_context.login_instance_id,
                current_context.credential_epoch,
            )
            .await
            .expect("current session should revoke");

        let revoked_create = send(
            &restarted_state,
            request(
                Method::POST,
                "/manager/api/rate-card/with-version",
                Some(&current_access),
                r97_rate_card_with_version_body("revoked card"),
            ),
        )
        .await;
        assert_eq!(revoked_create.status(), StatusCode::UNAUTHORIZED);
        assert_no_store(&revoked_create);
        assert_manager_security(&revoked_create);
        assert_eq!(
            RateCardV1Repository::list(&database)
                .await
                .expect("Rate Cards should list after revoked create")
                .len(),
            1,
            "a revoked session must not execute either atomic write"
        );

        let revoked_list = send(
            &restarted_state,
            request(
                Method::GET,
                "/manager/api/request-records?page=1&page_size=20",
                Some(&current_access),
                Body::empty(),
            ),
        )
        .await;
        assert_eq!(revoked_list.status(), StatusCode::UNAUTHORIZED);
        assert_no_store(&revoked_list);
        assert_manager_security(&revoked_list);
    }

    #[tokio::test]
    async fn manager_router_registers_request_record_api_and_removes_legacy_log_routes() {
        let database =
            TestDatabase::new_sqlite_default("manager-request-record-routes.sqlite").await;
        database.seed_terminal_evidence_identity_fixture().await;
        (async {
            let app_state = create_test_app_state(database.clone()).await;
            let tokens = app_state
                .admin()
                .auth
                .bootstrap("manager request record route password")
                .await
                .expect("manager bootstrap should succeed");
            let request_id = "7f1cc9e5-12f7-45eb-a020-71a0b742fef7";
            cyder_database::request_record::RequestRecordRepository::insert(
                &app_state.database(),
                &cyder_database::request_record::success_record_fixture(
                    request_id,
                    1_700_000_000_700,
                ),
            )
            .await
            .expect("manager route fixture should insert");

            for uri in [
                "/manager/api/request-artifacts/runtime",
                "/manager/api/request-records",
                &format!("/manager/api/request-records/{request_id}"),
                &format!("/manager/api/request-records/{request_id}/diagnostics"),
                &format!("/manager/api/request-records/{request_id}/artifacts"),
            ] {
                let response = send(
                    &app_state,
                    request(Method::GET, uri, Some(&tokens.access_token), Body::empty()),
                )
                .await;
                assert_eq!(response.status(), StatusCode::OK);
                assert_no_store(&response);
                assert_manager_security(&response);
            }

            let artifact_content = send(
                &app_state,
                request(
                    Method::GET,
                    &format!(
                        "/manager/api/request-records/{request_id}/artifacts/downstream-request/content"
                    ),
                    Some(&tokens.access_token),
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(artifact_content.status(), StatusCode::NOT_FOUND);
            assert_no_store(&artifact_content);
            assert_manager_security(&artifact_content);
            let artifact_error = to_bytes(artifact_content.into_body(), usize::MAX)
                .await
                .expect("Artifact error should read");
            let artifact_error: serde_json::Value = serde_json::from_slice(&artifact_error)
                .expect("Artifact error should remain JSON");
            assert_eq!(artifact_error["code"], 1303);

            let response_artifact_content = send(
                &app_state,
                request(
                    Method::GET,
                    &format!(
                        "/manager/api/request-records/{request_id}/artifacts/downstream-response/content"
                    ),
                    Some(&tokens.access_token),
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(
                response_artifact_content.status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
            assert_no_store(&response_artifact_content);
            assert_manager_security(&response_artifact_content);
            let response_artifact_error =
                to_bytes(response_artifact_content.into_body(), usize::MAX)
                    .await
                    .expect("response Artifact error should read");
            let response_artifact_error: serde_json::Value =
                serde_json::from_slice(&response_artifact_error)
                    .expect("response Artifact error should remain JSON");
            assert_eq!(response_artifact_error["code"], 1311);

            for uri in [
                "/manager/api/request-artifacts/runtime".to_string(),
                "/manager/api/request-records?transform_outcome=NOT_REQUIRED".to_string(),
                format!("/manager/api/request-records/{request_id}"),
                format!("/manager/api/request-records/{request_id}/diagnostics"),
                format!("/manager/api/request-records/{request_id}/artifacts"),
                format!(
                    "/manager/api/request-records/{request_id}/artifacts/downstream-request/content"
                ),
                format!(
                    "/manager/api/request-records/{request_id}/artifacts/downstream-response/content"
                ),
            ] {
                let without_manager_auth = send(
                    &app_state,
                    request(Method::GET, &uri, None, Body::empty()),
                )
                .await;
                assert_eq!(without_manager_auth.status(), StatusCode::UNAUTHORIZED);
                assert_no_store(&without_manager_auth);
                assert_manager_security(&without_manager_auth);
            }

            let invalid_transform_filter = send(
                &app_state,
                request(
                    Method::GET,
                    "/manager/api/request-records?transform_issue_outcome=LOSSLESS",
                    Some(&tokens.access_token),
                    Body::empty(),
                ),
            )
            .await;
            assert_eq!(invalid_transform_filter.status(), StatusCode::BAD_REQUEST);
            assert_no_store(&invalid_transform_filter);
            assert_manager_security(&invalid_transform_filter);

            for uri in [
                "/manager/api/request_log/list",
                "/manager/api/request_log/1",
            ] {
                let response = send(
                    &app_state,
                    request(Method::GET, uri, Some(&tokens.access_token), Body::empty()),
                )
                .await;
                assert_eq!(response.status(), StatusCode::NOT_FOUND);
            }
        })
        .await;
    }
}
