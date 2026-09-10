use super::*;

#[tokio::test]
async fn openai_style_check_request_uses_chat_completions() {
    let provider = sample_provider(UpstreamProfileType::Openai, "https://api.example.com/v1");
    let request = super::build_provider_check_request(
        &provider,
        &provider.upstream_sources[0],
        &credential("sk-test"),
        "gpt-4o-mini",
        &[],
    )
    .await
    .expect("request should build");

    assert_eq!(request.url, "https://api.example.com/v1/chat/completions");
    assert_eq!(
        request
            .headers
            .get(reqwest::header::AUTHORIZATION)
            .expect("auth header"),
        "Bearer sk-test"
    );
    assert_eq!(request.body["model"], "gpt-4o-mini");
    assert_eq!(request.body["messages"][0]["content"], "hi");
}

#[tokio::test]
async fn gemini_openai_check_request_uses_openai_chat_completions() {
    let provider = sample_provider(
        UpstreamProfileType::GeminiOpenai,
        "https://generativelanguage.googleapis.com/v1beta/openai",
    );
    let request = super::build_provider_check_request(
        &provider,
        &provider.upstream_sources[0],
        &credential("sk-gemini"),
        "gemini-2.5-flash",
        &[],
    )
    .await
    .expect("request should build");

    assert_eq!(
        request.url,
        "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
    );
    assert_eq!(
        request
            .headers
            .get(reqwest::header::AUTHORIZATION)
            .expect("auth header"),
        "Bearer sk-gemini"
    );
    assert_eq!(request.body["model"], "gemini-2.5-flash");
    assert_eq!(request.body["messages"][0]["content"], "hi");
}

#[tokio::test]
async fn anthropic_check_request_uses_messages_and_version_header() {
    for base_url in [
        "https://api.anthropic.com/v1",
        "https://api.anthropic.com/v1/",
    ] {
        let provider = sample_provider(UpstreamProfileType::Anthropic, base_url);
        let request = super::build_provider_check_request(
            &provider,
            &provider.upstream_sources[0],
            &credential("ak-test"),
            "claude-3-5-haiku-latest",
            &[
                request_patch(
                    21,
                    RequestPatchPlacement::Header,
                    "anthropic-beta",
                    RequestPatchOperation::Set,
                    Some(json!("source-check-beta")),
                ),
                request_patch(
                    22,
                    RequestPatchPlacement::Body,
                    "/max_tokens",
                    RequestPatchOperation::Set,
                    Some(json!(2)),
                ),
            ],
        )
        .await
        .expect("request should build");

        assert_eq!(request.url, "https://api.anthropic.com/v1/messages");
        assert_eq!(
            request.headers.get("x-api-key").expect("x-api-key"),
            "ak-test"
        );
        assert_eq!(
            request
                .headers
                .get("anthropic-version")
                .expect("anthropic-version"),
            "2023-06-01"
        );
        assert_eq!(
            request
                .headers
                .get("anthropic-beta")
                .expect("anthropic-beta"),
            "source-check-beta"
        );
        assert_eq!(request.body["model"], "claude-3-5-haiku-latest");
        assert_eq!(request.body["max_tokens"], 2);
        assert_eq!(request.body["messages"][0]["content"], "hi");
    }
}

#[tokio::test]
async fn anthropic_check_rejects_invalid_patch_and_auth_before_transport() {
    let provider = sample_provider(
        UpstreamProfileType::Anthropic,
        "https://api.anthropic.com/v1",
    );
    let error = match super::build_provider_check_request(
        &provider,
        &provider.upstream_sources[0],
        &credential("ak-private-secret"),
        "claude-model",
        &[request_patch(
            23,
            RequestPatchPlacement::Body,
            "/max_tokens",
            RequestPatchOperation::Set,
            Some(json!(0)),
        )],
    )
    .await
    {
        Ok(_) => panic!("invalid Patch must fail final validation"),
        Err(error) => error,
    };
    let message = super::base_error_message(&error);
    assert!(message.contains("/max_tokens"));
    assert!(!message.contains("ak-private-secret"));

    let error = match super::build_provider_check_request(
        &provider,
        &provider.upstream_sources[0],
        &credential("invalid\ncredential"),
        "claude-model",
        &[],
    )
    .await
    {
        Ok(_) => panic!("invalid auth header must fail request construction"),
        Err(error) => error,
    };
    let message = super::base_error_message(&error);
    assert!(message.contains("auth header"));
    assert!(!message.contains("invalid\ncredential"));
}

#[tokio::test]
async fn responses_check_request_uses_native_stateless_contract() {
    let provider = sample_provider(
        UpstreamProfileType::Responses,
        "https://relay.example/proxy/openai/v1/",
    );
    let request = super::build_provider_check_request(
        &provider,
        &provider.upstream_sources[0],
        &credential("responses-test-secret"),
        "gpt-5-responses",
        &[],
    )
    .await
    .expect("Responses check request should build");

    assert_eq!(
        request.url,
        "https://relay.example/proxy/openai/v1/responses"
    );
    assert_eq!(
        request
            .headers
            .get(reqwest::header::AUTHORIZATION)
            .expect("Responses auth header"),
        "Bearer responses-test-secret"
    );
    assert_eq!(
        request.body,
        json!({
            "model": "gpt-5-responses",
            "input": "hi",
            "store": false,
            "stream": false,
            "max_output_tokens": 1
        })
    );
    assert!(request.body.get("messages").is_none());
}

#[tokio::test]
async fn responses_check_rejects_stateless_patch_target() {
    let provider = sample_provider(UpstreamProfileType::Responses, "https://api.example.com/v1");
    let error = match super::build_provider_check_request(
        &provider,
        &provider.upstream_sources[0],
        &credential("responses-private-secret"),
        "gpt-5-responses",
        &[request_patch(
            4,
            RequestPatchPlacement::Body,
            "/store",
            RequestPatchOperation::Set,
            Some(json!(true)),
        )],
    )
    .await
    {
        Ok(_) => panic!("Source Check must not bypass the stateless reserved target"),
        Err(error) => error,
    };
    let message = super::base_error_message(&error);
    assert!(message.contains("reserved"));
    assert!(!message.contains("responses-private-secret"));
}

#[tokio::test]
async fn responses_source_check_non_success_calls_native_endpoint_once() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (request_tx, request_rx) = oneshot::channel();
    let upstream = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0u8; 8192];
        let read = socket.read(&mut request).await.unwrap();
        let _ = request_tx.send(String::from_utf8_lossy(&request[..read]).to_string());
        socket
            .write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
    });
    let provider = sample_provider(
        UpstreamProfileType::Responses,
        &format!("http://{address}/proxy/v1/"),
    );

    let error = super::perform_provider_check(
        &reqwest::Client::new(),
        &provider,
        &provider.upstream_sources[0],
        &credential("responses-non-success-secret"),
        "responses-non-success-model",
        &[],
        &crate::config::ProxyTimeoutConfig::default(),
        &crate::config::NonStreamResponseConfig::default(),
    )
    .await
    .expect_err("non-success Responses check should fail");

    assert!(super::base_error_message(&error).contains("429"));
    let request = request_rx.await.expect("one Source Check request");
    let request_lower = request.to_ascii_lowercase();
    assert!(request_lower.starts_with("post /proxy/v1/responses http/1.1"));
    assert!(request_lower.contains("authorization: bearer responses-non-success-secret"));
    assert!(!request_lower.contains("chat/completions"));
    assert!(!request_lower.contains("\"messages\""));
    timeout(Duration::from_secs(2), upstream)
        .await
        .expect("single upstream call should complete")
        .expect("upstream fixture should join");
}

#[tokio::test]
async fn gemini_check_request_uses_generate_content() {
    let provider = sample_provider(
        UpstreamProfileType::Gemini,
        "https://generativelanguage.googleapis.com/v1beta/models",
    );
    let request = super::build_provider_check_request(
        &provider,
        &provider.upstream_sources[0],
        &credential("gm-test"),
        "gemini-2.0-flash",
        &[],
    )
    .await
    .expect("request should build");

    assert_eq!(
        request.url,
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.0-flash:generateContent"
    );
    assert_eq!(
        request
            .headers
            .get("x-goog-api-key")
            .expect("x-goog-api-key"),
        "gm-test"
    );
    assert_eq!(request.body["contents"][0]["parts"][0]["text"], "hi");
    assert_eq!(request.body["generationConfig"]["candidateCount"], 1);
    assert_eq!(request.body["generationConfig"]["maxOutputTokens"], 1);
}

#[tokio::test]
async fn gemini_check_revalidates_patched_body_before_authentication() {
    let provider = sample_provider(
        UpstreamProfileType::Gemini,
        "https://generativelanguage.googleapis.com/v1beta/models",
    );
    let error = match super::build_provider_check_request(
        &provider,
        &provider.upstream_sources[0],
        &credential("gemini-source-check-private-key"),
        "gemini-2.0-flash",
        &[request_patch(
            19,
            RequestPatchPlacement::Body,
            "/contents/0/parts",
            RequestPatchOperation::Set,
            Some(json!("gemini-source-check-private-marker")),
        )],
    )
    .await
    {
        Ok(_) => panic!("invalid patched Gemini body must fail before authentication"),
        Err(error) => error,
    };

    let message = super::base_error_message(&error);
    assert!(message.contains("/contents/*/parts"));
    assert!(!message.contains("private-marker"));
    assert!(!message.contains("private-key"));
}

#[tokio::test]
async fn gemini_and_vertex_source_check_send_shared_minimal_contract_once() {
    let response_body = br#"{"responseId":"check-response","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"ok"}]},"finishReason":"STOP"}]}"#;
    for profile_type in [UpstreamProfileType::Gemini, UpstreamProfileType::Vertex] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (request_tx, request_rx) = oneshot::channel();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 8192];
            let read = socket.read(&mut request).await.unwrap();
            let _ = request_tx.send(String::from_utf8_lossy(&request[..read]).to_string());
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                String::from_utf8_lossy(response_body)
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let base_url = match profile_type {
            UpstreamProfileType::Gemini => format!("http://{address}/v1beta/models"),
            UpstreamProfileType::Vertex => {
                format!("http://{address}/v1/projects/p/locations/l/publishers/google/models")
            }
            _ => unreachable!(),
        };
        let provider = sample_provider(profile_type.clone(), &base_url);

        super::perform_provider_check(
            &reqwest::Client::new(),
            &provider,
            &provider.upstream_sources[0],
            &credential("gemini-check-credential"),
            "gemini-check-model",
            &[],
            &crate::config::ProxyTimeoutConfig::default(),
            &crate::config::NonStreamResponseConfig::default(),
        )
        .await
        .expect("valid native Gemini check should succeed");

        let request = request_rx.await.expect("one captured Source Check");
        let request_lower = request.to_ascii_lowercase();
        assert!(request_lower.starts_with(&format!(
                "post /{}",
                match profile_type {
                    UpstreamProfileType::Gemini => {
                        "v1beta/models/gemini-check-model:generatecontent"
                    }
                    UpstreamProfileType::Vertex => "v1/projects/p/locations/l/publishers/google/models/gemini-check-model:generatecontent",
                    _ => unreachable!(),
                }
            )));
        match profile_type {
            UpstreamProfileType::Gemini => {
                assert!(request_lower.contains("x-goog-api-key: gemini-check-credential"));
                assert!(!request_lower.contains("authorization: bearer"));
            }
            UpstreamProfileType::Vertex => {
                assert!(request_lower.contains("authorization: bearer gemini-check-credential"));
                assert!(!request_lower.contains("x-goog-api-key"));
            }
            _ => unreachable!(),
        }
        let body = request
            .split_once("\r\n\r\n")
            .map(|(_, body)| body)
            .expect("captured HTTP body");
        assert_eq!(
            serde_json::from_str::<Value>(body).expect("Source Check JSON body"),
            crate::service::provider_http::gemini_source_check_body()
        );
        timeout(Duration::from_secs(2), upstream)
            .await
            .expect("single check should finish")
            .expect("upstream fixture should join");
    }
}

#[tokio::test]
async fn gemini_source_check_rejects_malformed_2xx_application_and_http_errors() {
    for (status, content_type, body, expected) in [
        (200, "application/json", "", "invalid JSON"),
        (200, "application/json", "{}", "exactly one candidate"),
        (
            200,
            "application/json",
            r#"{"error":{"message":"response-private-marker"}}"#,
            "application error",
        ),
        (200, "text/plain", "not-json", "invalid content type"),
        (
            429,
            "application/json",
            r#"{"error":{"message":"rate-private-marker"}}"#,
            "429",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 8192];
            let _ = socket.read(&mut request).await.unwrap();
            let response = format!(
                "HTTP/1.1 {status} Test\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let provider = sample_provider(
            UpstreamProfileType::Gemini,
            &format!("http://{address}/v1beta/models"),
        );

        let error = super::perform_provider_check(
            &reqwest::Client::new(),
            &provider,
            &provider.upstream_sources[0],
            &credential("gemini-check-private-key"),
            "gemini-check-model",
            &[],
            &crate::config::ProxyTimeoutConfig::default(),
            &crate::config::NonStreamResponseConfig::default(),
        )
        .await
        .expect_err("invalid Gemini check response must fail");
        let message = super::base_error_message(&error);
        assert!(message.contains(expected), "message={message}");
        assert!(!message.contains("private-marker"));
        assert!(!message.contains("private-key"));
        timeout(Duration::from_secs(2), upstream)
            .await
            .expect("failed check should finish")
            .expect("upstream fixture should join");
    }
}

#[tokio::test]
async fn gemini_source_check_saved_and_draft_share_patch_contract_without_request_records() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-gemini-source-check-native-http.sqlite").await;
    (async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let address = listener.local_addr().unwrap();
                let (requests_tx, requests_rx) = oneshot::channel();
                let upstream = tokio::spawn(async move {
                    let response_body = br#"{"responseId":"check-response","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"ok"}]},"finishReason":"STOP"}]}"#;
                    let mut requests = Vec::new();
                    for _ in 0..2 {
                        let (mut socket, _) = listener.accept().await.unwrap();
                        let mut request = vec![0u8; 8192];
                        let read = socket.read(&mut request).await.unwrap();
                        requests.push(String::from_utf8_lossy(&request[..read]).to_string());
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            response_body.len(),
                            String::from_utf8_lossy(response_body)
                        );
                        socket.write_all(response.as_bytes()).await.unwrap();
                    }
                    let _ = requests_tx.send(requests);
                });

                let provider_id = 26190;
                let source_id = 26191;
                let provider = cyder_database::provider::ProviderRepository::create(&test_db_context,
                    &cyder_database::provider::NewProvider {
                        id: provider_id,
                        provider_key: "gemini-check-provider".to_string(),
                        name: "Gemini Check Provider".to_string(),
                        is_enabled: true,
                        created_at: 1,
                        updated_at: 1,
                        provider_api_key_mode: ProviderApiKeyMode::Queue,
                    },
                    &cyder_database::provider::NewUpstreamSource {
                        id: source_id,
                        provider_id,
                        profile_type: UpstreamProfileType::Gemini,
                        base_url: format!("http://{address}/v1beta/models"),
                        use_proxy: false,
                        is_enabled: true,
                        is_default: true,
                        created_at: 1,
                        updated_at: 1,
                        ..cyder_database::provider::NewUpstreamSource::test_defaults(
                            UpstreamProfileType::Gemini,
                        )
                    },
                ).await
                .expect("Gemini provider should seed")
                .provider;
                let saved_model = cyder_database::model::ModelRepository::create(&test_db_context,
                    provider.id,
                    "saved-gemini-check-model",
                    Some("saved-gemini-upstream-model"),
                    ModelKind::Chat,
                    cyder_domain::enums::BillingMode::Metered,
                    true,
                ).await
                .expect("saved Gemini model should seed");
                let patch_input = |model_id, placement, target: &str, value: Value| {
                    RequestPatchVariantInput {
                        source_id,
                        model_id,
                        suffix: None,
                        enabled: true,
                        expose_in_models: false,
                        rules: vec![RequestPatchRuleInput {
                            placement,
                            target: target.to_string(),
                            operation: RequestPatchOperation::Set,
                            value_json: Some(Some(value)),
                            description: None,
                        }],
                    }
                };
                RequestPatchVariantRepository::create(&test_db_context, &patch_input(
                    None,
                    RequestPatchPlacement::Query,
                    "trace",
                    json!("source-check"),
                )).await
                .expect("source Patch should seed");
                RequestPatchVariantRepository::create(&test_db_context, &patch_input(
                    Some(saved_model.id),
                    RequestPatchPlacement::Header,
                    "x-model-check-patch",
                    json!("saved-model"),
                )).await
                .expect("model Patch should seed");
                let app_state = create_test_app_state(test_db_context.clone()).await;

                let created = send(
                    &app_state,
                    json_request(
                        Method::POST,
                        &format!("/provider/{provider_id}/credentials"),
                        json!({"api_key":"saved-gemini-check-secret"}),
                    ),
                )
                .await;
                assert_eq!(created.status(), StatusCode::OK);
                let key_id = response_json(created).await["data"]["id"]
                    .as_i64()
                    .expect("saved key id");

                let saved = send(
                    &app_state,
                    json_request(
                        Method::POST,
                        &format!("/provider/{provider_id}/sources/{source_id}/check"),
                        json!({"model_id":saved_model.id,"provider_credential_id":key_id}),
                    ),
                )
                .await;
                assert_eq!(saved.status(), StatusCode::OK);
                let saved_body = response_json(saved).await;
                assert_eq!(saved_body["data"]["provider_credential_id"], key_id);

                let draft = send(
                    &app_state,
                    json_request(
                        Method::POST,
                        &format!("/provider/{provider_id}/sources/{source_id}/check"),
                        json!({
                            "draft_model":{"model_kind":"CHAT","upstream_model_name":"draft-gemini-upstream-model"},
                            "provider_credential":"draft-gemini-check-secret"
                        }),
                    ),
                )
                .await;
                assert_eq!(draft.status(), StatusCode::OK);
                assert_eq!(response_json(draft).await["data"]["provider_credential_id"], Value::Null);

                let requests = timeout(Duration::from_secs(2), requests_rx)
                    .await
                    .expect("two Gemini checks should finish")
                    .expect("captured Gemini Source Checks");
                assert_eq!(requests.len(), 2);
                let saved_request = requests[0].to_ascii_lowercase();
                let draft_request = requests[1].to_ascii_lowercase();
                assert!(saved_request.starts_with("post /v1beta/models/saved-gemini-upstream-model:generatecontent?trace=source-check "));
                assert!(draft_request.starts_with("post /v1beta/models/draft-gemini-upstream-model:generatecontent?trace=source-check "));
                assert!(saved_request.contains("x-goog-api-key: saved-gemini-check-secret"));
                assert!(draft_request.contains("x-goog-api-key: draft-gemini-check-secret"));
                assert!(saved_request.contains("x-model-check-patch: saved-model"));
                assert!(!draft_request.contains("x-model-check-patch"));
                for request in &requests {
                    let body = request
                        .split_once("\r\n\r\n")
                        .map(|(_, body)| body)
                        .expect("Source Check body");
                    assert_eq!(
                        serde_json::from_str::<Value>(body).expect("Gemini check body"),
                        crate::service::provider_http::gemini_source_check_body()
                    );
                }
                timeout(Duration::from_secs(2), upstream)
                    .await
                    .expect("Gemini Source Check upstream should finish")
                    .expect("Gemini Source Check task should join");
                assert!(RequestRecordRepository::list(
                    &test_db_context,
                    RequestRecordListQuery {
                        limit: Some(10),
                        ..Default::default()
                    },
                )
                .await
                .expect("RequestRecords should query")
                .items
                .is_empty());
            })
            .await;
}

#[tokio::test]
async fn gemini_source_check_invalid_model_and_patch_fail_before_saved_key_decryption() {
    const SENTINEL: &str = "gemini-check-private-marker";
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-gemini-check-zero-decrypt-http.sqlite").await;
    (async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let provider_id = 26192;
        let source_id = 26193;
        let provider = cyder_database::provider::ProviderRepository::create(
            &test_db_context,
            &cyder_database::provider::NewProvider {
                id: provider_id,
                provider_key: "gemini-check-zero-decrypt".to_string(),
                name: "Gemini Check Zero Decrypt".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &cyder_database::provider::NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type: UpstreamProfileType::Gemini,
                base_url: format!("http://{address}/v1beta/models"),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Gemini,
                )
            },
        )
        .await
        .expect("Gemini provider should seed")
        .provider;
        let invalid_model = cyder_database::model::ModelRepository::create(
            &test_db_context,
            provider.id,
            "invalid-gemini-model",
            Some(&format!("models/{SENTINEL}")),
            ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("invalid legacy model should seed");
        let patched_model = cyder_database::model::ModelRepository::create(
            &test_db_context,
            provider.id,
            "patched-gemini-model",
            Some("valid-gemini-model"),
            ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("patched model should seed");
        RequestPatchVariantRepository::create(
            &test_db_context,
            &RequestPatchVariantInput {
                source_id,
                model_id: Some(patched_model.id),
                suffix: None,
                enabled: true,
                expose_in_models: false,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: "/contents/0/parts".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(json!(SENTINEL))),
                    description: None,
                }],
            },
        )
        .await
        .expect("invalid final-shape Patch should seed");
        let app_state = create_test_app_state(test_db_context.clone()).await;
        let created = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/credentials"),
                json!({"api_key":"gemini-check-saved-private-key"}),
            ),
        )
        .await;
        assert_eq!(created.status(), StatusCode::OK);
        let key_id = response_json(created).await["data"]["id"]
            .as_i64()
            .expect("saved key id");

        for model_id in [invalid_model.id, patched_model.id] {
            app_state.secret_encryption().reset_decrypt_call_count();
            let response = send(
                &app_state,
                json_request(
                    Method::POST,
                    &format!("/provider/{provider_id}/sources/{source_id}/check"),
                    json!({"model_id":model_id,"provider_credential_id":key_id}),
                ),
            )
            .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let body = response_json(response).await.to_string();
            assert!(!body.contains(SENTINEL));
            assert!(!body.contains("private-key"));
            assert_eq!(app_state.secret_encryption().decrypt_call_count(), 0);
        }
        assert!(
            timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err(),
            "invalid model and Patch must make zero upstream calls"
        );
        assert!(
            RequestRecordRepository::list(
                &test_db_context,
                RequestRecordListQuery {
                    limit: Some(10),
                    ..Default::default()
                },
            )
            .await
            .expect("RequestRecords should query")
            .items
            .is_empty()
        );
    })
    .await;
}

#[tokio::test]
async fn provider_check_request_applies_request_patches_to_body_query_and_headers() {
    let provider = sample_provider(UpstreamProfileType::Openai, "https://api.example.com/v1");
    let request_patches = vec![
        request_patch(
            1,
            RequestPatchPlacement::Header,
            "x-check-mode",
            RequestPatchOperation::Set,
            Some(serde_json::json!("strict")),
        ),
        request_patch(
            2,
            RequestPatchPlacement::Query,
            "trace",
            RequestPatchOperation::Set,
            Some(serde_json::json!(true)),
        ),
        request_patch(
            3,
            RequestPatchPlacement::Body,
            "/messages/0/content",
            RequestPatchOperation::Set,
            Some(serde_json::json!("patched")),
        ),
    ];
    let request = super::build_provider_check_request(
        &provider,
        &provider.upstream_sources[0],
        &credential("sk-test"),
        "gpt-4o-mini",
        &request_patches,
    )
    .await
    .expect("request should build");

    assert_eq!(
        request.url,
        "https://api.example.com/v1/chat/completions?trace=true"
    );
    assert_eq!(
        request.headers.get("x-check-mode").expect("patched header"),
        "strict"
    );
    assert_eq!(request.body["messages"][0]["content"], "patched");
}

#[tokio::test]
async fn provider_check_rejects_patched_bodies_outside_the_final_target_profile() {
    let cases = [
        (
            UpstreamProfileType::Openai,
            request_patch(
                1,
                RequestPatchPlacement::Body,
                "/messages",
                RequestPatchOperation::Set,
                Some(json!("invalid-messages-private-marker")),
            ),
            "/messages",
        ),
        (
            UpstreamProfileType::GeminiOpenai,
            request_patch(
                2,
                RequestPatchPlacement::Body,
                "/unregistered_field",
                RequestPatchOperation::Set,
                Some(json!("gemini-private-marker")),
            ),
            "$",
        ),
        (
            UpstreamProfileType::Responses,
            request_patch(
                3,
                RequestPatchPlacement::Body,
                "/input",
                RequestPatchOperation::Set,
                Some(json!({"responses-private-marker": true})),
            ),
            "/input",
        ),
    ];

    for (profile_type, patch, expected_path) in cases {
        let provider = sample_provider(profile_type, "https://api.example.com/v1");
        let error = match super::build_provider_check_request(
            &provider,
            &provider.upstream_sources[0],
            &credential("source-check-private-key"),
            "model",
            &[patch],
        )
        .await
        {
            Ok(_) => panic!("invalid patched body must fail before Source Check transport"),
            Err(error) => error,
        };

        let message = super::base_error_message(&error);
        assert!(message.contains("final target Profile validation failed"));
        assert!(message.contains(expected_path));
        assert!(!message.contains("private-marker"));
        assert!(!message.contains("source-check-private-key"));
    }
}

#[tokio::test]
async fn provider_check_drops_unbounded_success_body_without_reading_it() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (request_tx, request_rx) = oneshot::channel();
    let (closed_tx, closed_rx) = oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0u8; 8192];
        let read = socket.read(&mut request).await.unwrap();
        let _ = request_tx.send(String::from_utf8_lossy(&request[..read]).to_string());
        socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nfirst\r\n",
                )
                .await
                .unwrap();
        let mut byte = [0u8; 1];
        let closed = socket.read(&mut byte).await.unwrap() == 0;
        let _ = closed_tx.send(closed);
    });
    let provider = sample_provider(UpstreamProfileType::Openai, &format!("http://{address}/v1"));

    super::perform_provider_check(
        &reqwest::Client::new(),
        &provider,
        &provider.upstream_sources[0],
        &credential("provider-header-secret"),
        "model",
        &[],
        &crate::config::ProxyTimeoutConfig::default(),
        &crate::config::NonStreamResponseConfig::default(),
    )
    .await
    .expect("status-only provider check should succeed");
    let request = request_rx.await.unwrap().to_ascii_lowercase();
    assert!(request.contains("accept-encoding: gzip, identity"));
    assert!(
        timeout(Duration::from_secs(2), closed_rx)
            .await
            .expect("response drop should close the socket")
            .expect("close signal should be delivered")
    );
}

#[tokio::test]
async fn provider_check_source_evidence_distinguishes_saved_and_draft_keys() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-provider-check-key-evidence-http.sqlite")
            .await;

    (async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let upstream = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = vec![0u8; 8192];
                let _ = socket.read(&mut request).await.unwrap();
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            }
        });

        let provider_id = 26006;
        let source_id = 26007;
        let provider = cyder_database::provider::ProviderRepository::create(
            &test_db_context,
            &cyder_database::provider::NewProvider {
                id: provider_id,
                provider_key: "check-key-evidence-provider".to_string(),
                name: "Check Key Evidence Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &cyder_database::provider::NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: format!("http://{address}/v1"),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Openai,
                )
            },
        )
        .await
        .expect("provider seed should succeed")
        .provider;
        let saved_model = cyder_database::model::ModelRepository::create(
            &test_db_context,
            provider.id,
            "saved-check-model",
            Some("saved-check-upstream-model"),
            ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("saved check model should seed");
        cyder_database::model::ModelRepository::update(
            &test_db_context,
            saved_model.id,
            &cyder_database::model::UpdateModelData {
                model_name: None,
                real_model_name: None,
                billing_mode: None,
                is_enabled: None,
                is_direct_access_enabled: Some(false),
            },
        )
        .await
        .expect("saved Model direct access should close without disabling Provider Check");
        let model_count_before_draft = cyder_database::model::ModelRepository::list_by_provider_id(
            &test_db_context,
            provider.id,
        )
        .await
        .expect("provider models should list")
        .len();
        let app_state = create_test_app_state(test_db_context.clone()).await;

        let created = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/credentials"),
                json!({
                    "api_key": "saved-check-secret",
                    "description": "saved check key"
                }),
            ),
        )
        .await;
        assert_eq!(created.status(), StatusCode::OK);
        let created_body = response_json(created).await;
        let key_id = created_body["data"]["id"]
            .as_i64()
            .expect("created key should expose an id");
        assert!(key_id > 0);
        assert!(!created_body.to_string().contains("saved-check-secret"));

        let saved = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "model_id": saved_model.id,
                    "provider_credential_id": key_id
                }),
            ),
        )
        .await;
        assert_eq!(saved.status(), StatusCode::OK);
        let saved_body = response_json(saved).await;
        assert_eq!(saved_body["data"]["source_id"], source_id);
        assert_eq!(saved_body["data"]["provider_credential_id"], key_id);
        assert!(!saved_body.to_string().contains("saved-check-secret"));

        let disabled = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}/credentials/{key_id}"),
                json!({ "is_enabled": false }),
            ),
        )
        .await;
        assert_eq!(disabled.status(), StatusCode::OK);

        let disabled_saved = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "model_id": saved_model.id,
                    "provider_credential_id": key_id
                }),
            ),
        )
        .await;
        assert_eq!(disabled_saved.status(), StatusCode::OK);
        let disabled_saved_body = response_json(disabled_saved).await;
        assert_eq!(
            disabled_saved_body["data"]["provider_credential_id"],
            key_id
        );
        assert!(
            !disabled_saved_body
                .to_string()
                .contains("saved-check-secret")
        );
        let detail = cyder_database::provider::ProviderRepository::get_detail_by_id(
            &test_db_context,
            provider.id,
        )
        .await
        .expect("provider detail should remain readable");
        assert!(
            !detail
                .api_keys
                .iter()
                .find(|summary| summary.id == key_id)
                .expect("checked key should remain listed")
                .is_enabled
        );

        let draft = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "draft_model": {
                        "model_kind": "CHAT",
                        "upstream_model_name": "draft-check-model"
                    },
                    "provider_credential": "draft-check-secret"
                }),
            ),
        )
        .await;
        assert_eq!(draft.status(), StatusCode::OK);
        let draft_body = response_json(draft).await;
        assert_eq!(draft_body["data"]["provider_credential_id"], Value::Null);
        assert!(!draft_body.to_string().contains("draft-check-secret"));
        assert_ne!(draft_body["data"]["provider_credential_id"], 0);
        assert_eq!(
            cyder_database::model::ModelRepository::list_by_provider_id(
                &test_db_context,
                provider.id
            )
            .await
            .expect("draft check must not affect persisted models")
            .len(),
            model_count_before_draft
        );

        timeout(Duration::from_secs(2), upstream)
            .await
            .expect("all key evidence checks should reach upstream")
            .expect("upstream fixture should finish");
        assert!(
            cyder_database::provider::ProviderRepository::get_by_id(&test_db_context, provider.id)
                .await
                .is_ok()
        );
    })
    .await;
}

#[tokio::test]
async fn responses_source_check_saved_and_draft_keys_share_native_contract_without_request_records()
{
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-responses-source-check-native-http.sqlite")
            .await;

    (async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (requests_tx, requests_rx) = oneshot::channel();
        let upstream = tokio::spawn(async move {
            let mut requests = Vec::new();
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = vec![0u8; 8192];
                let read = socket.read(&mut request).await.unwrap();
                requests.push(String::from_utf8_lossy(&request[..read]).to_string());
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            }
            let _ = requests_tx.send(requests);
        });

        let provider_id = 26040;
        let source_id = 26041;
        let provider = cyder_database::provider::ProviderRepository::create(
            &test_db_context,
            &cyder_database::provider::NewProvider {
                id: provider_id,
                provider_key: "responses-check-provider".to_string(),
                name: "Responses Check Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &cyder_database::provider::NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type: UpstreamProfileType::Responses,
                base_url: format!("http://{address}/proxy/v1/"),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Responses,
                )
            },
        )
        .await
        .expect("Responses provider seed should succeed")
        .provider;
        let saved_model = cyder_database::model::ModelRepository::create(
            &test_db_context,
            provider.id,
            "saved-responses-model",
            Some("saved-responses-real-model"),
            ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("saved Responses model should seed");
        let app_state = create_test_app_state(test_db_context.clone()).await;

        let created = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/credentials"),
                json!({
                    "api_key": "saved-responses-secret",
                    "description": "saved Responses check key"
                }),
            ),
        )
        .await;
        assert_eq!(created.status(), StatusCode::OK);
        let key_id = response_json(created).await["data"]["id"]
            .as_i64()
            .expect("saved key id");

        let saved = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "model_id": saved_model.id,
                    "provider_credential_id": key_id
                }),
            ),
        )
        .await;
        assert_eq!(saved.status(), StatusCode::OK);
        let saved_evidence = response_json(saved).await;
        assert_eq!(saved_evidence["data"]["profile_type"], "RESPONSES");
        assert_eq!(saved_evidence["data"]["provider_credential_id"], key_id);

        let draft = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "draft_model": {
                        "model_kind": "CHAT",
                        "upstream_model_name": "draft-responses-model"
                    },
                    "provider_credential": "draft-responses-secret"
                }),
            ),
        )
        .await;
        assert_eq!(draft.status(), StatusCode::OK);
        let draft_evidence = response_json(draft).await;
        assert_eq!(draft_evidence["data"]["profile_type"], "RESPONSES");
        assert_eq!(
            draft_evidence["data"]["provider_credential_id"],
            Value::Null
        );

        let requests = timeout(Duration::from_secs(2), requests_rx)
            .await
            .expect("both Responses checks should reach upstream")
            .expect("request evidence should be returned");
        assert_eq!(requests.len(), 2);
        for (request, expected_model, expected_secret) in [
            (
                &requests[0],
                "saved-responses-real-model",
                "saved-responses-secret",
            ),
            (
                &requests[1],
                "draft-responses-model",
                "draft-responses-secret",
            ),
        ] {
            let (head, body) = request
                .split_once("\r\n\r\n")
                .expect("HTTP request should contain a body");
            let head = head.to_ascii_lowercase();
            assert!(head.starts_with("post /proxy/v1/responses http/1.1"));
            assert!(head.contains(&format!("authorization: bearer {expected_secret}")));
            assert!(head.contains("accept-encoding: gzip, identity"));
            let body: Value = serde_json::from_str(body.trim()).expect("check body should be JSON");
            assert_eq!(body["model"], expected_model);
            assert_eq!(body["input"], "hi");
            assert_eq!(body["store"], false);
            assert_eq!(body["stream"], false);
            assert_eq!(body["max_output_tokens"], 1);
            assert!(body.get("messages").is_none());
        }

        app_state.flush_request_records().await;
        let records = RequestRecordRepository::list(
            &test_db_context,
            RequestRecordListQuery {
                limit: Some(10),
                ..Default::default()
            },
        )
        .await;
        assert!(
            records
                .expect("RequestRecords should query")
                .items
                .is_empty()
        );
        timeout(Duration::from_secs(2), upstream)
            .await
            .expect("upstream fixture should finish")
            .expect("upstream fixture should join");
    })
    .await;
}

#[tokio::test]
async fn saved_model_check_enforces_source_scope_before_any_upstream_call() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-provider-check-source-scope-http.sqlite")
            .await;

    (async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (request_tx, request_rx) = oneshot::channel();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 8192];
            let read = socket.read(&mut request).await.unwrap();
            let _ = request_tx.send(String::from_utf8_lossy(&request[..read]).to_string());
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
        });

        let provider_id = 26001;
        let checked_source_id = 26002;
        let unbound_source_id = 26003;
        let provider = cyder_database::provider::ProviderRepository::create(
            &test_db_context,
            &cyder_database::provider::NewProvider {
                id: provider_id,
                provider_key: "check-scope-provider".to_string(),
                name: "Check Scope Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &cyder_database::provider::NewUpstreamSource {
                id: checked_source_id,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: format!("http://{address}/v1"),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Openai,
                )
            },
        )
        .await
        .expect("provider seed should succeed")
        .provider;
        cyder_database::provider::UpstreamSourceRepository::create(
            &test_db_context,
            &cyder_database::provider::NewUpstreamSource {
                id: unbound_source_id,
                provider_id,
                profile_type: UpstreamProfileType::Responses,
                base_url: "http://127.0.0.1:9/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: false,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Responses,
                )
            },
        )
        .await
        .expect("unbound source seed should succeed");

        let source_config = ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
            source_id: checked_source_id,
            is_default: true,
        }]);
        let model = cyder_database::model::ModelRepository::create_with_source_config(
            &test_db_context,
            provider.id,
            "checkable-model",
            Some("checkable-real-model"),
            cyder_domain::enums::ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
            Some(&source_config),
        )
        .await
        .expect("model seed should succeed");
        let app_state = create_test_app_state(test_db_context.clone()).await;

        let valid = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{checked_source_id}/check"),
                json!({
                    "model_id": model.id,
                    "provider_credential": "draft-check-secret"
                }),
            ),
        )
        .await;
        assert_eq!(valid.status(), StatusCode::OK);
        let valid_body = response_json(valid).await;
        assert_eq!(valid_body["data"]["source_id"], checked_source_id);
        assert_eq!(valid_body["data"]["provider_credential_id"], Value::Null);
        assert!(!valid_body.to_string().contains("draft-check-secret"));
        assert!(
            request_rx
                .await
                .expect("valid check should call upstream")
                .contains("POST")
        );

        let unbound = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{unbound_source_id}/check"),
                json!({
                    "model_id": model.id,
                    "provider_credential": "draft-check-secret"
                }),
            ),
        )
        .await;
        assert_eq!(unbound.status(), StatusCode::BAD_REQUEST);
        let unbound_body = response_json(unbound).await;
        assert!(unbound_body.to_string().contains("not declared"));

        let other_provider = cyder_database::provider::ProviderRepository::create(
            &test_db_context,
            &cyder_database::provider::NewProvider {
                id: 26004,
                provider_key: "other-check-provider".to_string(),
                name: "Other Check Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &cyder_database::provider::NewUpstreamSource {
                id: 26005,
                provider_id: 26004,
                profile_type: UpstreamProfileType::Openai,
                base_url: "http://127.0.0.1:9/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Openai,
                )
            },
        )
        .await
        .expect("other provider seed should succeed")
        .provider;
        let other_model = cyder_database::model::ModelRepository::create(
            &test_db_context,
            other_provider.id,
            "other-model",
            None,
            cyder_domain::enums::ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("other model should seed");
        let wrong_owner = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{checked_source_id}/check"),
                json!({
                    "model_id": other_model.id,
                    "provider_credential": "draft-check-secret"
                }),
            ),
        )
        .await;
        assert_eq!(wrong_owner.status(), StatusCode::BAD_REQUEST);

        let source_delete = cyder_database::provider::UpstreamSourceRepository::preview_delete(
            &test_db_context,
            checked_source_id,
            provider_id,
        )
        .await
        .expect("checked source deletion should preview");
        cyder_database::provider::UpstreamSourceRepository::apply_delete(
            &test_db_context,
            checked_source_id,
            provider_id,
            source_delete.public_name_impact.contract_version(),
            source_delete.state_fingerprint,
        )
        .await
        .expect("checked source should soft delete");
        let deleted = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{checked_source_id}/check"),
                json!({
                    "model_id": model.id,
                    "provider_credential": "draft-check-secret"
                }),
            ),
        )
        .await;
        assert_eq!(deleted.status(), StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
async fn source_check_rejects_non_chat_saved_and_draft_models_without_upstream_call() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-provider-check-chat-only-http.sqlite").await;

    (async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let provider_id = 26020;
        let source_id = 26021;
        let provider = cyder_database::provider::ProviderRepository::create(
            &test_db_context,
            &cyder_database::provider::NewProvider {
                id: provider_id,
                provider_key: "chat-only-check-provider".to_string(),
                name: "Chat-only Check Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &cyder_database::provider::NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: format!("http://{address}/v1"),
                use_proxy: false,
                chat_completions_enabled: Some(false),
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Openai,
                )
            },
        )
        .await
        .expect("provider seed should succeed")
        .provider;
        let embedding_model = cyder_database::model::ModelRepository::create(
            &test_db_context,
            provider.id,
            "embedding-check-model",
            None,
            ModelKind::Embedding,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("embedding model should seed");
        let app_state = create_test_app_state(test_db_context.clone()).await;

        let saved = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "model_id": embedding_model.id,
                    "provider_credential": "must-not-leak-saved-kind"
                }),
            ),
        )
        .await;
        assert_eq!(saved.status(), StatusCode::BAD_REQUEST);
        let saved_body = response_json(saved).await;
        assert!(saved_body.to_string().contains("CHAT"));
        assert!(!saved_body.to_string().contains("must-not-leak-saved-kind"));

        let draft = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "draft_model": {
                        "model_kind": "RERANK",
                        "upstream_model_name": "rerank-check-model"
                    },
                    "provider_credential": "must-not-leak-draft-kind"
                }),
            ),
        )
        .await;
        assert_eq!(draft.status(), StatusCode::BAD_REQUEST);
        let draft_body = response_json(draft).await;
        assert!(draft_body.to_string().contains("CHAT"));
        assert!(!draft_body.to_string().contains("must-not-leak-draft-kind"));

        for invalid_payload in [
            json!({ "provider_credential": "must-not-leak-empty-model" }),
            json!({
                "model_id": embedding_model.id,
                "draft_model": {
                    "model_kind": "CHAT",
                    "upstream_model_name": "ambiguous-model"
                },
                "provider_credential": "must-not-leak-ambiguous-model"
            }),
        ] {
            let invalid = send(
                &app_state,
                json_request(
                    Method::POST,
                    &format!("/provider/{provider_id}/sources/{source_id}/check"),
                    invalid_payload,
                ),
            )
            .await;
            assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
            let invalid_body = response_json(invalid).await;
            assert!(invalid_body.to_string().contains("Exactly one"));
            assert!(!invalid_body.to_string().contains("must-not-leak"));
        }

        let disabled_operation = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "draft_model": {
                        "model_kind": "CHAT",
                        "upstream_model_name": "chat-model"
                    },
                    "provider_credential": "must-not-leak-disabled-operation"
                }),
            ),
        )
        .await;
        assert_eq!(disabled_operation.status(), StatusCode::BAD_REQUEST);
        let disabled_operation_body = response_json(disabled_operation).await;
        assert!(
            disabled_operation_body
                .to_string()
                .contains("operation is disabled")
        );
        assert!(
            !disabled_operation_body
                .to_string()
                .contains("must-not-leak-disabled-operation")
        );

        assert!(
            timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err(),
            "non-CHAT Source Checks must not contact the upstream"
        );
    })
    .await;
}

#[tokio::test]
async fn saved_check_applies_model_patch_while_draft_check_uses_source_patch_only() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-provider-check-patch-scope-http.sqlite").await;

    (async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (requests_tx, requests_rx) = oneshot::channel();
        tokio::spawn(async move {
            let mut requests = Vec::new();
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = vec![0u8; 8192];
                let read = socket.read(&mut request).await.unwrap();
                requests.push(String::from_utf8_lossy(&request[..read]).to_string());
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            }
            let _ = requests_tx.send(requests);
        });

        let provider_id = 26030;
        let source_id = 26031;
        let provider = cyder_database::provider::ProviderRepository::create(
            &test_db_context,
            &cyder_database::provider::NewProvider {
                id: provider_id,
                provider_key: "check-patch-scope-provider".to_string(),
                name: "Check Patch Scope Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &cyder_database::provider::NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: format!("http://{address}/v1"),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..cyder_database::provider::NewUpstreamSource::test_defaults(
                    UpstreamProfileType::Openai,
                )
            },
        )
        .await
        .expect("provider seed should succeed")
        .provider;
        let saved_model = cyder_database::model::ModelRepository::create(
            &test_db_context,
            provider.id,
            "saved-patch-check-model",
            None,
            ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("saved model should seed");

        let patch_input = |model_id, target: &str, value: &str| RequestPatchVariantInput {
            source_id,
            model_id,
            suffix: None,
            enabled: true,
            expose_in_models: false,
            rules: vec![RequestPatchRuleInput {
                placement: RequestPatchPlacement::Header,
                target: target.to_string(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(json!(value))),
                description: None,
            }],
        };
        RequestPatchVariantRepository::create(
            &test_db_context,
            &patch_input(None, "x-source-check-patch", "source"),
        )
        .await
        .expect("source patch should seed");
        RequestPatchVariantRepository::create(
            &test_db_context,
            &patch_input(Some(saved_model.id), "x-model-check-patch", "model"),
        )
        .await
        .expect("model patch should seed");

        let app_state = create_test_app_state(test_db_context.clone()).await;
        let saved = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "model_id": saved_model.id,
                    "provider_credential": "saved-patch-secret"
                }),
            ),
        )
        .await;
        assert_eq!(saved.status(), StatusCode::OK);

        let draft = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/sources/{source_id}/check"),
                json!({
                    "draft_model": {
                        "model_kind": "CHAT",
                        "upstream_model_name": "draft-patch-check-model"
                    },
                    "provider_credential": "draft-patch-secret"
                }),
            ),
        )
        .await;
        assert_eq!(draft.status(), StatusCode::OK);

        let requests = timeout(Duration::from_secs(2), requests_rx)
            .await
            .expect("both checks should reach upstream")
            .expect("request evidence should be returned");
        let saved_request = requests[0].to_ascii_lowercase();
        let draft_request = requests[1].to_ascii_lowercase();
        assert!(saved_request.contains("x-source-check-patch: source"));
        assert!(saved_request.contains("x-model-check-patch: model"));
        assert!(draft_request.contains("x-source-check-patch: source"));
        assert!(!draft_request.contains("x-model-check-patch"));
    })
    .await;
}

#[tokio::test]
async fn provider_check_header_stall_uses_proxy_policy_without_circuit_attribution() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (request_tx, request_rx) = oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0u8; 8192];
        let read = socket.read(&mut request).await.unwrap();
        let _ = request_tx.send(String::from_utf8_lossy(&request[..read]).to_string());
        sleep(Duration::from_secs(2)).await;
        let _ = socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
    });
    let provider = sample_provider(UpstreamProfileType::Openai, &format!("http://{address}/v1"));
    let mut proxy_timeouts = crate::config::ProxyTimeoutConfig::default();
    proxy_timeouts.request_send_seconds = 1;
    proxy_timeouts.total_seconds = 2;

    let error = timeout(
        Duration::from_secs(3),
        super::perform_provider_check(
            &reqwest::Client::new(),
            &provider,
            &provider.upstream_sources[0],
            &credential("provider-check-secret"),
            "model",
            &[],
            &proxy_timeouts,
            &crate::config::NonStreamResponseConfig::default(),
        ),
    )
    .await
    .expect("header stall should be bounded")
    .expect_err("header stall should fail the provider check");

    assert!(matches!(error, ManagerApiError::ParamInvalid(_)));
    let message = super::base_error_message(&error);
    assert!(!message.contains("provider-check-secret"));
    assert!(request_rx.await.unwrap().contains("POST"));
}

#[test]
fn provider_check_request_patch_conflict_preserves_proxy_error_code() {
    let error = super::provider_check_patch_error(crate::proxy::ProxyError::gateway(
        crate::proxy::ProxyErrorCode::RequestPatchConflictError,
        crate::proxy::ExecutionStage::Patch,
        crate::proxy::ResponseVisibility::NotVisible,
        None,
        "conflicting request patch rules",
    ));

    let message = super::base_error_message(&error);
    assert!(message.contains("request_patch_conflict_error"));
    assert!(message.contains("conflicting request patch rules"));
}

#[test]
fn bootstrap_provider_response_without_check_result_remains_null() {
    let response = super::build_bootstrap_response(
        sample_bootstrap_result(),
        "OpenAI api.example.com".to_string(),
        "openai-api-example-com".to_string(),
        None,
    );

    assert_eq!(response.provider_name, "OpenAI api.example.com");
    assert_eq!(response.provider_key, "openai-api-example-com");
    assert!(response.check_result.is_none());
}

#[test]
fn bootstrap_provider_response_can_carry_check_failure() {
    let response = super::build_bootstrap_response(
        sample_bootstrap_result(),
        "OpenAI api.example.com".to_string(),
        "openai-api-example-com".to_string(),
        Some(super::BootstrapCheckResult::failed("boom")),
    );

    let check_result = response.check_result.expect("check result should exist");
    assert_eq!(check_result.status, super::BootstrapCheckStatus::Failed);
    assert_eq!(check_result.message, "boom");
}

#[tokio::test]
async fn bootstrap_save_and_test_checks_chat_and_skips_non_chat_after_persisting() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-provider-bootstrap-chat-only-http.sqlite")
            .await;

    (async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 8192];
            let read = socket.read(&mut request).await.unwrap();
            let request = String::from_utf8_lossy(&request[..read]).to_string();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            request
        });
        let app_state = create_test_app_state(test_db_context.clone()).await;

        let chat_secret = "bootstrap-chat-secret-must-not-return";
        let chat = send(
            &app_state,
            json_request(
                Method::POST,
                "/provider/bootstrap",
                json!({
                    "initial_source": {
                        "profile_type": "OPENAI_COMPATIBLE",
                        "reported_cost_profile": "OPENROUTER_USAGE_COST_USD",
                        "base_url": format!("http://{address}/v1"),
                        "use_proxy": false,
                        "is_enabled": true,
                        "is_default": true
                    },
                    "credential_secret": chat_secret,
                    "public_name": "bootstrap-chat-model",
                    "model_kind": "CHAT",
                    "billing_mode": "METERED",
                    "key": "bootstrap-chat-provider",
                    "save_and_test": true
                }),
            ),
        )
        .await;
        assert_eq!(chat.status(), StatusCode::OK);
        let chat_body = response_json(chat).await;
        assert_eq!(chat_body["data"]["check_result"]["status"], "success");
        assert_eq!(
            chat_body["data"]["provider"]["upstream_sources"][0]["reported_cost_profile"],
            "OPENROUTER_USAGE_COST_USD"
        );
        assert!(!chat_body.to_string().contains(chat_secret));
        assert_eq!(chat_body["data"]["created_model"]["model_kind"], "CHAT");
        assert_eq!(
            chat_body["data"]["created_model"]["billing_mode"],
            "METERED"
        );

        let upstream_request = timeout(Duration::from_secs(2), upstream)
            .await
            .expect("CHAT bootstrap should reach upstream")
            .expect("upstream fixture should finish");
        assert!(upstream_request.contains("bootstrap-chat-model"));

        let embedding_secret = "bootstrap-embedding-secret-must-not-return";
        let embedding = send(
            &app_state,
            json_request(
                Method::POST,
                "/provider/bootstrap",
                json!({
                    "initial_source": {
                        "profile_type": "OPENAI",
                        "base_url": format!("http://{address}/v1"),
                        "use_proxy": false,
                        "is_enabled": true,
                        "is_default": true
                    },
                    "credential_secret": embedding_secret,
                    "public_name": "bootstrap-embedding-model",
                    "model_kind": "EMBEDDING",
                    "billing_mode": "FREE",
                    "key": "bootstrap-embedding-provider",
                    "save_and_test": true
                }),
            ),
        )
        .await;
        assert_eq!(embedding.status(), StatusCode::OK);
        let embedding_body = response_json(embedding).await;
        assert_eq!(
            embedding_body["data"]["check_result"]["status"],
            "check_skipped"
        );
        assert_eq!(
            embedding_body["data"]["created_model"]["model_kind"],
            "EMBEDDING"
        );
        assert_eq!(
            embedding_body["data"]["created_model"]["billing_mode"],
            "FREE"
        );
        assert!(!embedding_body.to_string().contains(embedding_secret));
        assert_eq!(
            cyder_database::provider::ProviderRepository::list_all(&test_db_context,)
                .await
                .expect("both bootstrap providers should persist")
                .len(),
            2
        );
    })
    .await;
}
