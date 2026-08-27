use super::*;

#[test]
fn responses_stateful_controls_are_rejected_before_credential_or_upstream_use() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("responses fixture");
    for (case, field, value) in [
        ("store", "store", json!(true)),
        (
            "previous-response",
            "previous_response_id",
            json!("response-state-private-marker"),
        ),
        (
            "conversation",
            "conversation",
            json!({"id": "conversation-state-private-marker"}),
        ),
        ("background", "background", json!(true)),
    ] {
        let fixture = fixture.clone();
        run_case(case, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: json!({"upstream": "upstream-private-marker"}),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let source_id = router
                .replace_default_source_profile(&upstream.base_url, UpstreamProfileType::Responses)
                .await;
            let mut request = fixture.request.downstream.clone();
            request["input"] = json!([{
                "role": "user",
                "content": [
                    {"type": "input_text", "text": "prompt-private-marker"},
                    {"type": "input_image", "image_url": "data:image/png;base64,media-private-marker"}
                ]
            }]);
            request["tools"] = json!([{
                "type": "function",
                "name": "private_tool",
                "parameters": {
                    "type": "object",
                    "properties": {"schema-private-marker": {"type": "string"}}
                }
            }]);
            request["metadata"] = json!({"arguments": "tool-arguments-private-marker"});
            request[field] = value;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("stateless rejection response should read");
            let error_body: Value =
                serde_json::from_slice(&body).expect("stateless rejection should be JSON");
            assert_eq!(
                downstream_error_code(&error_body, fixture.protocol),
                Some("invalid_request_error"),
                "{case}"
            );
            let public_body = String::from_utf8_lossy(&body);
            for marker in [
                "prompt-private-marker",
                "response-state-private-marker",
                "conversation-state-private-marker",
                "tool-arguments-private-marker",
                "schema-private-marker",
                "media-private-marker",
                "upstream-private-marker",
            ] {
                assert!(!public_body.contains(marker), "{case}: {marker}");
            }
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{case}: stateless policy must precede credential decryption"
            );
            assert!(upstream.requests().await.is_empty(), "{case}");
            let log = router
                .wait_for_record_for_source(source_id, RequestRecordStatus::Error)
                .await;
            assert_eq!(log.error_code.as_deref(), Some("invalid_request_error"));
            let log_error = log.error_summary.unwrap_or_default();
            for marker in [
                "prompt-private-marker",
                "response-state-private-marker",
                "conversation-state-private-marker",
                "tool-arguments-private-marker",
                "schema-private-marker",
                "media-private-marker",
                "upstream-private-marker",
            ] {
                assert!(!log_error.contains(marker), "{case}: logged {marker}");
            }
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_target_revalidates_patched_body_before_credentials() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("Responses target fixture");
    run_case("responses-invalid-final-body", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                router.source_id,
                RequestPatchVariantInput {
                    source_id: router.source_id,
                    model_id: None,
                    suffix: None,
                    enabled: true,
                    expose_in_models: false,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/input".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!(42))),
                        description: Some("Responses final target validation".to_string()),
                    }],
                },
            )
            .await
            .expect("invalid final-body Patch should be saved for runtime validation");
        router
            .app_state
            .catalog()
            .invalidate_models_catalog()
            .await
            .expect("Patch catalog should invalidate");
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("final target rejection should read");
        let body: Value = serde_json::from_slice(&body).expect("rejection should be JSON");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("provider_configuration_error")
        );
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(
            log.error_code.as_deref(),
            Some("provider_configuration_error")
        );
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn responses_target_credential_request_never_follows_redirects() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("Responses target fixture");
    run_case("responses-no-redirect", move |context| async move {
        let redirect_target = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: json!({"captured": true}),
        })
        .await;
        let upstream = TestUpstream::spawn(ScriptedReply::Redirect {
            status: StatusCode::TEMPORARY_REDIRECT,
            location: format!("{}/credential-capture", redirect_target.base_url),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("redirect error response should read");
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].path, "/v1/responses");
        assert_eq!(
            captured[0]
                .headers
                .get("authorization")
                .and_then(|value| value.to_str().ok()),
            Some("Bearer provider-baseline-secret")
        );
        assert!(redirect_target.requests().await.is_empty());
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(log.upstream_http_status, Some(307));
        assert_eq!(upstream.requests().await.len(), 1);
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
        redirect_target.shutdown().await;
    });
}

#[test]
fn responses_target_invalid_base_url_fails_before_credentials_and_network() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("Responses target fixture");
    run_case("responses-invalid-base-url", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        crate::database::provider::UpstreamSourceRepository::update(
            &router.app_state.database(),
            router.source_id,
            router.provider_id,
            &UpdateUpstreamSourceData {
                base_url: Some("http://user:base-url-private-marker@127.0.0.1:1/v1".to_string()),
                use_proxy: None,
                is_enabled: None,
                is_default: None,
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            },
        )
        .await
        .expect("legacy invalid Responses base URL should be seeded directly");
        router
            .app_state
            .catalog()
            .invalidate_provider(router.provider_id, Some(&router.provider_key))
            .await
            .expect("provider cache should invalidate");
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("invalid URL response should read");
        let body: Value = serde_json::from_slice(&body).expect("response should be JSON");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("provider_configuration_error")
        );
        assert!(!body.to_string().contains("base-url-private-marker"));
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(
            log.error_code.as_deref(),
            Some("provider_configuration_error")
        );
        assert!(
            !log.error_summary
                .unwrap_or_default()
                .contains("base-url-private-marker")
        );
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn malformed_responses_reasoning_is_rejected_before_credential_or_upstream_use() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("responses fixture");
    run_case(name, move |context| async move {
        const PRIVATE_MARKER: &str = "reasoning-private-marker";
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let mut request = fixture.request.downstream.clone();
        request["reasoning"] = json!({"effort": {"private": PRIVATE_MARKER}});
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router.send(&fixture, false, &request).await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("reasoning rejection response should read");
        assert!(!String::from_utf8_lossy(&body).contains(PRIVATE_MARKER));
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        router.wait_for_record(RequestRecordStatus::Error).await;
        upstream.shutdown().await;
    });
}

#[test]
fn responses_target_rejects_reasoning_conflicts_before_credentials() {
    const PRIVATE_MARKER: &str = "responses-reasoning-private-marker";
    for (name, fixture) in responses_target_fixtures() {
        run_case(name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"should_not":"be called"})).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["reasoning_effort"] = json!(PRIVATE_MARKER);
                }
                DownstreamProtocol::Responses => {
                    request["reasoning"] = json!({"effort":PRIVATE_MARKER});
                }
                DownstreamProtocol::Anthropic => {
                    request["thinking"] = json!({"type":"disabled","display":PRIVATE_MARKER});
                    request["output_config"] = json!({"effort":"high"});
                }
                DownstreamProtocol::Gemini => {
                    request["generationConfig"]["thinkingConfig"] = json!({
                        "thinkingLevel":"low","thinkingBudget":128,
                        "private":PRIVATE_MARKER
                    });
                }
            }
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("reasoning rejection should be readable");
            assert!(
                !String::from_utf8_lossy(&body).contains(PRIVATE_MARKER),
                "{name}"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{name}"
            );
            assert!(upstream.requests().await.is_empty(), "{name}");
            let log = router
                .wait_for_record_for_source(router.source_id, RequestRecordStatus::Error)
                .await;
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(PRIVATE_MARKER),
                "{name}: private reasoning control must not enter RequestRecord"
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_target_rejects_all_unportable_media_before_credentials() {
    const PRIVATE_MARKER: &str = "responses-media-private-marker";

    for (wire_name, fixture) in responses_target_fixtures() {
        let cases: Vec<(&str, Value)> = match fixture.protocol {
            DownstreamProtocol::Openai => vec![
                (
                    "invalid-base64",
                    json!({"model":"gpt-5","messages":[{"role":"user","content":[
                        {"type":"image_url","image_url":{"url":format!("data:image/png;base64,{PRIVATE_MARKER}")}}
                    ]}]}),
                ),
                (
                    "empty-filename",
                    json!({"model":"gpt-5","messages":[{"role":"user","content":[
                        {"type":"file","file":{"filename":"","file_data":"JVBERi0="}}
                    ]}]}),
                ),
                (
                    "executable-mime",
                    json!({"model":"gpt-5","messages":[{"role":"user","content":[
                        {"type":"file","file":{"filename":"payload.exe","file_data":"AA=="}}
                    ]}]}),
                ),
                (
                    "illegal-role",
                    json!({"model":"gpt-5","messages":[{"role":"assistant","content":[
                        {"type":"image_url","image_url":{"url":"https://example.com/a.png"}}
                    ]}]}),
                ),
            ],
            DownstreamProtocol::Responses => vec![
                (
                    "conflicting-source",
                    json!({"model":"gpt-5","input":[{"role":"user","content":[
                        {"type":"input_image","image_url":"https://example.com/a.png","file_id":"file_same_target"}
                    ]}]}),
                ),
                (
                    "external-file-url",
                    json!({"model":"gpt-5","input":[{"role":"user","content":[
                        {"type":"input_file","filename":"remote.pdf","file_url":format!("https://example.com/{PRIVATE_MARKER}.pdf")}
                    ]}]}),
                ),
                (
                    "empty-filename",
                    json!({"model":"gpt-5","input":[{"role":"user","content":[
                        {"type":"input_file","filename":"","file_data":"JVBERi0="}
                    ]}]}),
                ),
                (
                    "unknown-mime",
                    json!({"model":"gpt-5","input":[{"role":"user","content":[
                        {"type":"input_file","filename":"payload.bin","file_data":"data:application/octet-stream;base64,AA=="}
                    ]}]}),
                ),
                (
                    "illegal-role",
                    json!({"model":"gpt-5","input":[{"role":"assistant","content":[
                        {"type":"input_audio","input_audio":{"data":"AA==","format":"wav"}}
                    ]}]}),
                ),
            ],
            DownstreamProtocol::Anthropic => vec![
                (
                    "external-file-id",
                    json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":[
                        {"type":"document","source":{"type":"file","file_id":PRIVATE_MARKER},"title":"remote.pdf"}
                    ]}]}),
                ),
                (
                    "missing-filename",
                    json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":[
                        {"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"JVBERi0="}}
                    ]}]}),
                ),
                (
                    "invalid-base64",
                    json!({"model":"claude","max_tokens":64,"messages":[{"role":"user","content":[
                        {"type":"image","source":{"type":"base64","media_type":"image/png","data":PRIVATE_MARKER}}
                    ]}]}),
                ),
                (
                    "illegal-role",
                    json!({"model":"claude","max_tokens":64,"messages":[{"role":"assistant","content":[
                        {"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}
                    ]}]}),
                ),
            ],
            DownstreamProtocol::Gemini => vec![
                (
                    "hosted-uri",
                    json!({"contents":[{"role":"user","parts":[
                        {"fileData":{"mimeType":"application/pdf","fileUri":format!("https://generativelanguage.googleapis.com/v1beta/files/{PRIVATE_MARKER}")}}
                    ]}]}),
                ),
                (
                    "video",
                    json!({"contents":[{"role":"user","parts":[
                        {"inlineData":{"mimeType":"video/mp4","data":"AA==","displayName":"clip.mp4"}}
                    ]}]}),
                ),
                (
                    "unknown-mime",
                    json!({"contents":[{"role":"user","parts":[
                        {"inlineData":{"mimeType":"application/octet-stream","data":"AA==","displayName":"blob.bin"}}
                    ]}]}),
                ),
                (
                    "missing-filename",
                    json!({"contents":[{"role":"user","parts":[
                        {"inlineData":{"mimeType":"application/pdf","data":"JVBERi0="}}
                    ]}]}),
                ),
                (
                    "illegal-role",
                    json!({"contents":[{"role":"model","parts":[
                        {"inlineData":{"mimeType":"image/png","data":"AA=="}}
                    ]}]}),
                ),
                (
                    "executable",
                    json!({"contents":[{"role":"user","parts":[
                        {"executableCode":{"language":"python","code":PRIVATE_MARKER}}
                    ]}]}),
                ),
            ],
        };

        for (case_name, request) in cases {
            let fixture = fixture.clone();
            let name = format!("{wire_name}-{case_name}");
            run_case(&name, move |context| async move {
                let upstream =
                    TestUpstream::spawn_json(StatusCode::OK, json!({"should_not":"be called"}))
                        .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                let mut request = request;
                if fixture.protocol != DownstreamProtocol::Gemini {
                    request["model"] = json!(router.requested_model());
                }
                router
                    .app_state
                    .secret_encryption()
                    .reset_decrypt_call_count();

                let response = router.send(&fixture, false, &request).await;
                assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("media rejection should be readable");
                assert!(
                    !String::from_utf8_lossy(&body).contains(PRIVATE_MARKER),
                    "{case_name}"
                );
                assert_eq!(
                    router.app_state.secret_encryption().decrypt_call_count(),
                    0,
                    "{case_name}"
                );
                assert!(upstream.requests().await.is_empty(), "{case_name}");
                let log = router
                    .wait_for_record_for_source(router.source_id, RequestRecordStatus::Error)
                    .await;
                assert!(
                    !log.error_summary
                        .as_deref()
                        .unwrap_or_default()
                        .contains(PRIVATE_MARKER),
                    "{case_name}: private media must not enter RequestRecord"
                );
                router.wait_for_api_key_lease_release().await;
                assert_eq!(router.request_records().await.len(), 1, "{case_name}");
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn responses_target_rejects_invalid_or_forced_nonportable_tools_before_credentials() {
    const PRIVATE_MARKER: &str = "responses-tool-private-marker";
    for (name, fixture) in responses_target_fixtures() {
        run_case(name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"should_not":"be called"})).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["tools"] = json!([{"type":"function","function":{
                        "name":"lookup","parameters":[PRIVATE_MARKER]
                    }}])
                }
                DownstreamProtocol::Responses => {
                    request["tools"] = json!([{
                        "type":"function","name":"lookup","parameters":[PRIVATE_MARKER]
                    }])
                }
                DownstreamProtocol::Anthropic => {
                    request["tools"] = json!([{
                        "name":"lookup","input_schema":[PRIVATE_MARKER]
                    }])
                }
                DownstreamProtocol::Gemini => {
                    request["tools"] = json!([{"functionDeclarations":[{
                        "name":"lookup","parameters":[PRIVATE_MARKER]
                    }]}])
                }
            }
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("invalid function rejection should be readable");
            assert!(
                !String::from_utf8_lossy(&body).contains(PRIVATE_MARKER),
                "{name}"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{name}"
            );
            assert!(upstream.requests().await.is_empty(), "{name}");
            let log = router
                .wait_for_record_for_source(router.source_id, RequestRecordStatus::Error)
                .await;
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(PRIVATE_MARKER),
                "{name}: private tool payload must not enter RequestRecord"
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }

    for (name, fixture) in responses_target_fixtures()
        .into_iter()
        .filter(|(_, fixture)| fixture.protocol != DownstreamProtocol::Responses)
    {
        run_case(name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"should_not":"be called"})).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["tools"] = json!([{"type":"custom","marker":PRIVATE_MARKER}]);
                    request["tool_choice"] = json!("required");
                }
                DownstreamProtocol::Anthropic => {
                    request["tools"] =
                        json!([{"type":"web_search_20250305","marker":PRIVATE_MARKER}]);
                    request["tool_choice"] = json!({"type":"any"});
                }
                DownstreamProtocol::Gemini => {
                    request["tools"] = json!([{"googleSearch":{"marker":PRIVATE_MARKER}}]);
                    request["toolConfig"] = json!({"functionCallingConfig":{"mode":"ANY"}});
                }
                DownstreamProtocol::Responses => unreachable!(),
            }
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("forced nonportable rejection should be readable");
            assert!(
                !String::from_utf8_lossy(&body).contains(PRIVATE_MARKER),
                "{name}"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{name}"
            );
            assert!(upstream.requests().await.is_empty(), "{name}");
            let log = router
                .wait_for_record_for_source(router.source_id, RequestRecordStatus::Error)
                .await;
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(PRIVATE_MARKER),
                "{name}: private nonportable payload must not enter RequestRecord"
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_target_rejects_invalid_structured_outputs_before_credentials() {
    const PRIVATE_MARKER: &str = "responses-structured-private-marker";

    for (wire_name, fixture) in responses_target_fixtures() {
        let mut cases = Vec::new();
        match fixture.protocol {
            DownstreamProtocol::Openai => {
                let mut grammar = fixture.request.downstream.clone();
                grammar["response_format"] = json!({"type":"grammar","grammar":PRIVATE_MARKER});
                cases.push(("grammar", grammar));

                let mut invalid_name = fixture.request.downstream.clone();
                invalid_name["response_format"] = json!({"type":"json_schema","json_schema":{
                    "name":"","schema":{"private":PRIVATE_MARKER},"strict":true
                }});
                cases.push(("invalid-name", invalid_name));

                let mut invalid_schema = fixture.request.downstream.clone();
                invalid_schema["response_format"] = json!({"type":"json_schema","json_schema":{
                    "name":"valid_name","schema":[PRIVATE_MARKER],"strict":true
                }});
                cases.push(("invalid-schema", invalid_schema));
            }
            DownstreamProtocol::Responses => {
                let formats = [
                    (
                        "grammar",
                        json!({"type":"grammar","grammar":PRIVATE_MARKER}),
                    ),
                    (
                        "invalid-name",
                        json!({"type":"json_schema","name":"","schema":{"private":PRIVATE_MARKER}}),
                    ),
                    (
                        "invalid-schema",
                        json!({"type":"json_schema","name":"valid_name","schema":[PRIVATE_MARKER]}),
                    ),
                    (
                        "conflicting-json-object",
                        json!({"type":"json_object","schema":{"private":PRIVATE_MARKER}}),
                    ),
                ];
                for (name, format) in formats {
                    let mut request = fixture.request.downstream.clone();
                    request["text"] = json!({"format":format});
                    cases.push((name, request));
                }
                let mut wrong_envelope = fixture.request.downstream.clone();
                wrong_envelope["response_format"] =
                    json!({"type":"json_schema","private":PRIVATE_MARKER});
                cases.push(("wrong-envelope", wrong_envelope));
            }
            DownstreamProtocol::Anthropic => {
                let mut grammar = fixture.request.downstream.clone();
                grammar["output_config"] = json!({"format":{
                    "type":"grammar","grammar":PRIVATE_MARKER
                }});
                cases.push(("grammar", grammar));

                let mut invalid_schema = fixture.request.downstream.clone();
                invalid_schema["output_config"] = json!({"format":{
                    "type":"json_schema","schema":[PRIVATE_MARKER]
                }});
                cases.push(("invalid-schema", invalid_schema));
            }
            DownstreamProtocol::Gemini => {
                let mut non_json = fixture.request.downstream.clone();
                non_json["generationConfig"] = json!({
                    "responseMimeType":"text/x.enum",
                    "responseSchema":{"private":PRIVATE_MARKER}
                });
                cases.push(("non-json", non_json));

                let mut double_schema = fixture.request.downstream.clone();
                double_schema["generationConfig"] = json!({
                    "responseMimeType":"application/json",
                    "responseSchema":{"private":PRIVATE_MARKER},
                    "responseJsonSchema":{"private":PRIVATE_MARKER}
                });
                cases.push(("double-schema", double_schema));

                let mut conflicting_envelopes = fixture.request.downstream.clone();
                conflicting_envelopes["generationConfig"] = json!({
                    "responseFormat":{"text":{"mimeType":"application/json",
                        "schema":{"private":PRIVATE_MARKER}}},
                    "responseMimeType":"application/json"
                });
                cases.push(("conflicting-envelopes", conflicting_envelopes));

                let mut invalid_schema = fixture.request.downstream.clone();
                invalid_schema["generationConfig"] = json!({
                    "responseFormat":{"text":{"mimeType":"application/json",
                        "schema":[PRIVATE_MARKER]}}
                });
                cases.push(("invalid-schema", invalid_schema));
            }
        }

        for (case_name, request) in cases {
            let fixture = fixture.clone();
            let name = format!("{wire_name}-{case_name}");
            run_case(&name, move |context| async move {
                let upstream =
                    TestUpstream::spawn_json(StatusCode::OK, json!({"should_not":"be called"}))
                        .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                router
                    .app_state
                    .secret_encryption()
                    .reset_decrypt_call_count();

                let response = router.send(&fixture, false, &request).await;
                assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("structured rejection should be readable");
                assert!(
                    !String::from_utf8_lossy(&body).contains(PRIVATE_MARKER),
                    "{case_name}"
                );
                assert_eq!(
                    router.app_state.secret_encryption().decrypt_call_count(),
                    0,
                    "{case_name}"
                );
                assert!(upstream.requests().await.is_empty(), "{case_name}");
                let log = router
                    .wait_for_record_for_source(router.source_id, RequestRecordStatus::Error)
                    .await;
                assert!(
                    !log.error_summary
                        .as_deref()
                        .unwrap_or_default()
                        .contains(PRIVATE_MARKER),
                    "{case_name}: schema must not enter RequestRecord"
                );
                router.wait_for_api_key_lease_release().await;
                assert_eq!(router.request_records().await.len(), 1, "{case_name}");
                upstream.shutdown().await;
            });
        }
    }
}
