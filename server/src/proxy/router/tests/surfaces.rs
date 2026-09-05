use super::*;

fn metric_sum_for_protocol(body: &str, metric_name: &str, protocol: &str) -> f64 {
    let protocol_label = format!("downstream_protocol=\"{protocol}\"");
    body.lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let sample = fields.next()?;
            let value = fields.next()?.parse::<f64>().ok()?;
            let sample_name = sample.split_once('{').map_or(sample, |(name, _)| name);
            (sample_name == metric_name && sample.contains(&protocol_label)).then_some(value)
        })
        .sum()
}

#[tokio::test]
async fn draining_rejects_all_protocol_surfaces_before_auth_with_safe_cancelled_observation() {
    let database = TestDatabase::new_sqlite_default("proxy-four-protocol-draining.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    app_state.secret_encryption().reset_decrypt_call_count();
    assert_eq!(
        app_state.notify_external_shutdown(),
        crate::service::app_state::ServeOutcome::ExternalShutdown
    );
    let cases = [
        (
            "/openai/v1/models",
            DownstreamProtocol::Openai,
            "server_error",
        ),
        (
            "/responses/v1/models",
            DownstreamProtocol::Responses,
            "server_error",
        ),
        (
            "/anthropic/v1/models",
            DownstreamProtocol::Anthropic,
            "api_error",
        ),
        (
            "/gemini/v1/models",
            DownstreamProtocol::Gemini,
            "UNAVAILABLE",
        ),
    ];

    for (path, protocol, category) in cases {
        let observer = crate::logging::TestEventObserver::default();
        let mut draining = request(path, header::AUTHORIZATION.as_str(), None);
        draining.headers_mut().insert(
            header::ORIGIN,
            HeaderValue::from_static("https://client.example"),
        );
        draining.extensions_mut().insert(observer.clone());
        let response = create_proxy_router_for_app_state(client_identity_resolver(), &app_state)
            .with_state(Arc::clone(&app_state))
            .oneshot(draining)
            .await
            .expect("draining proxy request should respond");

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert_public_cors_response(&response);
        assert_protocol_error_body(response, protocol, "gateway_shutdown_error", category).await;
        let completions = observer.events_for("proxy.request_completed");
        assert_eq!(completions.len(), 1, "{path}");
        assert_eq!(completions[0].field("request_status"), Some("CANCELLED"));
        assert_eq!(completions[0].field("stage"), Some("receive"));
        assert_eq!(
            completions[0].field("error_code"),
            Some("gateway_shutdown_error")
        );
        assert_eq!(completions[0].field("downstream_http_status"), Some("503"));
        assert_eq!(
            app_state.lifecycle_snapshot().proxy_requests.active,
            0,
            "rejected request must not register: {path}"
        );
    }

    assert_eq!(
        app_state.secret_encryption().decrypt_call_count(),
        0,
        "draining rejection must precede authentication and secret decryption"
    );
}

#[tokio::test]
async fn restart_required_rejects_all_protocol_surfaces_before_auth_and_recording() {
    let database =
        TestDatabase::new_sqlite_default("proxy-four-protocol-restart-required.sqlite").await;
    let app_state = create_test_app_state(database).await;
    app_state.secret_encryption().reset_decrypt_call_count();
    app_state.portable_config_runtime().mark_restart_required();
    let cases = [
        (
            "/openai/v1/models",
            DownstreamProtocol::Openai,
            "server_error",
        ),
        (
            "/responses/v1/models",
            DownstreamProtocol::Responses,
            "server_error",
        ),
        (
            "/anthropic/v1/models",
            DownstreamProtocol::Anthropic,
            "api_error",
        ),
        (
            "/gemini/v1/models",
            DownstreamProtocol::Gemini,
            "UNAVAILABLE",
        ),
    ];

    for (path, protocol, category) in cases {
        let observer = crate::logging::TestEventObserver::default();
        let mut rejected = request(path, header::AUTHORIZATION.as_str(), None);
        rejected.headers_mut().insert(
            header::ORIGIN,
            HeaderValue::from_static("https://client.example"),
        );
        rejected.extensions_mut().insert(observer.clone());
        let response = create_proxy_router_for_app_state(client_identity_resolver(), &app_state)
            .with_state(Arc::clone(&app_state))
            .oneshot(rejected)
            .await
            .expect("restart-required proxy request should respond");

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert_public_cors_response(&response);
        assert_protocol_error_body(
            response,
            protocol,
            "configuration_restart_required",
            category,
        )
        .await;
        assert!(
            observer.events_for("proxy.request_received").is_empty(),
            "restart-required request must not enter proxy observation: {path}"
        );
        assert!(
            observer.events_for("proxy.request_completed").is_empty(),
            "restart-required request must not create a request record: {path}"
        );
        let lifecycle = app_state.lifecycle_snapshot().proxy_requests;
        assert_eq!(lifecycle.active, 0, "{path}");
        assert_eq!(lifecycle.pre_dispatch, 0, "{path}");
        assert_eq!(lifecycle.dispatched, 0, "{path}");
    }

    assert_eq!(
        app_state.secret_encryption().decrypt_call_count(),
        0,
        "restart-required rejection must precede authentication and secret decryption"
    );
}

#[tokio::test]
async fn four_protocol_models_bodies_hold_registration_without_dispatch_permission() {
    let database = TestDatabase::new_sqlite_default("proxy-models-lifecycle-body.sqlite").await;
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
        let response = create_proxy_router_for_app_state(client_identity_resolver(), &app_state)
            .with_state(Arc::clone(&app_state))
            .oneshot(request(path, header_name, Some(&api_key)))
            .await
            .expect("models request should respond");
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let snapshot = app_state.lifecycle_snapshot().proxy_requests;
        assert_eq!(snapshot.active, 1, "body must own the registration: {path}");
        assert_eq!(
            snapshot.pre_dispatch, 1,
            "models remains pre-dispatch: {path}"
        );
        assert_eq!(snapshot.dispatched, 0, "models never dispatches: {path}");

        to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("models response body should read");
        assert_eq!(
            app_state.lifecycle_snapshot().proxy_requests.active,
            0,
            "body EOF must unregister: {path}"
        );
    }
}

#[tokio::test]
async fn four_protocol_proxy_metrics_are_exact_once_for_success_and_controlled_errors() {
    let database = TestDatabase::new_sqlite_default("proxy-four-protocol-metrics.sqlite").await;
    let created =
        cyder_database::api_key::ApiKeyRepository::create_test_aggregate(&database, &payload())
            .await
            .expect("proxy key should create");
    let api_key = created.reveal.api_key;
    let app_state = Arc::new(
        crate::service::bootstrap::TestAppStateBuilder::new(database)
            .prometheus_config(crate::config::PrometheusConfig {
                enabled: true,
                secret: None,
            })
            .build()
            .await,
    );
    let cases = [
        (
            "openai",
            "/openai/v1/models",
            header::AUTHORIZATION.as_str(),
        ),
        (
            "responses",
            "/responses/v1/models",
            header::AUTHORIZATION.as_str(),
        ),
        ("anthropic", "/anthropic/v1/models", "x-api-key"),
        ("gemini", "/gemini/v1/models", "x-goog-api-key"),
    ];

    for (protocol, models_path, header_name) in cases {
        let success = create_proxy_router_for_app_state(client_identity_resolver(), &app_state)
            .with_state(Arc::clone(&app_state))
            .oneshot(request(models_path, header_name, Some(&api_key)))
            .await
            .expect("models request should respond");
        assert_eq!(success.status(), StatusCode::OK, "{protocol} success");
        to_bytes(success.into_body(), usize::MAX)
            .await
            .expect("models body should read");

        let unauthorized =
            create_proxy_router_for_app_state(client_identity_resolver(), &app_state)
                .with_state(Arc::clone(&app_state))
                .oneshot(request(models_path, header_name, None))
                .await
                .expect("unauthorized request should respond");
        assert_eq!(
            unauthorized.status(),
            StatusCode::UNAUTHORIZED,
            "{protocol} auth error"
        );
        to_bytes(unauthorized.into_body(), usize::MAX)
            .await
            .expect("auth error body should read");

        let missing_path = format!("/{protocol}/not-a-route");
        let not_found = create_proxy_router_for_app_state(client_identity_resolver(), &app_state)
            .with_state(Arc::clone(&app_state))
            .oneshot(request(&missing_path, header_name, None))
            .await
            .expect("not-found request should respond");
        assert_eq!(not_found.status(), StatusCode::NOT_FOUND, "{protocol} 404");
        to_bytes(not_found.into_body(), usize::MAX)
            .await
            .expect("not-found body should read");

        let method_not_allowed =
            create_proxy_router_for_app_state(client_identity_resolver(), &app_state)
                .with_state(Arc::clone(&app_state))
                .oneshot(method_request(Method::POST, models_path))
                .await
                .expect("method-not-allowed request should respond");
        assert_eq!(
            method_not_allowed.status(),
            StatusCode::METHOD_NOT_ALLOWED,
            "{protocol} 405"
        );
        to_bytes(method_not_allowed.into_body(), usize::MAX)
            .await
            .expect("method-not-allowed body should read");
    }

    let body = app_state
        .prometheus_exporter()
        .expect("enabled AppState should own an exporter")
        .encode()
        .expect("metrics should encode");
    for (protocol, _, _) in cases {
        assert_eq!(
            metric_sum_for_protocol(&body, "cyder_api_proxy_requests_started_total", protocol,),
            4.0,
            "{protocol} started"
        );
        assert_eq!(
            metric_sum_for_protocol(&body, "cyder_api_proxy_requests_completed_total", protocol,),
            4.0,
            "{protocol} completed"
        );
        assert_eq!(
            metric_sum_for_protocol(&body, "cyder_api_proxy_request_errors_total", protocol),
            3.0,
            "{protocol} errors"
        );
        assert_eq!(
            metric_sum_for_protocol(
                &body,
                "cyder_api_proxy_request_duration_seconds_count",
                protocol,
            ),
            4.0,
            "{protocol} duration observations"
        );
        assert_eq!(
            metric_sum_for_protocol(&body, "cyder_api_proxy_requests_in_flight", protocol,),
            0.0,
            "{protocol} in-flight"
        );
    }
    for error_code in [
        "authentication_error",
        "route_not_found_error",
        "method_not_allowed_error",
    ] {
        assert!(
            body.contains(&format!("error_code=\"{error_code}\"")),
            "missing controlled error label {error_code}"
        );
    }
}

#[tokio::test]
async fn r76_removed_api_key_secret_is_rejected_by_all_four_protocols() {
    const REMOVED_SECRET: &str = "cyder-r76-retired-secret-0076";

    let database = TestDatabase::new_sqlite_default("proxy-r76-removed-api-key.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    let cases = [
        (
            "/openai/v1/models",
            header::AUTHORIZATION.as_str(),
            DownstreamProtocol::Openai,
            "authentication_error",
        ),
        (
            "/responses/v1/models",
            header::AUTHORIZATION.as_str(),
            DownstreamProtocol::Responses,
            "authentication_error",
        ),
        (
            "/anthropic/v1/models",
            "x-api-key",
            DownstreamProtocol::Anthropic,
            "authentication_error",
        ),
        (
            "/gemini/v1/models",
            "x-goog-api-key",
            DownstreamProtocol::Gemini,
            "UNAUTHENTICATED",
        ),
    ];

    for (path, header_name, protocol, category) in cases {
        let mut retired = request(path, header_name, Some(REMOVED_SECRET));
        retired.headers_mut().insert(
            header::ORIGIN,
            "https://r76-migration-test.example"
                .parse()
                .expect("test Origin should parse"),
        );
        let response = create_proxy_router(client_identity_resolver())
            .with_state(Arc::clone(&app_state))
            .oneshot(retired)
            .await
            .expect("retired secret request should respond");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_public_cors_response(&response);
        assert_protocol_error_body(response, protocol, "authentication_error", category).await;
    }

    app_state.flush_request_records().await;
    assert!(
        RequestRecordRepository::list(&database, RequestRecordListQuery::default())
            .await
            .expect("request records should be queryable")
            .items
            .is_empty(),
        "retired secrets must fail before request record creation"
    );
}

#[tokio::test]
async fn four_protocol_version_aliases_are_direct_and_equivalent() {
    let database = TestDatabase::new_sqlite_default("proxy-four-protocol-aliases.sqlite").await;
    (async {
        let created =
            cyder_database::api_key::ApiKeyRepository::create_test_aggregate(&database, &payload())
                .await
                .expect("proxy key should create");
        let api_key = created.reveal.api_key;
        let app_state = create_test_app_state(database.clone()).await;
        let cases: [(&str, &[&str], &str); 4] = [
            (
                "openai",
                &["/openai/models", "/openai/v1/models"],
                header::AUTHORIZATION.as_str(),
            ),
            (
                "responses",
                &["/responses/models", "/responses/v1/models"],
                header::AUTHORIZATION.as_str(),
            ),
            (
                "anthropic",
                &["/anthropic/models", "/anthropic/v1/models"],
                "x-api-key",
            ),
            (
                "gemini",
                &[
                    "/gemini/models",
                    "/gemini/v1/models",
                    "/gemini/v1beta/models",
                ],
                "x-goog-api-key",
            ),
        ];

        for (protocol, paths, header_name) in cases {
            let mut bodies = Vec::new();
            for path in paths {
                let response = create_proxy_router(client_identity_resolver())
                    .with_state(Arc::clone(&app_state))
                    .oneshot(request(path, header_name, Some(&api_key)))
                    .await
                    .expect("proxy alias should respond");
                assert_eq!(response.status(), StatusCode::OK, "{protocol}: {path}");
                bodies.push(
                    to_bytes(response.into_body(), usize::MAX)
                        .await
                        .expect("models body should read"),
                );
            }
            assert!(
                bodies.windows(2).all(|pair| pair[0] == pair[1]),
                "{protocol}: aliases must render the same response without redirect"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn route_methods_fail_with_405_before_authentication() {
    let database = TestDatabase::new_sqlite_default("proxy-strict-methods.sqlite").await;
    (async {
        let app_state = create_test_app_state(database.clone()).await;
        let generation_paths = [
            "/openai/chat/completions",
            "/openai/v1/chat/completions",
            "/responses/responses",
            "/responses/v1/responses",
            "/anthropic/messages",
            "/anthropic/v1/messages",
            "/gemini/models/test:generateContent",
            "/gemini/v1/models/test:generateContent",
            "/gemini/v1beta/models/test:generateContent",
        ];
        for path in generation_paths {
            let wrong_method = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(method_request(Method::GET, path))
                .await
                .expect("wrong method should respond");
            assert_eq!(
                wrong_method.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "{path}"
            );
            assert_request_identity(&wrong_method);
            assert_eq!(wrong_method.headers().get(header::ALLOW).unwrap(), "POST");
            let protocol = protocol_for_path(path);
            let category = match protocol {
                DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                    "invalid_request_error"
                }
                DownstreamProtocol::Anthropic => "invalid_request_error",
                DownstreamProtocol::Gemini => "UNIMPLEMENTED",
            };
            assert_protocol_error_body(
                wrong_method,
                protocol,
                "method_not_allowed_error",
                category,
            )
            .await;

            let routed = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(method_request(Method::POST, path))
                .await
                .expect("generation route should respond");
            assert_eq!(routed.status(), StatusCode::UNAUTHORIZED, "{path}");
        }

        for path in [
            "/openai/embeddings",
            "/openai/v1/embeddings",
            "/openai/rerank",
            "/openai/v1/rerank",
        ] {
            let wrong_method = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(method_request(Method::GET, path))
                .await
                .expect("wrong utility method should respond");
            assert_eq!(
                wrong_method.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "{path}"
            );
            assert_request_identity(&wrong_method);
            assert_eq!(wrong_method.headers().get(header::ALLOW).unwrap(), "POST");
            assert_protocol_error_body(
                wrong_method,
                DownstreamProtocol::Openai,
                "method_not_allowed_error",
                "invalid_request_error",
            )
            .await;
        }

        for path in [
            "/openai/models",
            "/responses/models",
            "/anthropic/models",
            "/gemini/models",
        ] {
            let wrong_method = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(method_request(Method::POST, path))
                .await
                .expect("wrong models method should respond");
            assert_eq!(
                wrong_method.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "{path}"
            );
            assert_request_identity(&wrong_method);
            assert_eq!(
                wrong_method.headers().get(header::ALLOW).unwrap(),
                "GET,HEAD"
            );
            let protocol = protocol_for_path(path);
            let category = match protocol {
                DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                    "invalid_request_error"
                }
                DownstreamProtocol::Anthropic => "invalid_request_error",
                DownstreamProtocol::Gemini => "UNIMPLEMENTED",
            };
            assert_protocol_error_body(
                wrong_method,
                protocol,
                "method_not_allowed_error",
                category,
            )
            .await;
        }

        app_state.flush_request_records().await;
        assert!(
            RequestRecordRepository::list(&database, RequestRecordListQuery::default())
                .await
                .expect("request records should be queryable")
                .items
                .is_empty(),
            "method and authentication rejection must happen before RequestRecord creation"
        );
    })
    .await;
}

#[tokio::test]
async fn anthropic_public_surface_exposes_only_messages_and_local_models() {
    let database = TestDatabase::new_sqlite_default("proxy-anthropic-public-surface.sqlite").await;
    (async {
        let created =
            cyder_database::api_key::ApiKeyRepository::create_test_aggregate(&database, &payload())
                .await
                .expect("proxy key should create");
        let api_key = created.reveal.api_key;
        let api_key_id = created.detail.id;
        let app_state = create_test_app_state(database.clone()).await;

        for path in ["/anthropic/models", "/anthropic/v1/models"] {
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request(path, "x-api-key", Some(&api_key)))
                .await
                .expect("Anthropic models route should respond");
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_proxy_security(&response);
        }
        for path in ["/anthropic/messages", "/anthropic/v1/messages"] {
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(method_request(Method::POST, path))
                .await
                .expect("Anthropic messages route should respond");
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
            assert_protocol_error_body(
                response,
                DownstreamProtocol::Anthropic,
                "authentication_error",
                "authentication_error",
            )
            .await;
        }

        app_state.secret_encryption().reset_decrypt_call_count();
        let before = app_state
            .api_key_governance()
            .get_api_key_governance_snapshot(api_key_id)
            .await
            .expect("governance snapshot should load");

        for path in [
            "/anthropic/messages/count_tokens",
            "/anthropic/v1/messages/count_tokens",
            "/anthropic/messages/batches",
            "/anthropic/v1/messages/batches",
            "/anthropic/message_batches",
            "/anthropic/v1/message_batches",
            "/anthropic/files",
            "/anthropic/v1/files",
            "/anthropic/v1/files/file_beta",
            "/anthropic/v1beta/messages",
            "/anthropic/v1beta/models",
            "/anthropic/v1beta/files",
        ] {
            let mut request = method_request(Method::POST, path);
            request.headers_mut().insert(
                "x-api-key",
                HeaderValue::from_str(&api_key).expect("API key header should be valid"),
            );
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request)
                .await
                .expect("unsupported Anthropic product route should respond");
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert!(response.headers().get(header::ALLOW).is_none(), "{path}");
            assert_protocol_error_body(
                response,
                DownstreamProtocol::Anthropic,
                "route_not_found_error",
                "not_found_error",
            )
            .await;
        }

        for (method, path, allow) in [
            (Method::GET, "/anthropic/messages", "POST"),
            (Method::PUT, "/anthropic/messages", "POST"),
            (Method::DELETE, "/anthropic/v1/messages", "POST"),
            (Method::POST, "/anthropic/models", "GET,HEAD"),
            (Method::PUT, "/anthropic/v1/models", "GET,HEAD"),
            (Method::DELETE, "/anthropic/v1/models", "GET,HEAD"),
        ] {
            let mut request = method_request(method.clone(), path);
            request.headers_mut().insert(
                "x-api-key",
                HeaderValue::from_str(&api_key).expect("API key header should be valid"),
            );
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request)
                .await
                .expect("wrong Anthropic method should respond");
            assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED, "{path}");
            assert_eq!(response.headers().get(header::ALLOW).unwrap(), allow);
            assert_protocol_error_body(
                response,
                DownstreamProtocol::Anthropic,
                "method_not_allowed_error",
                "invalid_request_error",
            )
            .await;
        }

        app_state.flush_request_records().await;
        let records = RequestRecordRepository::list(
            &database,
            RequestRecordListQuery {
                filters: RequestRecordListFilters {
                    operation: Some(RequestOperation::ModelsList),
                    ..Default::default()
                },
                limit: Some(10),
                ..Default::default()
            },
        )
        .await
        .expect("Anthropic Models List records should be queryable")
        .items;
        assert_eq!(records.len(), 2);
        assert!(records.iter().all(|record| {
            record.downstream_protocol == DownstreamProtocol::Anthropic
                && record.status == RequestRecordStatus::Success
                && record.provider_id.is_none()
                && record.model_id.is_none()
                && record.source_id.is_none()
                && record.provider_key_id.is_none()
        }));
        assert_eq!(
            app_state.secret_encryption().decrypt_call_count(),
            0,
            "unsupported Anthropic surface must not resolve provider credentials"
        );
        let after = app_state
            .api_key_governance()
            .get_api_key_governance_snapshot(api_key_id)
            .await
            .expect("governance snapshot should load");
        assert_eq!(
            after, before,
            "unsupported routes must not mutate governance"
        );
    })
    .await;
}

#[tokio::test]
async fn r3_19_gemini_public_surface_aliases_methods_and_prohibited_products_are_closed() {
    let database = TestDatabase::new_sqlite_default("r3-19-gemini-public-surface.sqlite").await;
    (async {
        let created =
            cyder_database::api_key::ApiKeyRepository::create_test_aggregate(&database, &payload())
                .await
                .expect("proxy key should create");
        let api_key = created.reveal.api_key;
        let api_key_id = created.detail.id;
        let app_state = create_test_app_state(database.clone()).await;
        let mut model_bodies = Vec::new();
        for path in [
            "/gemini/models",
            "/gemini/v1/models",
            "/gemini/v1beta/models",
        ] {
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request(path, "x-goog-api-key", Some(&api_key)))
                .await
                .expect("Gemini Models alias should respond");
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_proxy_security(&response);
            model_bodies.push(
                to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("Models response should read"),
            );
        }
        assert!(model_bodies.windows(2).all(|pair| pair[0] == pair[1]));
        let before = app_state
            .api_key_governance()
            .get_api_key_governance_snapshot(api_key_id)
            .await
            .expect("post-Models governance snapshot should load");

        for version in ["", "/v1", "/v1beta"] {
            for action in ["generateContent", "streamGenerateContent", "countTokens"] {
                let path = format!("/gemini{version}/models/test:{action}");
                let response = create_proxy_router(client_identity_resolver())
                    .with_state(Arc::clone(&app_state))
                    .oneshot(method_request(Method::POST, &path))
                    .await
                    .expect("legal Gemini action should reach authentication");
                assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
                assert_proxy_security(&response);
                assert_protocol_error_body(
                    response,
                    DownstreamProtocol::Gemini,
                    "authentication_error",
                    "UNAUTHENTICATED",
                )
                .await;
            }
        }

        for version in ["", "/v1", "/v1beta"] {
            for action in ["generateContent", "streamGenerateContent", "countTokens"] {
                let path = format!("/gemini{version}/models/test:{action}");
                let response = create_proxy_router(client_identity_resolver())
                    .with_state(Arc::clone(&app_state))
                    .oneshot(method_request(Method::GET, &path))
                    .await
                    .expect("wrong Gemini action method should respond");
                assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED, "{path}");
                assert_eq!(response.headers().get(header::ALLOW).unwrap(), "POST");
                assert_proxy_security(&response);
                assert_protocol_error_body(
                    response,
                    DownstreamProtocol::Gemini,
                    "method_not_allowed_error",
                    "UNIMPLEMENTED",
                )
                .await;
            }
            let path = format!("/gemini{version}/models");
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(method_request(Method::POST, &path))
                .await
                .expect("wrong Gemini Models method should respond");
            assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED, "{path}");
            assert_eq!(response.headers().get(header::ALLOW).unwrap(), "GET,HEAD");
            assert_proxy_security(&response);
            assert_protocol_error_body(
                response,
                DownstreamProtocol::Gemini,
                "method_not_allowed_error",
                "UNIMPLEMENTED",
            )
            .await;
        }

        for path in [
            "/gemini/interactions",
            "/gemini/v1/interactions",
            "/gemini/v1beta/interactions",
            "/gemini/live",
            "/gemini/v1beta/live",
            "/gemini/batches",
            "/gemini/v1beta/batches",
            "/gemini/files",
            "/gemini/v1beta/files/file-private",
            "/gemini/cachedContents",
            "/gemini/v1beta/cachedContents/cache-private",
            "/gemini/embeddings",
            "/gemini/v1beta/embeddings",
        ] {
            let mut request = method_request(Method::POST, path);
            request.headers_mut().insert(
                "x-goog-api-key",
                HeaderValue::from_str(&api_key).expect("API key header should be valid"),
            );
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request)
                .await
                .expect("prohibited Gemini product route should respond");
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert!(response.headers().get(header::ALLOW).is_none(), "{path}");
            assert_proxy_security(&response);
            assert_protocol_error_body(
                response,
                DownstreamProtocol::Gemini,
                "route_not_found_error",
                "NOT_FOUND",
            )
            .await;
        }

        for path in [
            "/gemini/models/test",
            "/gemini/v1/models/test:embedContent",
            "/gemini/v1beta/models/test:batchEmbedContents",
            "/gemini/v1beta/models/test:countMessageTokens",
        ] {
            let mut request = method_request(Method::POST, path);
            request.headers_mut().insert(
                "x-goog-api-key",
                HeaderValue::from_str(&api_key).expect("API key header should be valid"),
            );
            let response = create_proxy_router(client_identity_resolver())
                .with_state(Arc::clone(&app_state))
                .oneshot(request)
                .await
                .expect("unsupported Gemini model action should respond");
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
            assert_proxy_security(&response);
            assert_protocol_error_body(
                response,
                DownstreamProtocol::Gemini,
                "invalid_request_error",
                "INVALID_ARGUMENT",
            )
            .await;
        }

        app_state.flush_request_records().await;
        let records = RequestRecordRepository::list(
            &database,
            RequestRecordListQuery {
                filters: RequestRecordListFilters {
                    operation: Some(RequestOperation::ModelsList),
                    ..Default::default()
                },
                limit: Some(10),
                ..Default::default()
            },
        )
        .await
        .expect("Gemini Models List records should be queryable")
        .items;
        assert_eq!(records.len(), 3);
        assert!(records.iter().all(|record| {
            record.downstream_protocol == DownstreamProtocol::Gemini
                && record.status == RequestRecordStatus::Success
                && record.provider_id.is_none()
                && record.model_id.is_none()
                && record.source_id.is_none()
                && record.provider_key_id.is_none()
        }));
        assert_eq!(
            app_state.secret_encryption().decrypt_call_count(),
            0,
            "closed Gemini surface must not resolve provider credentials"
        );
        let after = app_state
            .api_key_governance()
            .get_api_key_governance_snapshot(api_key_id)
            .await
            .expect("governance snapshot should load");
        assert_eq!(after, before, "closed surface must not mutate governance");
    })
    .await;
}
