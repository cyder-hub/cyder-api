use super::*;

#[test]
fn r3_19_gemini_target_fixtures_define_complete_protocol_contract() {
    let target = gemini_target_golden();

    assert_eq!(target.fixture_version, 1);
    assert_eq!(target.model, "$UPSTREAM_MODEL");
    assert_eq!(target.profiles.len(), 2);
    assert_eq!(target.operations.len(), 3);
    assert_eq!(target.requests.len(), 4);
    assert_eq!(
        target
            .requests
            .iter()
            .map(|request| request.advanced.len())
            .sum::<usize>(),
        16
    );
    assert_eq!(target.terminal_cases.len(), 6);

    let gemini = target
        .profiles
        .iter()
        .find(|profile| profile.profile_type == UpstreamProfileType::Gemini)
        .expect("GEMINI profile fixture");
    assert_eq!(
        gemini.base_url,
        "https://generativelanguage.googleapis.com/v1beta/models"
    );
    assert_eq!(gemini.auth, GeminiFixtureAuth::XGoogApiKey);

    let vertex = target
        .profiles
        .iter()
        .find(|profile| profile.profile_type == UpstreamProfileType::Vertex)
        .expect("VERTEX profile fixture");
    assert_eq!(
        vertex.base_url,
        "https://us-central1-aiplatform.googleapis.com/v1/projects/project-fixture/locations/us-central1/publishers/google/models"
    );
    assert_eq!(vertex.auth, GeminiFixtureAuth::Bearer);

    for request in &target.requests {
        assert!(request.non_stream.is_object(), "{:?}", request.downstream);
        assert!(request.stream.is_object(), "{:?}", request.downstream);
        for advanced in &request.advanced {
            assert!(
                advanced.downstream_request.is_object(),
                "{:?} {:?}",
                request.downstream,
                advanced.capability
            );
            assert!(
                advanced.expected_upstream.is_object(),
                "{:?} {:?}",
                request.downstream,
                advanced.capability
            );
            assert!(
                advanced.rejection_request.is_object(),
                "{:?} {:?}",
                request.downstream,
                advanced.capability
            );
        }
    }

    assert_eq!(
        target.non_stream_response["candidates"][0]["finishReason"],
        "STOP"
    );
    assert_eq!(target.stream_events.len(), 3);
    assert_eq!(target.count_tokens.response["totalTokens"], json!(23));
    assert_eq!(target.error.http_429.status, 429);
    assert_eq!(
        target.error.http_429.response["error"]["status"],
        "RESOURCE_EXHAUSTED"
    );
    assert_eq!(
        target
            .cancellation
            .first_upstream_event
            .data
            .pointer("/candidates/0/content/parts/0/text"),
        Some(&json!("baseline "))
    );
    assert!(
        target
            .count_tokens
            .contents_request
            .get("contents")
            .is_some()
    );
    assert!(
        target
            .count_tokens
            .generate_content_request
            .get("generateContentRequest")
            .is_some()
    );

    for required in [
        "functionCall",
        "functionResponse",
        "thoughtSignature",
        "inlineData",
        "fileData",
    ] {
        assert!(
            target
                .official_fields
                .request_part_tags
                .iter()
                .any(|field| field == required),
            "missing official Part field {required}"
        );
    }
    for required in [
        "promptTokenCount",
        "candidatesTokenCount",
        "cachedContentTokenCount",
        "thoughtsTokenCount",
        "toolUsePromptTokenCount",
        "totalTokenCount",
    ] {
        assert!(
            target
                .official_fields
                .usage_fields
                .iter()
                .any(|field| field == required),
            "missing official usage field {required}"
        );
    }
}

#[test]
fn r3_19_gemini_query_auth_and_patch_boundary_is_enforced_end_to_end() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .expect("Gemini fixture");
    run_case("r3-19-gemini-query-boundary", move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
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
                        placement: RequestPatchPlacement::Query,
                        target: "trace".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!("manager-safe"))),
                        description: Some("R3.19 safe Gemini Query Patch".to_string()),
                    }],
                },
            )
            .await
            .expect("safe Query Patch should save");
        router
            .app_state
            .catalog()
            .invalidate_models_catalog()
            .await
            .expect("Patch catalog should invalidate");

        let uri = format!(
            "/gemini/v1beta/models/{}:generateContent?key={}&alt=client-owned&trace=downstream-owned&custom=discarded",
            router.requested_model(),
            router.downstream_key
        );
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(CONTENT_TYPE, "application/json")
            .header("authorization", "Bearer downstream-auth-private-marker")
            .header("x-api-key", "downstream-x-api-key-private-marker")
            .header("x-goog-api-key", &router.downstream_key)
            .header("cookie", "session=downstream-cookie-private-marker")
            .header(
                "proxy-authorization",
                "Basic downstream-proxy-private-marker",
            )
            .body(Body::from(
                serde_json::to_vec(&fixture.request.downstream).unwrap(),
            ))
            .expect("Gemini request");
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(SocketAddr::from((
                [127, 0, 0, 1],
                3019,
            ))));
        let response = create_proxy_router(Arc::new(ClientIdentityResolver::new(
            &ClientIdentityConfig::default(),
        )))
        .with_state(Arc::clone(&router.app_state))
        .oneshot(request)
        .await
        .expect("proxy router response");
        let response = router.remember_canonical_request_id(response).await;

        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Gemini response body");
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1);
        assert_eq!(
            captured[0].path,
            "/v1beta/models/baseline-upstream-model:generateContent"
        );
        assert_eq!(captured[0].query.as_deref(), Some("trace=manager-safe"));
        assert_eq!(
            captured[0]
                .headers
                .get("x-goog-api-key")
                .and_then(|value| value.to_str().ok()),
            Some(PROVIDER_SECRET)
        );
        for forbidden in [
            "authorization",
            "x-api-key",
            "cookie",
            "proxy-authorization",
        ] {
            assert!(!captured[0].headers.contains_key(forbidden), "{forbidden}");
        }
        assert_eq!(
            ["authorization", "x-api-key", "x-goog-api-key"]
                .into_iter()
                .map(|name| captured[0].headers.get_all(name).iter().count())
                .sum::<usize>(),
            1
        );
        router.wait_for_record(RequestRecordStatus::Success).await;
        upstream.shutdown().await;
    });
}

#[test]
fn r3_19_gemini_tool_and_reasoning_streams_preserve_ids_signatures_and_native_deltas() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Gemini advanced stream fixture");
    let events = vec![
        GoldenEvent {
            event: None,
            data: json!({
                "responseId":"gemini-advanced-stream-response",
                "candidates":[{"index":0,"content":{"role":"model","parts":[
                    {"text":"plan","thought":true,"thoughtSignature":"sig-reasoning"},
                    {"functionCall":{"id":"call-provider","name":"lookup","args":{"city":"Shanghai"}},"thoughtSignature":"sig-tool"}
                ]}}]
            }),
        },
        GoldenEvent {
            event: None,
            data: json!({
                "responseId":"gemini-advanced-stream-response",
                "candidates":[{"index":0,"content":{"role":"model","parts":[
                    {"text":" now","thought":true,"thoughtSignature":"sig-reasoning-tail"}
                ]},"finishReason":"STOP"}],
                "usageMetadata":{"promptTokenCount":4,"candidatesTokenCount":1,"thoughtsTokenCount":2,"totalTokenCount":7}
            }),
        },
    ];
    run_case(
        "r3-19-gemini-tool-reasoning-stream-ids-signatures",
        move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: events.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let request = json!({
                "model":"$REQUESTED_MODEL","stream":true,
                "messages":[{"role":"user","content":"plan and call"}],
                "tools":[{"type":"function","function":{
                    "name":"lookup","parameters":{"type":"object"},"strict":true
                }}],
                "reasoning_effort":"high"
            });

            let response = router.send(&fixture, true, &request).await;

            assert_eq!(response.status(), StatusCode::OK);
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("advanced Gemini stream response should complete");
            let downstream_events = parse_downstream_events(fixture.protocol, &body);
            let rendered = downstream_events
                .iter()
                .map(|event| event.data.to_string())
                .collect::<String>();
            assert!(rendered.contains("plan"));
            assert!(rendered.contains(" now"));
            assert!(rendered.contains("call-provider"));
            assert!(rendered.contains("lookup"));
            assert!(rendered.contains("Shanghai"));
            assert!(!rendered.contains("sig-reasoning"));
            assert!(!rendered.contains("sig-reasoning-tail"));
            assert!(!rendered.contains("sig-tool"));
            assert_eq!(
                downstream_events
                    .iter()
                    .filter(|event| event.data == "[DONE]")
                    .count(),
                1
            );
            assert_eq!(
                downstream_events
                    .iter()
                    .filter(|event| {
                        event.data.pointer("/choices/0/finish_reason") == Some(&json!("tool_calls"))
                    })
                    .count(),
                1
            );

            let captured = upstream.requests().await;
            assert_upstream(
                "r3-19-gemini-tool-reasoning-stream-ids-signatures",
                &fixture,
                &captured,
                &fixture.stream.upstream_path,
                fixture.stream.upstream_query.as_deref(),
                &json!({
                    "contents":[{"role":"user","parts":[{"text":"plan and call"}]}],
                    "generationConfig":{"candidateCount":1,"thinkingConfig":{"thinkingLevel":"high","includeThoughts":true}},
                    "tools":[{"functionDeclarations":[{"name":"lookup","parameters":{"type":"object"}}]}]
                }),
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_request_record_common(&router, &fixture, &log);
            assert!(log.error_code.is_none());
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("Gemini stream loss diagnostics should query");
            let stream_summary = diagnostics
                .transform_segments
                .iter()
                .find(|segment| segment.segment == "STREAM_RESPONSE")
                .expect("Gemini signature drops should persist one stream Summary");
            assert_eq!(stream_summary.highest_outcome, "CONTROLLED_LOSS_MINOR");
            let stream_issues = diagnostics
                .transform_issues
                .iter()
                .filter(|issue| issue.segment == "STREAM_RESPONSE")
                .collect::<Vec<_>>();
            assert!(!stream_issues.is_empty());
            assert!(stream_issues.iter().all(|issue| {
                issue.outcome == "CONTROLLED_LOSS_MINOR" && issue.failure_origin.is_none()
            }));
            assert!(
                !format!(
                    "{:?}{:?}",
                    diagnostics.transform_segments, diagnostics.transform_issues
                )
                .contains("sig-reasoning")
            );
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            assert_eq!(captured.len(), 1);
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r3_19_gemini_nonstream_terminal_families_preserve_same_wire_bytes_and_terminal_policy() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Gemini)
        .expect("native Gemini target fixture");
    let target = gemini_target_golden();

    for terminal_case in target.terminal_cases {
        let fixture = fixture.clone();
        let mut upstream_body = terminal_case.response;
        upstream_body["usageMetadata"] = json!({
            "promptTokenCount":11,
            "candidatesTokenCount":7,
            "totalTokenCount":18
        });
        upstream_body["futureResponseField"] = json!({"preserve":true});
        let raw = serde_json::to_vec_pretty(&upstream_body)
            .expect("Gemini terminal fixture should serialize");
        let expected_status = if matches!(
            terminal_case.terminal,
            GeminiFixtureTerminal::Stop
                | GeminiFixtureTerminal::MaxTokens
                | GeminiFixtureTerminal::Safety
                | GeminiFixtureTerminal::PromptBlock
        ) {
            RequestRecordStatus::Success
        } else {
            RequestRecordStatus::Error
        };
        let case_name = format!("r3-19-gemini-same-wire-{:?}", terminal_case.terminal);
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                body: raw.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("same-wire Gemini terminal response should read");
            assert_eq!(response_body.as_ref(), raw.as_slice(), "{case_name}");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(expected_status.clone()).await;
            if expected_status == RequestRecordStatus::Success {
            } else {
                assert_eq!(
                    log.error_code.as_deref(),
                    Some("upstream_response_error"),
                    "{case_name}"
                );
            }
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }

    let case_name = "r3-19-gemini-same-wire-malformed-json";
    run_case(case_name, move |context| async move {
        let raw = b"{private-gemini-malformed}".to_vec();
        let upstream = TestUpstream::spawn(ScriptedReply::Raw {
            status: StatusCode::OK,
            content_type: Some("application/json".to_string()),
            content_encoding: None,
            body: raw.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("malformed same-wire Gemini response should read");
        assert_eq!(response_body.as_ref(), raw.as_slice());
        assert_eq!(upstream.requests().await.len(), 1);
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(log.error_code.as_deref(), Some("upstream_response_error"));
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn r3_19_gemini_cross_wire_terminal_mappings_are_committed_once() {
    for (protocol, upstream_body, pointer, expected) in [
        (
            DownstreamProtocol::Openai,
            json!({
                "responseId":"gemini-tool-terminal",
                "candidates":[{"index":0,"content":{"role":"model","parts":[
                    {"text":"thinking","thought":true,"thoughtSignature":"sig-thinking"},
                    {"functionCall":{"name":"lookup","args":{"q":"safe"}},
                     "thoughtSignature":"sig-tool"}
                ]},"finishReason":"STOP"}]
            }),
            "/choices/0/finish_reason",
            "tool_calls",
        ),
        (
            DownstreamProtocol::Responses,
            json!({"promptFeedback":{"blockReason":"JAILBREAK"}}),
            "/incomplete_details/reason",
            "content_filter",
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({"candidates":[{"index":0,"finishReason":"MODEL_ARMOR"}]}),
            "/stop_reason",
            "refusal",
        ),
    ] {
        let (_, fixture) = gemini_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == protocol)
            .expect("cross-wire Gemini fixture");
        let case_name = format!("r3-19-gemini-terminal-mapping-{protocol:?}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_body).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("mapped Gemini response should read");
            let body: Value = serde_json::from_slice(&body).expect("mapped response JSON");
            assert_eq!(
                body.pointer(pointer).and_then(Value::as_str),
                Some(expected),
                "{case_name}"
            );
            if protocol == DownstreamProtocol::Openai {
                assert_eq!(
                    body.pointer("/choices/0/message/reasoning_content"),
                    Some(&json!("thinking"))
                );
                assert_eq!(
                    body.pointer("/choices/0/message/tool_calls/0/function/name"),
                    Some(&json!("lookup"))
                );
                assert!(
                    body.pointer("/choices/0/message/tool_calls/0/id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.starts_with("gemini-call-"))
                );
            }
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_gemini_cross_wire_failed_and_unconfirmed_terminals_are_preheader_502() {
    const PRIVATE_MARKER: &str = "private-gemini-terminal-marker";
    let cases = [
        (
            "application-failure",
            Some(json!({"candidates":[{"index":0,
                "finishReason":"MALFORMED_FUNCTION_CALL"}],
                "usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":7,
                    "totalTokenCount":18},
                "futureResponseField":PRIVATE_MARKER})),
        ),
        (
            "unknown",
            Some(
                json!({"candidates":[{"index":0,"finishReason":"FUTURE_REASON"}],
                "usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":7,
                    "totalTokenCount":18},
                "futureResponseField":PRIVATE_MARKER}),
            ),
        ),
        (
            "missing",
            Some(json!({"candidates":[{"index":0}],
                "usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":7,
                    "totalTokenCount":18},
                "futureResponseField":PRIVATE_MARKER})),
        ),
        (
            "multi-candidate",
            Some(json!({"candidates":[
                {"index":0,"finishReason":"STOP"},
                {"index":1,"finishReason":"STOP"}],
                "futureResponseField":PRIVATE_MARKER})),
        ),
        (
            "invalid-index",
            Some(json!({"candidates":[{"index":7,"finishReason":"STOP"}],
                "futureResponseField":PRIVATE_MARKER})),
        ),
        ("malformed-json", None),
    ];

    for (name, fixture) in gemini_target_fixtures()
        .into_iter()
        .filter(|(_, fixture)| fixture.protocol != DownstreamProtocol::Gemini)
    {
        for (terminal_name, upstream_body) in cases.clone() {
            let fixture = fixture.clone();
            let case_name = format!("r3-19-gemini-{name}-{terminal_name}-preheader");
            let runtime_name = case_name.clone();
            run_case(&runtime_name, move |context| async move {
                let upstream = match upstream_body {
                    Some(body) => TestUpstream::spawn_json(StatusCode::OK, body).await,
                    None => {
                        TestUpstream::spawn(ScriptedReply::Raw {
                            status: StatusCode::OK,
                            content_type: Some("application/json".to_string()),
                            content_encoding: None,
                            body: format!("{{{PRIVATE_MARKER}").into_bytes(),
                        })
                        .await
                    }
                };
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

                let response = router
                    .send(&fixture, false, &fixture.request.downstream)
                    .await;

                assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{case_name}");
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("Gemini terminal error envelope should read");
                assert_payload_free_transform_bytes(&body, PRIVATE_MARKER);
                let body: Value = serde_json::from_slice(&body).expect("error envelope JSON");
                assert_eq!(
                    downstream_error_code(&body, fixture.protocol),
                    Some("upstream_response_error"),
                    "{case_name}"
                );
                assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
                let log = router.wait_for_record(RequestRecordStatus::Error).await;
                assert_eq!(log.upstream_http_status, Some(200), "{case_name}");
                assert_eq!(
                    log.error_code.as_deref(),
                    Some("upstream_response_error"),
                    "{case_name}"
                );
                assert!(
                    !log.error_summary
                        .as_deref()
                        .unwrap_or_default()
                        .contains(PRIVATE_MARKER),
                    "{case_name}"
                );
                router.wait_for_api_key_lease_release().await;
                assert_eq!(router.request_records().await.len(), 1, "{case_name}");
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn gemini_to_anthropic_base_request_is_verified() {
    assert_anthropic_base_request_cell("gemini");
}

#[test]
fn gemini_positive_thinking_budget_to_anthropic_is_zero_call() {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Gemini)
        .expect("Gemini to Anthropic target fixture");
    run_case(
        "gemini-positive-thinking-budget-anthropic",
        move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, anthropic_reasoning_response()).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();
            let request = json!({
                "contents":[{"role":"user","parts":[{"text":"reason"}]}],
                "generationConfig":{"thinkingConfig":{"thinkingBudget":1024}}
            });

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("positive thinking budget rejection should read");
            let body: Value =
                serde_json::from_slice(&body).expect("positive thinking budget rejection JSON");
            assert!(downstream_error_code(&body, DownstreamProtocol::Gemini).is_some());
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty());
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.error_code.as_deref(), Some("invalid_request_error"));
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}
