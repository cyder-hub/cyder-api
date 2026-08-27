use super::*;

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
        let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
            &database,
            &payload(),
        )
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
        let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
            &database,
            &payload(),
        )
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
        let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
            &database,
            &payload(),
        )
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
