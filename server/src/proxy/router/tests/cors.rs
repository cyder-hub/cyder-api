use super::*;

#[tokio::test]
async fn restart_required_mode_still_serves_successful_cors_preflights() {
    let database = TestDatabase::new_sqlite_default("proxy-restart-cors-preflight.sqlite").await;
    let app_state = create_test_app_state(database).await;
    app_state.portable_config_runtime().mark_restart_required();
    let mut request = Request::builder()
        .method(Method::OPTIONS)
        .uri("/openai/v1/chat/completions")
        .header(header::ORIGIN, "https://client.example")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .header(
            header::ACCESS_CONTROL_REQUEST_HEADERS,
            "authorization,x-client-header",
        )
        .body(Body::empty())
        .expect("restart preflight should build");
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_305))));

    let response = create_proxy_router_for_app_state(client_identity_resolver(), &app_state)
        .with_state(Arc::clone(&app_state))
        .oneshot(request)
        .await
        .expect("restart preflight should respond");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_METHODS)
            .and_then(|value| value.to_str().ok()),
        Some("GET,POST")
    );
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_HEADERS)
            .and_then(|value| value.to_str().ok()),
        Some("authorization,x-client-header")
    );
}

#[tokio::test]
async fn proxy_public_cors_covers_four_protocols_errors_404_and_preflight() {
    let database = TestDatabase::new_sqlite_default("proxy-public-cors.sqlite").await;
    (async {
        let created =
            cyder_database::api_key::ApiKeyRepository::create_test_aggregate(&database, &payload())
                .await
                .expect("proxy key should create");
        let api_key = created.reveal.api_key;
        let mut disabled_payload = payload();
        disabled_payload.name = "proxy-public-cors-disabled".to_string();
        disabled_payload.is_enabled = Some(false);
        let disabled = cyder_database::api_key::ApiKeyRepository::create_test_aggregate(
            &database,
            &disabled_payload,
        )
        .await
        .expect("disabled proxy key should create");
        let disabled_api_key = disabled.reveal.api_key;
        let app_state = create_test_app_state(database.clone()).await;
        let cases = [
            (
                "/openai/v1/models",
                "/openai/missing",
                "/openai/v1/chat/completions",
                header::AUTHORIZATION.as_str(),
            ),
            (
                "/responses/v1/models",
                "/responses/missing",
                "/responses/v1/responses",
                header::AUTHORIZATION.as_str(),
            ),
            (
                "/anthropic/v1/models",
                "/anthropic/missing",
                "/anthropic/v1/messages",
                "x-api-key",
            ),
            (
                "/gemini/v1/models",
                "/gemini/missing",
                "/gemini/v1/models/test:generateContent",
                "x-goog-api-key",
            ),
        ];

        for (index, (models_path, missing_path, generation_path, header_name)) in
            cases.into_iter().enumerate()
        {
            let origin = format!("https://client-{index}.example");

            let mut success = request(models_path, header_name, Some(&api_key));
            success.headers_mut().insert(
                header::ORIGIN,
                origin.parse().expect("test Origin should parse"),
            );
            let success = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(success)
                .await
                .expect("proxy success should respond");
            assert_eq!(success.status(), StatusCode::OK, "{models_path}");
            assert_public_cors_response(&success);

            let mut auth_error = request(models_path, header_name, None);
            auth_error.headers_mut().insert(
                header::ORIGIN,
                origin.parse().expect("test Origin should parse"),
            );
            let auth_error = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(auth_error)
                .await
                .expect("proxy auth error should respond");
            assert_eq!(
                auth_error.status(),
                StatusCode::UNAUTHORIZED,
                "{models_path}"
            );
            assert_public_cors_response(&auth_error);
            let protocol = protocol_for_path(models_path);
            let auth_category = match protocol {
                DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                    "authentication_error"
                }
                DownstreamProtocol::Anthropic => "authentication_error",
                DownstreamProtocol::Gemini => "UNAUTHENTICATED",
            };
            assert_protocol_error_body(auth_error, protocol, "authentication_error", auth_category)
                .await;

            let mut governance_error = request(models_path, header_name, Some(&disabled_api_key));
            governance_error.headers_mut().insert(
                header::ORIGIN,
                origin.parse().expect("test Origin should parse"),
            );
            let governance_error = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(governance_error)
                .await
                .expect("proxy governance error should respond");
            assert_eq!(
                governance_error.status(),
                StatusCode::FORBIDDEN,
                "{models_path}"
            );
            assert_public_cors_response(&governance_error);
            let governance_category = match protocol {
                DownstreamProtocol::Openai | DownstreamProtocol::Responses => "permission_error",
                DownstreamProtocol::Anthropic => "permission_error",
                DownstreamProtocol::Gemini => "PERMISSION_DENIED",
            };
            assert_protocol_error_body(
                governance_error,
                protocol,
                "api_key_disabled_error",
                governance_category,
            )
            .await;

            let mut missing = request(missing_path, header_name, None);
            missing.headers_mut().insert(
                header::ORIGIN,
                origin.parse().expect("test Origin should parse"),
            );
            let missing = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(missing)
                .await
                .expect("proxy 404 should respond");
            assert_eq!(missing.status(), StatusCode::NOT_FOUND, "{missing_path}");
            assert_public_cors_response(&missing);
            let missing_category = match protocol {
                DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                    "invalid_request_error"
                }
                DownstreamProtocol::Anthropic => "not_found_error",
                DownstreamProtocol::Gemini => "NOT_FOUND",
            };
            assert_protocol_error_body(
                missing,
                protocol,
                "route_not_found_error",
                missing_category,
            )
            .await;

            let mut preflight = Request::builder()
                .method(Method::OPTIONS)
                .uri(generation_path)
                .header(header::ORIGIN, &origin)
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "authorization,x-client-header",
                )
                .body(Body::empty())
                .expect("proxy preflight should build");
            preflight
                .extensions_mut()
                .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_302))));
            let preflight = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(preflight)
                .await
                .expect("proxy preflight should respond");
            assert_eq!(preflight.status(), StatusCode::OK, "{generation_path}");
            assert_eq!(
                preflight
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                    .and_then(|value| value.to_str().ok()),
                Some("*")
            );
            assert_eq!(
                preflight
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_METHODS)
                    .and_then(|value| value.to_str().ok()),
                Some("GET,POST")
            );
            assert_eq!(
                preflight
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_HEADERS)
                    .and_then(|value| value.to_str().ok()),
                Some("authorization,x-client-header")
            );
            assert_eq!(
                preflight
                    .headers()
                    .get(header::ACCESS_CONTROL_MAX_AGE)
                    .and_then(|value| value.to_str().ok()),
                Some("600")
            );
            assert!(
                preflight
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                    .is_none()
            );
            assert_proxy_security(&preflight);

            let mut invalid_method = Request::builder()
                .method(Method::OPTIONS)
                .uri(generation_path)
                .header(header::ORIGIN, &origin)
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "DELETE")
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "authorization,x-client-header",
                )
                .body(Body::empty())
                .expect("invalid proxy preflight should build");
            invalid_method
                .extensions_mut()
                .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_303))));
            let invalid_method = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(invalid_method)
                .await
                .expect("invalid proxy preflight should respond");
            let allowed_methods = invalid_method
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_METHODS)
                .and_then(|value| value.to_str().ok())
                .expect("configured allowed methods should be present");
            assert!(!allowed_methods.contains("DELETE"));
            assert!(
                invalid_method
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                    .is_none()
            );
            assert_proxy_security(&invalid_method);
        }
    })
    .await;
}
