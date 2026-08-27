use super::*;

#[test]
fn anthropic_target_fixtures_define_four_complete_protocols_and_reject_bad_overlays() {
    let target = anthropic_target_golden();
    let fixtures = anthropic_target_fixtures();

    assert_eq!(target.base_url, "/v1");
    assert_eq!(target.profile_type, UpstreamProfileType::Anthropic);
    assert_eq!(target.upstream_path, "/v1/messages");
    assert_eq!(
        fixtures.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        vec!["openai", "responses", "anthropic", "gemini"]
    );
    assert_eq!(target.requests.len(), 4);

    for (name, fixture) in fixtures {
        validate_fixture(name, &fixture);
        assert_eq!(
            fixture.profile_type,
            UpstreamProfileType::Anthropic,
            "{name}"
        );
        assert_eq!(fixture.request.upstream_path, "/v1/messages", "{name}");
        assert_eq!(fixture.stream.upstream_path, "/v1/messages", "{name}");
        assert_eq!(fixture.cancellation.upstream_path, "/v1/messages", "{name}");
        assert_eq!(
            fixture
                .upstream_headers
                .get("anthropic-version")
                .map(String::as_str),
            Some("2023-06-01"),
            "{name}"
        );
        assert_eq!(
            fixture
                .upstream_headers
                .get("x-api-key")
                .map(String::as_str),
            Some(PROVIDER_SECRET),
            "{name}"
        );
        for request in [&fixture.request.upstream, &fixture.stream.upstream_request] {
            assert_eq!(request["model"], "$UPSTREAM_MODEL", "{name}");
            assert_eq!(
                request["max_tokens"],
                if name == "anthropic" { 64 } else { 4096 },
                "{name}"
            );
        }
        if name == "anthropic" {
            assert!(fixture.request.upstream.get("stream").is_none(), "{name}");
        } else {
            assert_eq!(fixture.request.upstream["stream"], false, "{name}");
        }
        assert_eq!(fixture.stream.upstream_request["stream"], true, "{name}");
        assert_eq!(
            fixture.non_stream.upstream_response["stop_reason"],
            "end_turn"
        );
    }

    assert_eq!(
        (target.usage.input, target.usage.output, target.usage.total),
        (16, 7, 23)
    );
    assert_eq!(
        target.error.stream_error_event.event.as_deref(),
        Some("error")
    );

    let source: Value = serde_json::from_str(ANTHROPIC_TARGET_SOURCE).expect("valid source JSON");

    let mut missing = source.clone();
    missing["requests"]
        .as_array_mut()
        .expect("request cases")
        .pop();
    let error = parse_anthropic_target_golden(&missing.to_string()).expect_err("missing case");
    assert!(error.contains("must be exactly"));

    let mut duplicate = source.clone();
    let duplicate_case = duplicate["requests"][0].clone();
    duplicate["requests"]
        .as_array_mut()
        .expect("request cases")
        .push(duplicate_case);
    let error = parse_anthropic_target_golden(&duplicate.to_string()).expect_err("duplicate case");
    assert!(error.contains("duplicate Anthropic target request case"));

    let mut bad_path = source;
    bad_path["upstream_path"] = json!("/messages");
    let error = parse_anthropic_target_golden(&bad_path.to_string()).expect_err("bad path");
    assert!(error.contains("must be /v1/messages"));
}

#[test]
fn r3_19_gemini_target_fixture_loader_rejects_missing_duplicate_and_unknown_tags() {
    let source: Value = serde_json::from_str(GEMINI_TARGET_SOURCE).expect("valid source JSON");

    let mut missing = source.clone();
    missing
        .as_object_mut()
        .expect("fixture object")
        .remove("count_tokens");
    let error = parse_gemini_target_golden(&missing.to_string()).expect_err("missing section");
    assert!(error.contains("missing field `count_tokens`"), "{error}");

    let mut duplicate = source.clone();
    let duplicate_request = duplicate["requests"][0].clone();
    duplicate["requests"]
        .as_array_mut()
        .expect("request cases")
        .push(duplicate_request);
    let error = parse_gemini_target_golden(&duplicate.to_string()).expect_err("duplicate case");
    assert!(
        error.contains("duplicate Gemini target downstream request"),
        "{error}"
    );

    let mut illegal_protocol = source.clone();
    illegal_protocol["requests"][0]["downstream"] = json!("UNSUPPORTED");
    let error =
        parse_gemini_target_golden(&illegal_protocol.to_string()).expect_err("illegal protocol");
    assert!(error.contains("unknown variant"), "{error}");

    let mut illegal_capability = source.clone();
    illegal_capability["requests"][0]["advanced"][0]["capability"] = json!("web_search");
    let error = parse_gemini_target_golden(&illegal_capability.to_string())
        .expect_err("illegal capability");
    assert!(error.contains("unknown variant"), "{error}");

    let mut illegal_terminal = source.clone();
    illegal_terminal["terminal_cases"][0]["terminal"] = json!("future_unknown");
    let error =
        parse_gemini_target_golden(&illegal_terminal.to_string()).expect_err("illegal terminal");
    assert!(error.contains("unknown variant"), "{error}");

    let mut unknown_fixture_tag = source;
    unknown_fixture_tag["future_fixture_contract"] = json!(true);
    let error = parse_gemini_target_golden(&unknown_fixture_tag.to_string())
        .expect_err("unknown fixture tag");
    assert!(error.contains("unknown field"), "{error}");
}

#[test]
fn r3_19_gemini_repeated_http_errors_do_not_gate_the_next_request() {
    for (name, fixture) in gemini_target_fixtures() {
        let case_name = format!("r3-19-gemini-repeated-http-error-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::TOO_MANY_REQUESTS,
                fixture.error.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            for attempt in 0..2 {
                let response = router
                    .send(&fixture, false, &fixture.error.downstream_request)
                    .await;
                assert_eq!(
                    response.status(),
                    StatusCode::TOO_MANY_REQUESTS,
                    "{case_name}: attempt {attempt}"
                );
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("repeated Gemini HTTP error should read");
                let body: Value = serde_json::from_slice(&body)
                    .expect("repeated Gemini HTTP error should be JSON");
                assert_eq!(
                    downstream_error_code(&body, fixture.protocol),
                    Some("upstream_rate_limit_error"),
                    "{case_name}: attempt {attempt}"
                );
                router.wait_for_api_key_lease_release().await;

                let deadline = Instant::now() + WAIT_TIMEOUT;
                loop {
                    let logs = router.request_records().await;
                    if logs.len() == attempt + 1 {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "{case_name}: one log per admitted request"
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(
                    upstream.requests().await.len(),
                    attempt + 1,
                    "{case_name}: no hidden retry and next request admitted"
                );
            }

            router.assert_no_api_key_usage_charge(&case_name).await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn anthropic_tool_invalid_references_and_forced_nonportable_are_zero_call() {
    for (case_name, protocol) in [
        ("anthropic-tool-dangling", DownstreamProtocol::Openai),
        ("anthropic-tool-duplicate", DownstreamProtocol::Openai),
        (
            "anthropic-tool-missing-reference",
            DownstreamProtocol::Openai,
        ),
        ("anthropic-tool-missing-id", DownstreamProtocol::Anthropic),
        ("anthropic-tool-bad-order", DownstreamProtocol::Anthropic),
        (
            "anthropic-tool-forced-nonportable",
            DownstreamProtocol::Responses,
        ),
    ] {
        let (_, fixture) = anthropic_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == protocol)
            .expect("Anthropic target fixture for invalid tools");
        run_case(case_name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, anthropic_portable_tools_response()).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();
            let model = router.requested_model();
            let request = match case_name {
                "anthropic-tool-dangling" => json!({
                    "model":model,
                    "messages":[{"role":"assistant","tool_calls":[
                        {"id":"dangling","type":"function","function":{"name":"lookup","arguments":"{}"}}
                    ]}]
                }),
                "anthropic-tool-duplicate" => json!({
                    "model":model,
                    "messages":[
                        {"role":"assistant","tool_calls":[
                            {"id":"duplicate","type":"function","function":{"name":"lookup","arguments":"{}"}},
                            {"id":"duplicate","type":"function","function":{"name":"lookup","arguments":"{}"}}
                        ]},
                        {"role":"tool","tool_call_id":"duplicate","content":"ok"}
                    ]
                }),
                "anthropic-tool-missing-reference" => json!({
                    "model":model,
                    "messages":[{"role":"tool","tool_call_id":"missing","content":"ok"}]
                }),
                "anthropic-tool-missing-id" => json!({
                    "model":model,"max_tokens":64,
                    "messages":[
                        {"role":"assistant","content":[{"type":"tool_use","name":"lookup","input":{}}]},
                        {"role":"user","content":[{"type":"tool_result","tool_use_id":"missing","content":"ok"}]}
                    ]
                }),
                "anthropic-tool-bad-order" => json!({
                    "model":model,"max_tokens":64,
                    "messages":[
                        {"role":"assistant","content":[{"type":"tool_use","id":"ordered","name":"lookup","input":{}}]},
                        {"role":"user","content":[
                            {"type":"text","text":"too early"},
                            {"type":"tool_result","tool_use_id":"ordered","content":"ok"}
                        ]}
                    ]
                }),
                "anthropic-tool-forced-nonportable" => json!({
                    "model":model,"input":"search",
                    "tools":[{"type":"web_search_preview"}],
                    "tool_choice":"required"
                }),
                _ => unreachable!("registered invalid portable tool case"),
            };

            let response = router.send(&fixture, false, &request).await;

            assert!(
                matches!(
                    response.status(),
                    StatusCode::BAD_REQUEST | StatusCode::INTERNAL_SERVER_ERROR
                ),
                "{case_name}: deterministic pre-transport rejection"
            );
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("invalid portable tool rejection should read");
            let body: Value = serde_json::from_slice(&body)
                .expect("invalid portable tool rejection should be JSON");
            assert!(
                downstream_error_code(&body, protocol).is_some(),
                "{case_name}"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{case_name}: reject before Provider Key resolution"
            );
            assert!(upstream.requests().await.is_empty(), "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert!(log.error_code.is_some(), "{case_name}");
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn invalid_structured_outputs_to_anthropic_are_zero_call() {
    for (case_name, protocol) in [
        (
            "openai-anthropic-json-object-zero-call",
            DownstreamProtocol::Openai,
        ),
        (
            "responses-anthropic-grammar-zero-call",
            DownstreamProtocol::Responses,
        ),
        (
            "anthropic-invalid-schema-zero-call",
            DownstreamProtocol::Anthropic,
        ),
        (
            "gemini-structured-conflict-zero-call",
            DownstreamProtocol::Gemini,
        ),
    ] {
        let (_, fixture) = anthropic_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == protocol)
            .expect("Anthropic target fixture for invalid structured output");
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
                    "model":model,"messages":[{"role":"user","content":"json"}],
                    "response_format":{"type":"json_object"}
                }),
                DownstreamProtocol::Responses => json!({
                    "model":model,"input":"json","text":{"format":{
                        "type":"grammar","grammar":"private-schema-marker"
                    }}
                }),
                DownstreamProtocol::Anthropic => json!({
                    "model":model,"max_tokens":64,
                    "messages":[{"role":"user","content":"json"}],
                    "output_config":{"format":{"type":"json_schema",
                        "schema":["private-schema-marker"]}}
                }),
                DownstreamProtocol::Gemini => json!({
                    "contents":[{"role":"user","parts":[{"text":"json"}]}],
                    "generationConfig":{
                        "responseFormat":{"text":{"mimeType":"application/json",
                            "schema":{"type":"object"}}},
                        "responseJsonSchema":{"private":"private-schema-marker"}
                    }
                }),
            };

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("structured rejection should read");
            assert!(!String::from_utf8_lossy(&body).contains("private-schema-marker"));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty(), "{case_name}");
            router.wait_for_record(RequestRecordStatus::Error).await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            upstream.shutdown().await;
        });
    }
}

#[test]
fn anthropic_unknown_non_stream_terminal_fails_closed_cross_wire() {
    const PRIVATE_REASON: &str = "vendor_private_stop_reason";
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Anthropic target fixture");
    let mut upstream_body = fixture.non_stream.upstream_response.clone();
    upstream_body["stop_reason"] = json!(PRIVATE_REASON);
    upstream_body["vendor_extension"] = json!({"private": PRIVATE_REASON});
    run_case(
        "openai-anthropic-unknown-non-stream-terminal",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_body).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("unknown Anthropic terminal error should read");
            assert_payload_free_transform_bytes(&body, PRIVATE_REASON);
            let body: Value = serde_json::from_slice(&body).expect("error should be JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_response_error")
            );
            let captured = upstream.requests().await;
            assert_upstream(
                "openai-anthropic-unknown-non-stream-terminal",
                &fixture,
                &captured,
                &fixture.request.upstream_path,
                None,
                &fixture.request.upstream,
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.error_code.as_deref(), Some("upstream_response_error"));
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(PRIVATE_REASON)
            );
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}

#[test]
fn responses_unknown_incomplete_reason_fails_closed_cross_wire() {
    const PRIVATE_REASON: &str = "future_private_incomplete_reason";

    for (name, fixture) in responses_target_fixtures()
        .into_iter()
        .filter(|(_, fixture)| fixture.protocol != DownstreamProtocol::Responses)
    {
        let mut upstream_body = fixture.non_stream.upstream_response.clone();
        upstream_body["status"] = json!("incomplete");
        upstream_body["completed_at"] = Value::Null;
        upstream_body["incomplete_details"] = json!({"reason": PRIVATE_REASON});
        upstream_body["output"][0]["status"] = json!("incomplete");
        upstream_body["vendor_extension"] = json!({"private": PRIVATE_REASON});
        let case_name = format!("responses-target-{name}-unknown-incomplete-reason");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: upstream_body,
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("unknown incomplete reason error should read");
            assert_payload_free_transform_bytes(&body, PRIVATE_REASON);
            let body: Value = serde_json::from_slice(&body).expect("error should be JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_response_error"),
                "{case_name}"
            );
            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &fixture,
                &captured,
                &fixture.request.upstream_path,
                fixture.request.upstream_query.as_deref(),
                &fixture.request.upstream,
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{case_name}"
            );
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(PRIVATE_REASON),
                "{case_name}: private incomplete reason must not enter logs"
            );
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn same_wire_non_stream_observation_failure_preserves_upstream_bytes() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let original = b"same-wire-not-json\n".to_vec();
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
            .expect("same-wire response body should read");
        assert_eq!(body.as_ref(), original.as_slice());
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert!(log.error_code.is_none());
        assert_eq!(log.upstream_http_status, Some(200));
        assert_eq!(upstream.requests().await.len(), 1);
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &log.request_id,
        )
        .await
        .expect("same-wire request diagnostics should query");
        assert!(
            diagnostics
                .transform_segments
                .iter()
                .all(|segment| segment.segment != "REQUEST")
        );
        assert!(
            diagnostics
                .transform_issues
                .iter()
                .all(|issue| issue.segment != "REQUEST")
        );
        let response_summary = diagnostics
            .transform_segments
            .iter()
            .find(|segment| segment.segment == "NON_STREAM_RESPONSE")
            .expect("same-wire observation degradation should persist a response summary");
        assert_eq!(response_summary.highest_outcome, "OBSERVATION_DEGRADED");
        assert_eq!(response_summary.observation_degraded_count, 1);
        let response_issues = diagnostics
            .transform_issues
            .iter()
            .filter(|issue| issue.segment == "NON_STREAM_RESPONSE")
            .collect::<Vec<_>>();
        assert_eq!(response_issues.len(), 1);
        assert_eq!(response_issues[0].outcome, "OBSERVATION_DEGRADED");
        assert_eq!(response_issues[0].failure_origin, None);
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn cross_wire_non_stream_decode_failure_returns_502_without_provider_body() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("responses fixture");
    run_case(name, move |context| async move {
        let marker = "cross-wire-provider-secret";
        let upstream = TestUpstream::spawn(ScriptedReply::Raw {
            status: StatusCode::OK,
            content_type: Some("application/json".to_string()),
            content_encoding: None,
            body: marker.as_bytes().to_vec(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let persisted_sink = router.install_recording_persisted_sink();

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("cross-wire transform error response should read");
        assert_payload_free_transform_bytes(&body, marker);
        assert!(
            !body
                .windows(marker.len())
                .any(|window| window == marker.as_bytes())
        );
        let body: Value = serde_json::from_slice(&body).expect("response should be JSON");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("upstream_response_error")
        );
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("cross-wire transform failure should persist RequestRecord");
        assert_eq!(
            record.error_code.as_deref(),
            Some("upstream_response_error")
        );
        assert_eq!(record.terminal_stage, ExecutionStage::UpstreamResponse);
        assert_eq!(record.visibility, ResponseVisibility::NotVisible);
        assert_eq!(record.upstream_http_status, Some(200));
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(record.downstream_http_status, Some(502));
        assert!(
            record
                .error_summary
                .as_deref()
                .is_some_and(|summary| !summary.contains(marker))
        );
        assert!(record.upstream_request_sent_after_ms.is_some());
        assert!(record.upstream_response_headers_after_ms.is_some());
        assert!(record.upstream_first_body_chunk_after_ms.is_some());
        assert_eq!(upstream.requests().await.len(), 1, "no retry or fallback");
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("cross-wire response failure diagnostics should query");
        let response_summary = diagnostics
            .transform_segments
            .iter()
            .find(|segment| segment.segment == "NON_STREAM_RESPONSE")
            .expect("cross-wire decode failure should persist a response summary");
        assert_eq!(response_summary.highest_outcome, "FATAL_ERROR");
        let response_issues = diagnostics
            .transform_issues
            .iter()
            .filter(|issue| issue.segment == "NON_STREAM_RESPONSE")
            .collect::<Vec<_>>();
        assert_eq!(response_issues.len(), 1);
        assert_eq!(response_issues[0].outcome, "FATAL_ERROR");
        assert_eq!(response_issues[0].action, "TERMINATE");
        assert_eq!(
            response_issues[0].failure_origin.as_deref(),
            Some("UPSTREAM_PAYLOAD")
        );
        assert_single_persisted_terminal_fact(
            &persisted_sink,
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::NotVisible,
        )
        .await;
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("cross-wire transform failure Artifact metadata should query");
        assert_eq!(artifacts.len(), 4);
        assert_eq!(
            artifacts[2].initial_manifest.artifact_kind(),
            crate::domain::request_evidence::ArtifactKindV4::UpstreamResponse
        );
        assert_eq!(
            artifacts[3].initial_manifest.artifact_kind(),
            crate::domain::request_evidence::ArtifactKindV4::DownstreamResponse
        );
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn typed_source_failure_is_protocol_stable_and_never_calls_upstream() {
    for (name, fixture) in fixtures() {
        let case_name = format!("typed-source-failure-{name}");
        run_case(&case_name, move |context| async move {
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
                    base_url: None,
                    use_proxy: None,
                    is_enabled: Some(false),
                    is_default: None,
                    updated_at: chrono::Utc::now().timestamp_millis(),
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect("Source should be disabled");
            router
                .app_state
                .catalog()
                .invalidate_provider(router.provider_id, Some(&router.provider_key))
                .await
                .expect("provider cache should invalidate");

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(
                response.status(),
                StatusCode::INTERNAL_SERVER_ERROR,
                "{name}"
            );
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Source failure response should be readable");
            let body: Value = serde_json::from_slice(&body)
                .expect("Source failure should use the downstream protocol envelope");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("provider_configuration_error"),
                "{name}"
            );
            assert!(upstream.requests().await.is_empty(), "{name}");
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("Source failure should persist one RequestRecord");
            assert_eq!(record.provider_id, Some(router.provider_id), "{name}");
            assert_eq!(record.model_id, Some(router.model_id), "{name}");
            assert!(record.source_id.is_none(), "{name}");
            assert_eq!(record.terminal_stage, ExecutionStage::Capability, "{name}");
            assert_pre_dispatch_has_no_cost_evidence(&router.app_state, &record, name).await;

            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("Source failure diagnostics should persist");
            assert_eq!(
                diagnostics
                    .events
                    .iter()
                    .map(|event| event.kind.as_str())
                    .collect::<Vec<_>>(),
                vec!["ACL_ALLOWED", "SOURCE_SELECTION_FAILED"],
                "{name}"
            );
            assert_eq!(diagnostics.sources.len(), 1, "{name}");
            assert!(!diagnostics.sources[0].selected, "{name}");
            assert_eq!(
                diagnostics.sources[0].selection_failure.as_deref(),
                Some("PROVIDER_DEFAULT_MISSING"),
                "{name}"
            );
            assert_eq!(diagnostics.sources[0].total_count, 1, "{name}");
            assert_eq!(diagnostics.sources[0].eligible_count, 0, "{name}");
            assert_eq!(diagnostics.sources[0].protocol_match_count, 0, "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn rejected_upstream_error_reservation_records_one_failure_without_double_counting() {
    let (name, fixture) = openai_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::from_u16(fixture.error.upstream_status).unwrap(),
            body: fixture.error.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router.app_state.artifact_writer().close_and_drain().await;

        let response = router
            .send(&fixture, false, &fixture.error.downstream_request)
            .await;

        assert_eq!(response.status().as_u16(), fixture.error.downstream_status);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Artifact reservation failure must not change the provider error response");
        let record = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(record.request_id, request_id);
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("FAILED Artifact manifests should persist with the provider error record");
        assert_eq!(artifacts.len(), 4);
        assert!(artifacts.iter().all(|artifact| {
            artifact.initial_manifest.capture_outcome()
                == crate::domain::request_evidence::ArtifactCaptureOutcomeV4::Failed
                && artifact.initial_manifest.failure_code()
                    == Some(ArtifactFailureCodeV4::WriterUnavailable)
        }));
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn four_public_downstream_metered_missing_binding_fails_before_upstream_send() {
    for (name, fixture) in openai_target_fixtures() {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            crate::database::model::ModelRepository::update(
                &router.app_state.database(),
                router.model_id,
                &UpdateModelData {
                    model_name: None,
                    real_model_name: None,
                    billing_mode: Some(crate::schema::enum_def::BillingMode::Metered),
                    is_enabled: None,
                },
            )
            .await
            .expect("billing mode should update");
            router
                .app_state
                .catalog()
                .invalidate_provider(router.provider_id, Some(&router.provider_key))
                .await
                .expect("billing mode update should invalidate catalog");

            for stream in [false, true] {
                let response = router
                    .send(&fixture, stream, &fixture.request.downstream)
                    .await;

                assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{name}");
                assert_eq!(
                    response.headers().get(CONTENT_TYPE).unwrap(),
                    "application/json",
                    "{name}"
                );
                assert!(
                    response
                        .headers()
                        .keys()
                        .all(|header| !header.as_str().contains("credit")),
                    "{name}: billing failures must not add credit headers"
                );
                let request_id = assert_downstream_request_identity(&response);
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("billing error response should read");
                let body: Value =
                    serde_json::from_slice(&body).expect("billing error response should be JSON");
                match fixture.protocol {
                    DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
                        assert_eq!(body["error"]["code"], "service_unavailable");
                        assert_eq!(body["error"]["type"], "server_error");
                    }
                    DownstreamProtocol::Anthropic => {
                        assert_eq!(body["type"], "error");
                        assert_eq!(body["error"]["code"], "service_unavailable");
                        assert_eq!(body["error"]["type"], "api_error");
                    }
                    DownstreamProtocol::Gemini => {
                        assert_eq!(body["error"]["status"], "UNAVAILABLE");
                        assert_eq!(
                            body["error"]["details"][0]["metadata"]["cyder_code"],
                            "service_unavailable"
                        );
                    }
                }
                assert_eq!(
                    body["error"]["message"],
                    "The service is temporarily unavailable."
                );
                let rendered = body.to_string();
                for private_reason in [
                    "missing_rate_card_binding",
                    "rate_card",
                    "redis",
                    "database",
                    "fx_",
                ] {
                    assert!(
                        !rendered.contains(private_reason),
                        "{name}: leaked billing reason {private_reason}"
                    );
                }

                router.app_state.flush_request_records().await;
                let timeline = RequestRecordRepository::get_diagnostics_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .expect("billing diagnostic should persist");
                assert!(timeline.events.iter().any(|event| matches!(
                    &event.detail,
                    crate::domain::request_evidence::DiagnosticDetailV3::BillingDecision(
                        crate::domain::request_evidence::BillingDecisionDetailV1 {
                            reason: crate::domain::request_evidence::BillingDiagnosticReasonV1::RateCardNotReady,
                        }
                    )
                )));
            }
            assert!(
                upstream.requests().await.is_empty(),
                "{name}: billing preflight must fail before real upstream send"
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_repeated_upstream_failures_never_create_cross_request_gating() {
    const RETIRED_FAILURE_THRESHOLD: usize = 5;
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::from_u16(fixture.error.upstream_status).unwrap(),
            body: fixture.error.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        for attempt in 0..=RETIRED_FAILURE_THRESHOLD {
            let response = router
                .send(&fixture, false, &fixture.error.downstream_request)
                .await;
            assert_eq!(
                response.status().as_u16(),
                fixture.error.downstream_status,
                "attempt {attempt} should preserve the upstream error status"
            );
            assert!(
                response.headers().get("retry-after").is_none(),
                "attempt {attempt} must not expose a cross-request Retry-After"
            );
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("repeated error response should be readable");
            let body: Value =
                serde_json::from_slice(&body).expect("repeated error response should be JSON");
            assert_eq!(
                body,
                render_request_id(&fixture.error.downstream_response, &request_id),
                "attempt {attempt} should preserve the authentic error envelope"
            );
            router.wait_for_api_key_lease_release().await;

            let logs = router.request_records().await;
            assert_eq!(
                logs.len(),
                attempt + 1,
                "attempt {attempt} should persist exactly one request-level log"
            );
            assert!(logs.iter().all(|log| {
                log.status == RequestRecordStatus::Error
                    && log.error_code.as_deref() == Some("upstream_rate_limit_error")
                    && log.upstream_http_status == Some(429)
            }));
        }

        assert_eq!(
            upstream.requests().await.len(),
            RETIRED_FAILURE_THRESHOLD + 1,
            "the request after the retired threshold must still reach upstream"
        );
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_connect_failure_has_fixed_gateway_payload_without_upstream_extension() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let unused_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("unused local endpoint should bind");
        let unused_addr = unused_listener
            .local_addr()
            .expect("unused local endpoint address");
        drop(unused_listener);
        let endpoint = format!("http://{unused_addr}");
        let router = RouterFixture::new(context, &fixture, &endpoint).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("connect error response should read");
        let body: Value =
            serde_json::from_slice(&body).expect("connect error response should be json");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("upstream_connect_error")
        );
        assert_eq!(
            downstream_error_message(&body),
            Some("The gateway could not connect to the upstream provider.")
        );
        assert!(body.get("upstream_error").is_none());

        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(log.error_code.as_deref(), Some("upstream_connect_error"));
        assert!(log.upstream_http_status.is_none());
    });
}

#[test]
fn direct_execution_non_stream_body_interruption_is_an_upstream_response_error() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::InterruptedBody {
            content_type: "application/json".to_string(),
            first_chunk: br#"{"partial":"#.to_vec(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("interrupted response error envelope should read");
        let body: Value = serde_json::from_slice(&body).expect("response should be JSON");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("upstream_response_error")
        );
        assert_eq!(upstream.requests().await.len(), 1);

        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(log.error_code.as_deref(), Some("upstream_response_error"));
        assert_upstream_response_artifact_failure(
            &router.app_state,
            &request_id,
            ArtifactFailureCodeV4::BodyReadFailed,
        )
        .await;
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_non_stream_identity_and_gzip_enforce_exact_and_plus_one_limits() {
    const LIMIT: usize = 1_048_576;
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");

    for (case_name, use_gzip, body_size, succeeds) in [
        ("identity-exact-limit", false, LIMIT, true),
        ("identity-raw-plus-one", false, LIMIT + 1, false),
        ("gzip-decoded-exact-limit", true, LIMIT, true),
        ("gzip-decoded-plus-one", true, LIMIT + 1, false),
    ] {
        let fixture = fixture.clone();
        run_case(case_name, move |context| async move {
            let response_value = json_body_with_exact_serialized_size(body_size);
            let decoded = serde_json::to_vec(&response_value).unwrap();
            let (content_encoding, wire_body) = if use_gzip {
                (Some("gzip".to_string()), gzip_bytes(&decoded))
            } else {
                (None, decoded)
            };
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding,
                body: wire_body,
            })
            .await;
            let mut router =
                RouterFixture::new(context.clone(), &fixture, &upstream.base_url).await;
            router
                .replace_proxy_request_config(one_mib_non_stream_proxy_config(65_536))
                .await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(
                response.status(),
                if succeeds {
                    StatusCode::OK
                } else {
                    StatusCode::BAD_GATEWAY
                },
                "{case_name}"
            );
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("non-stream response should be a complete envelope");
            if succeeds {
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body, response_value, "{case_name}");
            } else {
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(
                    downstream_error_code(&body, fixture.protocol),
                    Some("upstream_response_error"),
                    "{case_name}"
                );
            }

            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{case_name}: no retry");
            assert_eq!(
                captured[0].headers.get("accept-encoding").unwrap(),
                "gzip, identity",
                "{case_name}"
            );
            let expected_status = if succeeds {
                RequestRecordStatus::Success
            } else {
                RequestRecordStatus::Error
            };
            let log = router.wait_for_record(expected_status).await;
            assert_eq!(log.upstream_http_status, Some(200), "{case_name}");
            assert_eq!(
                log.error_code.as_deref(),
                (!succeeds).then_some("upstream_response_error"),
                "{case_name}"
            );
            assert_eq!(
                log.actual_response_mode,
                ActualResponseMode::NonStreaming,
                "{case_name}"
            );
            assert_eq!(
                log.downstream_http_status,
                Some(if succeeds { 200 } else { 502 }),
                "{case_name}"
            );
            if succeeds {
                let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .expect("successful response Artifact metadata should query");
                assert_eq!(artifacts.len(), 4, "{case_name}");
                assert_eq!(
                    artifacts[2].initial_manifest.artifact_kind(),
                    crate::domain::request_evidence::ArtifactKindV4::UpstreamResponse,
                    "{case_name}"
                );
                assert_eq!(
                    artifacts[2].initial_manifest.capture_outcome(),
                    crate::domain::request_evidence::ArtifactCaptureOutcomeV4::Complete,
                    "{case_name}"
                );
                assert_eq!(
                    artifacts[2].initial_manifest.original_size_bytes(),
                    Some(LIMIT as i64),
                    "{case_name}"
                );
                assert_eq!(
                    artifacts[3].initial_manifest.artifact_kind(),
                    crate::domain::request_evidence::ArtifactKindV4::DownstreamResponse,
                    "{case_name}"
                );
                assert_eq!(
                    artifacts[3].initial_manifest.capture_outcome(),
                    crate::domain::request_evidence::ArtifactCaptureOutcomeV4::Complete,
                    "{case_name}"
                );
                assert_eq!(
                    artifacts[3].initial_manifest.original_size_bytes(),
                    Some(LIMIT as i64),
                    "{case_name}"
                );
            } else {
                assert_upstream_response_artifact_failure(
                    &router.app_state,
                    &request_id,
                    ArtifactFailureCodeV4::BodyLimitExceeded,
                )
                .await;
            }
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn four_public_protocols_use_existing_envelopes_for_non_stream_response_limit() {
    const LIMIT: usize = 1_048_576;
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                body: vec![b'x'; LIMIT + 1],
            })
            .await;
            let mut router =
                RouterFixture::new(context.clone(), &fixture, &upstream.base_url).await;
            router
                .replace_proxy_request_config(one_mib_non_stream_proxy_config(65_536))
                .await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("{name}: response limit envelope should read");
            let body: Value = serde_json::from_slice(&body).expect("response should be JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_response_error"),
                "{name}"
            );
            assert_eq!(upstream.requests().await.len(), 1, "{name}: no retry");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{name}"
            );
            assert_eq!(log.upstream_http_status, Some(200), "{name}");
            assert_upstream_response_artifact_failure(
                &router.app_state,
                &request_id,
                ArtifactFailureCodeV4::BodyLimitExceeded,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn four_public_protocols_use_existing_envelopes_for_decoded_response_limit() {
    const LIMIT: usize = 1_048_576;
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let decoded = serde_json::to_vec(&json_body_with_exact_serialized_size(LIMIT + 1))
                .expect("decoded-limit fixture should serialize");
            let wire_body = gzip_bytes(&decoded);
            assert!(
                wire_body.len() < LIMIT,
                "{name}: fixture must isolate decoded limit"
            );
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: Some("gzip".to_string()),
                body: wire_body,
            })
            .await;
            let mut router =
                RouterFixture::new(context.clone(), &fixture, &upstream.base_url).await;
            router
                .replace_proxy_request_config(one_mib_non_stream_proxy_config(65_536))
                .await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("{name}: decoded response limit envelope should read");
            let body: Value = serde_json::from_slice(&body).expect("response should be JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_response_error"),
                "{name}"
            );
            assert_eq!(upstream.requests().await.len(), 1, "{name}: no retry");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{name}"
            );
            assert_eq!(log.upstream_http_status, Some(200), "{name}");
            assert_upstream_response_artifact_failure(
                &router.app_state,
                &request_id,
                ArtifactFailureCodeV4::BodyLimitExceeded,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn four_public_protocols_preserve_bounded_provider_error_when_body_reaches_hard_limit() {
    const DISCLOSURE_LIMIT: usize = 1_024;
    const RAW_LIMIT: usize = 1_048_576;
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let marker = format!("provider-error-prefix-{name}");
            let mut upstream_body = marker.as_bytes().to_vec();
            upstream_body.resize(RAW_LIMIT + 1, b'x');
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::TOO_MANY_REQUESTS,
                content_type: Some("text/plain; private=discarded".to_string()),
                content_encoding: None,
                body: upstream_body,
            })
            .await;
            let mut router =
                RouterFixture::new(context.clone(), &fixture, &upstream.base_url).await;
            router
                .replace_proxy_request_config(one_mib_non_stream_proxy_config(DISCLOSURE_LIMIT))
                .await;

            let response = router
                .send(&fixture, false, &fixture.error.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS, "{name}");
            assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_rate_limit_error"),
                "{name}"
            );
            assert_eq!(body["upstream_error"]["status"], 429, "{name}");
            assert_eq!(body["upstream_error"]["truncated"], true, "{name}");
            assert_eq!(
                body["upstream_error"]["captured_bytes"], DISCLOSURE_LIMIT,
                "{name}"
            );
            assert_eq!(
                body["upstream_error"]["limit_bytes"], DISCLOSURE_LIMIT,
                "{name}"
            );
            assert!(
                body["upstream_error"]["body_text"]
                    .as_str()
                    .is_some_and(|body| body.starts_with(&marker)),
                "{name}"
            );
            assert_eq!(upstream.requests().await.len(), 1, "{name}: no retry");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.error_code.as_deref(), Some("upstream_rate_limit_error"));
            assert_eq!(log.upstream_http_status, Some(429));
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(&marker),
                "{name}: Provider body must not enter persisted operator diagnostics"
            );
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_provider_error_hard_limit_preserves_status_and_disclosure_prefix() {
    const DISCLOSURE_LIMIT: usize = 1_024;
    const RAW_LIMIT: usize = 1_048_576;
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    for (case_name, upstream_status, downstream_status, error_code) in [
        (
            "hard-limit-400",
            StatusCode::BAD_REQUEST,
            StatusCode::BAD_REQUEST,
            "upstream_invalid_request_error",
        ),
        (
            "hard-limit-401",
            StatusCode::UNAUTHORIZED,
            StatusCode::BAD_GATEWAY,
            "upstream_authentication_error",
        ),
        (
            "hard-limit-413",
            StatusCode::PAYLOAD_TOO_LARGE,
            StatusCode::PAYLOAD_TOO_LARGE,
            "upstream_payload_too_large_error",
        ),
        (
            "hard-limit-429",
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::TOO_MANY_REQUESTS,
            "upstream_rate_limit_error",
        ),
        (
            "hard-limit-503",
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::SERVICE_UNAVAILABLE,
            "upstream_service_error",
        ),
    ] {
        let fixture = fixture.clone();
        run_case(case_name, move |context| async move {
            let marker = format!("provider-body-secret-marker-{case_name}");
            let mut upstream_body = marker.as_bytes().to_vec();
            upstream_body.resize(RAW_LIMIT + 1, b'x');
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: upstream_status,
                content_type: Some("text/plain; private=discarded".to_string()),
                content_encoding: None,
                body: upstream_body,
            })
            .await;
            let mut router =
                RouterFixture::new(context.clone(), &fixture, &upstream.base_url).await;
            router
                .replace_proxy_request_config(one_mib_non_stream_proxy_config(DISCLOSURE_LIMIT))
                .await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), downstream_status, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some(error_code),
                "{case_name}"
            );
            assert_eq!(
                body["upstream_error"]["status"],
                upstream_status.as_u16(),
                "{case_name}"
            );
            assert_eq!(body["upstream_error"]["truncated"], true, "{case_name}");
            assert_eq!(
                body["upstream_error"]["captured_bytes"], DISCLOSURE_LIMIT,
                "{case_name}"
            );
            assert_eq!(
                body["upstream_error"]["limit_bytes"], DISCLOSURE_LIMIT,
                "{case_name}"
            );
            assert!(
                body["upstream_error"]["body_text"]
                    .as_str()
                    .unwrap()
                    .starts_with(&marker),
                "{case_name}"
            );
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");

            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.upstream_http_status,
                Some(i32::from(upstream_status.as_u16())),
                "{case_name}"
            );
            assert_eq!(log.error_code.as_deref(), Some(error_code), "{case_name}");
            assert!(
                !log.error_summary.unwrap_or_default().contains(&marker),
                "{case_name}"
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn generation_model_kind_mismatch_is_rejected_for_all_downstream_protocols_before_decryption() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new_with_model_kind(
                context,
                &fixture,
                &upstream.base_url,
                ModelKind::Embedding,
            )
            .await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
            let request_id = assert_downstream_request_identity(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("model kind rejection response should read");
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty(), "{name}");
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("model kind rejection should persist RequestRecord");
            assert_eq!(record.model_kind, Some(ModelKind::Embedding));
            assert_eq!(
                record.error_code.as_deref(),
                Some("unsupported_capability_error")
            );
            assert_eq!(record.terminal_stage, ExecutionStage::Capability);
            assert_eq!(record.provider_id, Some(router.provider_id));
            assert_eq!(record.model_id, Some(router.model_id));
            assert!(record.source_id.is_none());
            assert!(record.provider_key_id.is_none());
            assert!(record.upstream_request_url.is_none());
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("model kind rejection diagnostics should persist");
            assert_eq!(diagnostics.events.len(), 1, "{name}");
            assert_eq!(diagnostics.events[0].kind, "ACL_ALLOWED", "{name}");
            assert_eq!(diagnostics.acls.len(), 1, "{name}");
            assert!(diagnostics.acls[0].allowed, "{name}");
            assert!(diagnostics.sources.is_empty(), "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_legacy_invalid_base_url_fails_before_upstream_access() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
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
                base_url: Some("http://user:secret@127.0.0.1:1/v1".to_string()),
                use_proxy: None,
                is_enabled: None,
                is_default: None,
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            },
        )
        .await
        .expect("legacy invalid base URL should be seeded directly");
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
            .expect("provider configuration response should read");
        let body: Value =
            serde_json::from_slice(&body).expect("provider configuration response should be json");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("provider_configuration_error")
        );
        assert_eq!(
            downstream_error_message(&body),
            Some("The gateway provider configuration is invalid.")
        );
        assert!(body.get("upstream_error").is_none());
        assert!(upstream.requests().await.is_empty());
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(
            log.error_code.as_deref(),
            Some("provider_configuration_error")
        );
        assert_eq!(
            log.error_summary.as_deref(),
            downstream_error_message(&body)
        );
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &log.request_id,
        )
        .await
        .expect("proxy preflight failure diagnostics should persist");
        assert!(diagnostics.provider_keys.is_empty());
        assert!(
            diagnostics
                .events
                .iter()
                .all(|event| !event.kind.starts_with("PROVIDER_KEY_"))
        );
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_missing_source_fails_before_upstream_access() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        crate::database::provider::UpstreamSourceRepository::hard_delete_for_test(
            &router.app_state.database(),
            router.source_id,
        )
        .await
        .expect("source should be removed for corruption fixture");
        let invalidation = router
            .app_state
            .catalog()
            .invalidate_provider(router.provider_id, Some(&router.provider_key))
            .await;
        assert!(
            invalidation.is_ok(),
            "zero-source provider aggregate should remain cacheable"
        );

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("missing Source response should be readable");
        assert!(upstream.requests().await.is_empty());
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("authenticated missing Source failure should persist RequestRecord");
        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(record.terminal_stage, ExecutionStage::Capability);
        assert_eq!(record.visibility, ResponseVisibility::NotVisible);
        assert_eq!(
            record.error_code.as_deref(),
            Some("provider_configuration_error")
        );
        assert_eq!(record.provider_id, Some(router.provider_id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert!(record.source_id.is_none());
        assert!(record.provider_key_id.is_none());
        assert!(record.upstream_request_url.is_none());
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("missing Source diagnostics should persist");
        assert_eq!(
            diagnostics
                .events
                .iter()
                .map(|event| event.kind.as_str())
                .collect::<Vec<_>>(),
            vec!["ACL_ALLOWED", "SOURCE_SELECTION_FAILED"]
        );
        assert_eq!(diagnostics.sources.len(), 1);
        assert!(!diagnostics.sources[0].selected);
        assert_eq!(
            diagnostics.sources[0].selection_failure.as_deref(),
            Some("PROVIDER_DEFAULT_MISSING")
        );
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_proxy_requirement_without_configuration_fails_closed() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let mut router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let mut app_state = (*router.app_state).clone();
        *app_state.infra_mut_for_test() = Arc::new(
            AppInfra::new_with_config(
                OutboundHttpConfig::default(),
                ProxyRequestConfig::default(),
                None,
            )
            .await,
        );
        router.app_state = Arc::new(app_state);
        crate::database::provider::UpstreamSourceRepository::update(
            &router.app_state.database(),
            router.source_id,
            router.provider_id,
            &UpdateUpstreamSourceData {
                base_url: None,
                use_proxy: Some(true),
                is_enabled: None,
                is_default: None,
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            },
        )
        .await
        .expect("proxy requirement should be seeded directly");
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
            .expect("proxy configuration response should read");
        let body: Value =
            serde_json::from_slice(&body).expect("proxy configuration response should be json");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("provider_configuration_error")
        );
        assert_eq!(
            downstream_error_message(&body),
            Some("The gateway provider configuration is invalid.")
        );
        assert!(body.get("upstream_error").is_none());
        assert!(upstream.requests().await.is_empty());
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(
            log.error_code.as_deref(),
            Some("provider_configuration_error")
        );
        assert_eq!(
            log.error_summary.as_deref(),
            downstream_error_message(&body)
        );
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &log.request_id,
        )
        .await
        .expect("missing proxy diagnostics should persist");
        assert!(diagnostics.provider_keys.is_empty());
        assert!(
            diagnostics
                .events
                .iter()
                .all(|event| !event.kind.starts_with("PROVIDER_KEY_"))
        );
        upstream.shutdown().await;
    });
}
