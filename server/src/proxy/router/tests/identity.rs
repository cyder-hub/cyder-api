use super::*;

#[tokio::test]
async fn ollama_paths_are_base_app_404_without_proxy_side_effects() {
    let database = TestDatabase::new_sqlite_default("proxy-ollama-base-404.sqlite").await;
    (async {
        let app_state = create_test_app_state(database.clone()).await;
        app_state.secret_encryption().reset_decrypt_call_count();
        let router = create_state_router()
            .nest(
                "/ai",
                create_state_router()
                    .merge(create_proxy_router(client_identity_resolver()))
                    .fallback(handle_404),
            )
            .with_state(Arc::clone(&app_state));

        for path in [
            "/ai/ollama/api/chat",
            "/ai/ollama/api/generate",
            "/ai/ollama/api/embeddings",
            "/ai/ollama/api/tags",
            "/ai/ollama/arbitrary/nested/path",
        ] {
            let mut request = method_request(Method::POST, path);
            request.headers_mut().insert(
                header::ORIGIN,
                HeaderValue::from_static("https://client.example"),
            );
            let response = router
                .clone()
                .oneshot(request)
                .await
                .expect("base app should respond");
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert!(
                response
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                    .is_none(),
                "{path}: unknown Ollama path must not receive proxy CORS"
            );
            assert!(
                response.headers().get(header::CACHE_CONTROL).is_none(),
                "{path}: unknown Ollama path must not receive proxy security layers"
            );
            assert!(
                response.headers().get(&X_REQUEST_ID).is_none(),
                "{path}: unknown Ollama path must not receive proxy request identity"
            );
        }

        app_state.flush_request_records().await;
        assert!(
            RequestRecordRepository::list(&database, RequestRecordListQuery::default())
                .await
                .expect("request records should be queryable")
                .items
                .is_empty(),
            "unknown Ollama paths must not create RequestRecord"
        );
        assert_eq!(
            app_state.secret_encryption().decrypt_call_count(),
            0,
            "unknown Ollama paths must not resolve provider credentials"
        );
    })
    .await;
}

#[tokio::test]
async fn proxy_request_identity_is_gateway_owned_and_client_id_is_bounded() {
    let database = TestDatabase::new_sqlite_default("proxy-request-identity.sqlite").await;
    (async {
        let app_state = create_test_app_state(database.clone()).await;

        let mut valid = request("/openai/v1/models", header::AUTHORIZATION.as_str(), None);
        let observer = crate::logging::TestEventObserver::default();
        valid.extensions_mut().insert(observer.clone());
        valid
            .headers_mut()
            .insert(&X_REQUEST_ID, HeaderValue::from_static("forged-request-id"));
        valid.headers_mut().insert(
            &X_CLIENT_REQUEST_ID,
            HeaderValue::from_static("caller.trace_1:part-2"),
        );
        let valid = create_proxy_router(client_identity_resolver())
            .with_state(Arc::clone(&app_state))
            .oneshot(valid)
            .await
            .expect("proxy auth error should respond");
        assert_eq!(valid.status(), StatusCode::UNAUTHORIZED);
        let generated = assert_request_identity(&valid);
        assert_ne!(generated, "forged-request-id");
        assert_eq!(
            valid
                .headers()
                .get(&X_CLIENT_REQUEST_ID)
                .and_then(|value| value.to_str().ok()),
            Some("caller.trace_1:part-2")
        );
        let completions = observer.events_for("proxy.request_completed");
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].field("request_id"), Some(generated.as_str()));
        assert_eq!(completions[0].field("request_status"), Some("ERROR"));
        assert_eq!(
            completions[0].field("error_code"),
            Some("authentication_error")
        );
        assert_eq!(completions[0].field("api_key_id"), None);
        assert_eq!(completions[0].field("provider_id"), None);
        let received = observer.events_for("proxy.request_received");
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].field("request_id"), Some(generated.as_str()));
        assert_eq!(received[0].field("downstream_protocol"), Some("openai"));
        assert_eq!(received[0].field("query_param_count"), Some("0"));
        let auth_rejected = observer.events_for("auth.request_rejected");
        assert_eq!(auth_rejected.len(), 1);
        assert_eq!(
            auth_rejected[0].field("request_id"),
            Some(generated.as_str())
        );
        assert_eq!(
            auth_rejected[0].field("error_code"),
            Some("authentication_error")
        );
        let error_response = observer.events_for("proxy.error_response");
        assert_eq!(error_response.len(), 1);
        assert_eq!(
            error_response[0].field("request_id"),
            Some(generated.as_str())
        );
        assert_eq!(error_response[0].field("error_http_status"), Some("401"));
        let response_ready = observer.events_for("proxy.http_response_ready");
        assert_eq!(response_ready.len(), 1);
        assert_eq!(
            response_ready[0].field("request_id"),
            Some(generated.as_str())
        );
        assert_eq!(
            response_ready[0].field("downstream_http_status"),
            Some("401")
        );
        for event in observer.events() {
            for forbidden in [
                "request_path",
                "client_request_id",
                "requested_model",
                "public_model_identity",
                "source_base_url",
                "provider_key",
                "source_id",
            ] {
                assert_eq!(
                    event.field(forbidden),
                    None,
                    "{} leaked {forbidden}",
                    event.event
                );
            }
        }
        assert!(
            observer
                .events_for("logging.structured_event_rejected")
                .is_empty()
        );

        let mut invalid = request("/anthropic/v1/models", "x-api-key", None);
        invalid.headers_mut().insert(
            &X_CLIENT_REQUEST_ID,
            HeaderValue::from_static("contains space"),
        );
        let invalid = create_proxy_router(client_identity_resolver())
            .with_state(Arc::clone(&app_state))
            .oneshot(invalid)
            .await
            .expect("proxy auth error should respond");
        assert_eq!(invalid.status(), StatusCode::UNAUTHORIZED);
        assert_request_identity(&invalid);
        assert!(invalid.headers().get(&X_CLIENT_REQUEST_ID).is_none());

        let mut duplicate = request("/gemini/v1/models", "x-goog-api-key", None);
        duplicate
            .headers_mut()
            .append(&X_CLIENT_REQUEST_ID, HeaderValue::from_static("caller-one"));
        duplicate
            .headers_mut()
            .append(&X_CLIENT_REQUEST_ID, HeaderValue::from_static("caller-two"));
        let duplicate = create_proxy_router(client_identity_resolver())
            .with_state(app_state)
            .oneshot(duplicate)
            .await
            .expect("proxy auth error should respond");
        assert_eq!(duplicate.status(), StatusCode::UNAUTHORIZED);
        assert_request_identity(&duplicate);
        assert!(duplicate.headers().get(&X_CLIENT_REQUEST_ID).is_none());
    })
    .await;
}

#[tokio::test]
async fn request_identity_layer_does_not_leak_to_non_proxy_routes() {
    let database =
        TestDatabase::new_sqlite_default("request-identity-router-boundary.sqlite").await;
    (async {
        let app_state = create_test_app_state(database.clone()).await;
        let router = create_state_router()
            .route("/system", get(|| async { StatusCode::OK }))
            .route("/manager", get(|| async { StatusCode::OK }))
            .merge(create_proxy_router(client_identity_resolver()))
            .with_state(app_state);

        for path in ["/system", "/manager"] {
            let response = router
                .clone()
                .oneshot(method_request(Method::GET, path))
                .await
                .expect("non-proxy route should respond");
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert!(
                response.headers().get(&X_REQUEST_ID).is_none(),
                "{path}: non-proxy route must not receive proxy request identity"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn all_four_proxy_protocols_override_cache_control_on_success_and_auth_error() {
    let database = TestDatabase::new_sqlite_default("proxy-api-no-store.sqlite").await;
    (async {
        let created =
            cyder_database::api_key::ApiKeyRepository::create_test_aggregate(&database, &payload())
                .await
                .expect("proxy key should create");
        let api_key = created.reveal.api_key;
        let app_state = create_test_app_state(database.clone()).await;
        let cases = [
            ("/openai/v1/models", header::AUTHORIZATION.as_str()),
            ("/responses/v1/models", header::AUTHORIZATION.as_str()),
            ("/anthropic/v1/models", "x-api-key"),
            ("/gemini/v1/models", "x-goog-api-key"),
        ];

        for (path, header_name) in cases {
            let success = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request(path, header_name, Some(&api_key)))
                .await
                .expect("proxy success should respond");
            assert_eq!(success.status(), StatusCode::OK, "{path}");
            assert_proxy_security(&success);

            let error = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request(path, header_name, None))
                .await
                .expect("proxy auth error should respond");
            assert_eq!(error.status(), StatusCode::UNAUTHORIZED, "{path}");
            assert_proxy_security(&error);
        }
    })
    .await;
}

#[tokio::test]
async fn manager_auth_storage_failure_does_not_degrade_proxy_api_key_paths() {
    let database = TestDatabase::new_sqlite_default("proxy-manager-auth-isolation.sqlite").await;
    (async {
        let created =
            cyder_database::api_key::ApiKeyRepository::create_test_aggregate(&database, &payload())
                .await
                .expect("proxy key should create");
        let api_key = created.reveal.api_key;

        database
            .execute_sqlite_batch("DROP TABLE manager_auth_instance")
            .await
            .expect("manager session table should drop");

        let app_state = create_test_app_state(database.clone()).await;
        assert!(matches!(
            app_state
                .admin()
                .auth
                .login(
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                    "irrelevant unavailable manager password"
                )
                .await,
            Err(LoginError::Unavailable)
        ));

        for (path, header_name) in [
            ("/openai/v1/models", header::AUTHORIZATION.as_str()),
            ("/responses/v1/models", header::AUTHORIZATION.as_str()),
            ("/anthropic/v1/models", "x-api-key"),
            ("/gemini/v1/models", "x-goog-api-key"),
        ] {
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request(path, header_name, Some(&api_key)))
                .await
                .expect("proxy request should respond");
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "{path} must remain available when manager auth storage is broken"
            );
            assert_proxy_security(&response);
        }
    })
    .await;
}
