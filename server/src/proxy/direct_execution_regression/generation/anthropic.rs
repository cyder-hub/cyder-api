use super::*;

#[test]
fn anthropic_target_materializes_native_requests_for_all_public_downstreams_and_modes() {
    for (name, fixture) in anthropic_target_fixtures() {
        for is_stream in [false, true] {
            let fixture = fixture.clone();
            let case_name = format!(
                "anthropic-materialize-{name}-{}",
                if is_stream { "stream" } else { "non-stream" }
            );
            let runtime_name = case_name.clone();
            run_case(&runtime_name, move |context| async move {
                let upstream = TestUpstream::spawn(ScriptedReply::Json {
                    status: StatusCode::TOO_MANY_REQUESTS,
                    body: fixture.error.upstream_response.clone(),
                })
                .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                router
                    .app_state
                    .secret_encryption()
                    .reset_decrypt_call_count();
                let downstream_request = if is_stream {
                    &fixture.stream.downstream_request
                } else {
                    &fixture.request.downstream
                };

                let response = router.send(&fixture, is_stream, downstream_request).await;

                assert_eq!(
                    response.status(),
                    StatusCode::TOO_MANY_REQUESTS,
                    "{case_name}"
                );
                let request_id = assert_downstream_request_identity(&response);
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("upstream error response should be consumed");
                let captured = upstream.requests().await;
                let (expected_body, expected_path) = if is_stream {
                    (
                        &fixture.stream.upstream_request,
                        &fixture.stream.upstream_path,
                    )
                } else {
                    (&fixture.request.upstream, &fixture.request.upstream_path)
                };
                assert_upstream(
                    name,
                    &fixture,
                    &captured,
                    expected_path,
                    None,
                    expected_body,
                    &router.requested_model(),
                    &request_id,
                );
                assert_eq!(
                    captured[0]
                        .headers
                        .get("accept-encoding")
                        .and_then(|value| value.to_str().ok()),
                    Some(if is_stream {
                        "identity"
                    } else {
                        "gzip, identity"
                    }),
                    "{case_name}"
                );
                assert_eq!(
                    captured[0]
                        .headers
                        .get("anthropic-version")
                        .and_then(|value| value.to_str().ok()),
                    Some("2023-06-01"),
                    "{case_name}"
                );
                assert_eq!(
                    captured[0]
                        .headers
                        .get("x-api-key")
                        .and_then(|value| value.to_str().ok()),
                    Some(PROVIDER_SECRET),
                    "{case_name}"
                );
                assert!(
                    !captured[0].headers.contains_key("authorization"),
                    "{case_name}"
                );
                assert!(
                    !captured[0].headers.contains_key("x-goog-api-key"),
                    "{case_name}"
                );
                assert!(
                    !captured[0].headers.contains_key("anthropic-beta"),
                    "{case_name}"
                );
                assert_eq!(
                    router.app_state.secret_encryption().decrypt_call_count(),
                    1,
                    "{case_name}: one request resolves one Provider Key"
                );
                let log = router.wait_for_record(RequestRecordStatus::Error).await;
                assert_request_record_common(&router, &fixture, &log);
                assert_eq!(log.upstream_http_status, Some(429), "{case_name}");
                assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
                router.wait_for_api_key_lease_release().await;
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn openai_to_anthropic_base_request_is_verified() {
    assert_anthropic_base_request_cell("openai");
}

#[test]
fn responses_to_anthropic_base_request_is_verified() {
    assert_anthropic_base_request_cell("responses");
}

#[test]
fn anthropic_to_anthropic_base_request_is_verified() {
    assert_anthropic_base_request_cell("anthropic");
}

#[test]
fn unportable_multimodal_inputs_to_anthropic_are_zero_call() {
    for (case_name, protocol) in [
        (
            "openai-anthropic-audio-zero-call",
            DownstreamProtocol::Openai,
        ),
        (
            "responses-anthropic-invalid-text-zero-call",
            DownstreamProtocol::Responses,
        ),
        (
            "gemini-anthropic-executable-zero-call",
            DownstreamProtocol::Gemini,
        ),
    ] {
        let (_, fixture) = anthropic_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == protocol)
            .expect("Anthropic target fixture for rejected multimodal input");
        run_case(case_name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, anthropic_multimodal_response()).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();
            let model = router.requested_model();
            let request = match protocol {
                DownstreamProtocol::Openai => json!({
                    "model":model,"messages":[{"role":"user","content":[
                        {"type":"input_audio","input_audio":{"data":"UklGRg==","format":"wav"}}
                    ]}]
                }),
                DownstreamProtocol::Responses => json!({
                    "model":model,"input":[{"type":"message","role":"user","content":[
                        {"type":"input_file","filename":"invalid.txt","file_data":"/w=="}
                    ]}]
                }),
                DownstreamProtocol::Gemini => json!({
                    "contents":[{"role":"user","parts":[
                        {"executableCode":{"language":"python","code":"private-media-marker"}}
                    ]}]
                }),
                DownstreamProtocol::Anthropic => unreachable!(),
            };

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("multimodal rejection response should read");
            assert!(!String::from_utf8_lossy(&body).contains("private-media-marker"));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty(), "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert!(
                matches!(
                    log.error_code.as_deref(),
                    Some("invalid_request_error" | "unsupported_capability_error")
                ),
                "{case_name}: {:?}",
                log.error_code
            );
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            upstream.shutdown().await;
        });
    }
}

#[test]
fn cross_wire_unknown_anthropic_target_field_is_zero_call() {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI to Anthropic target fixture");
    run_case(
        "openai-anthropic-unknown-field",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    RequestPatchVariantInput {
                        provider_id: router.provider_id,
                        request_contract: router.request_contract,
                        model_id: None,
                        suffix: None,
                        enabled: true,
                        expose_in_models: false,
                        rules: vec![RequestPatchRuleInput {
                            placement: RequestPatchPlacement::Body,
                            target: "/messages/0/content".to_string(),
                            operation: RequestPatchOperation::Set,
                            value_json: Some(Some(json!([{
                                "type": "server_tool_use",
                                "name": "payload-secret-marker"
                            }]))),
                            description: Some(
                                "Cross-Wire unknown Anthropic field rejection".to_string(),
                            ),
                        }],
                    },
                )
                .await
                .expect("unknown Anthropic target Patch should save for runtime validation");
            router
                .app_state
                .catalog()
                .invalidate_models_catalog()
                .await
                .expect("unknown Anthropic target Patch should invalidate catalog");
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
                .expect("unknown target field rejection should read");
            let body: Value = serde_json::from_slice(&body).expect("rejection should be JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("provider_configuration_error")
            );
            assert!(!body.to_string().contains("payload-secret-marker"));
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
                    .contains("payload-secret-marker")
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn anthropic_same_wire_non_stream_preserves_unknown_response_bytes() {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Anthropic)
        .expect("Anthropic same-wire target fixture");
    run_case(
        "anthropic-same-wire-non-stream-extension",
        move |context| async move {
            let original = br#"{
  "id": "msg_extension",
  "type": "message",
  "role": "assistant",
  "content": [{"type":"vendor_future_block","private":{"opaque":true}}],
  "model": "baseline-upstream-model",
  "stop_reason": "vendor_future_stop",
  "stop_sequence": null,
  "usage": {"input_tokens":11,"output_tokens":7,"cache_read_input_tokens":3,"cache_creation_input_tokens":2},
  "vendor_extension": {"spacing":"must remain exact"}
}
"#
            .to_vec();
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                body: original.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("same-wire extension response should read");
            assert_eq!(body.as_ref(), original.as_slice());
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_request_record_common(&router, &fixture, &log);
            assert_eq!(log.upstream_http_status, Some(200));
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}
