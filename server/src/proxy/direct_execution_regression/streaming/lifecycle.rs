use super::*;

#[test]
fn r3_19_structured_output_combines_with_tools_reasoning_media_and_stream_once() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Gemini target fixture");
    run_case(
        "r3-19-gemini-structured-combined-stream",
        move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: vec![GoldenEvent {
                    event: None,
                    data: json!({
                        "responseId":"gemini-combined-response",
                        "candidates":[{"index":0,"content":{"role":"model","parts":[
                            {"text":"{\"answer\":\"ok\"}"}
                        ]},"finishReason":"STOP"}],
                        "usageMetadata":{
                            "promptTokenCount":5,"candidatesTokenCount":3,"totalTokenCount":8
                        }
                    }),
                }],
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let request = json!({
                "model":"$REQUESTED_MODEL","stream":true,
                "messages":[{"role":"user","content":[
                    {"type":"text","text":"inspect"},
                    {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}}
                ]}],
                "tools":[{"type":"function","function":{
                    "name":"lookup","parameters":{"type":"object"},"strict":true
                }}],
                "reasoning_effort":"high",
                "response_format":{"type":"json_schema","json_schema":{
                    "name":"answer","schema":{"type":"object","properties":{
                        "answer":{"type":"string","x-future":true}
                    }},"strict":true
                }}
            });

            let response = router.send(&fixture, true, &request).await;

            assert_eq!(response.status(), StatusCode::OK);
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("combined stream response should complete");
            assert!(
                !String::from_utf8_lossy(&response_body).contains("error"),
                "{}",
                String::from_utf8_lossy(&response_body)
            );
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1);
            let body: Value = serde_json::from_slice(&requests[0].body)
                .expect("combined Gemini request should be JSON");
            assert_eq!(
                body["generationConfig"]["responseMimeType"],
                "application/json"
            );
            assert_eq!(
                body["generationConfig"]["responseJsonSchema"]["properties"]["answer"]["x-future"],
                true
            );
            assert_eq!(
                body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
                "high"
            );
            assert!(body["tools"].is_array());
            assert!(
                body["contents"][0]["parts"]
                    .as_array()
                    .is_some_and(|parts| {
                        parts.iter().any(|part| part.get("inlineData").is_some())
                    })
            );
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn streaming_request_with_provider_http_error_records_a_finite_response() {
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

        let response = router
            .send(&fixture, true, &fixture.stream.downstream_request)
            .await;

        assert_eq!(response.status().as_u16(), fixture.error.downstream_status);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("stream-request provider error should be a finite body");
        let body: Value = serde_json::from_slice(&body).expect("provider error should be JSON");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("upstream_rate_limit_error")
        );
        wait_for_artifact_success(&router.app_state, 4).await;
        let record = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(record.request_id, request_id);
        assert_eq!(record.stream_mode, RequestStreamMode::Streaming);
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(
            record.downstream_http_status,
            Some(i32::from(fixture.error.downstream_status))
        );
        assert_eq!(record.visibility, ResponseVisibility::NotVisible);
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("finite stream-request error Artifact metadata should query");
        assert_eq!(artifacts.len(), 4);
        assert_eq!(
            artifacts[2].initial_manifest.artifact_kind(),
            cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse
        );
        assert_eq!(
            artifacts[3].initial_manifest.artifact_kind(),
            cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn four_public_downstream_metered_stream_and_nonstream_settle_before_lease_release() {
    for (name, fixture) in openai_target_fixtures() {
        for is_stream in [false, true] {
            let fixture = fixture.clone();
            let case_name = format!(
                "{name}-metered-settlement-{}",
                if is_stream { "stream" } else { "nonstream" },
            );
            let runtime_case_name = case_name.clone();
            run_case(&case_name, move |context| async move {
                let case_name = runtime_case_name;
                let upstream = if is_stream {
                    TestUpstream::spawn(ScriptedReply::Sse {
                        events: fixture.stream.upstream_events.clone(),
                    })
                    .await
                } else {
                    TestUpstream::spawn(ScriptedReply::Json {
                        status: StatusCode::OK,
                        body: fixture.non_stream.upstream_response.clone(),
                    })
                    .await
                };
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                let before = configure_metered_ready_router(&router).await;
                let response = router
                    .send(&fixture, is_stream, &fixture.request.downstream)
                    .await;
                assert_eq!(response.status(), StatusCode::OK, "{case_name}");
                let request_id = assert_downstream_request_identity(&response);
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("metered response body should complete");
                router.app_state.flush_request_records().await;
                let writer_snapshot = router.app_state.evidence_writer().snapshot();
                assert_eq!(
                    writer_snapshot.gap_total, 0,
                    "{case_name}: metered Evidence V11 must persist: {writer_snapshot:?}",
                );
                let record = router.wait_for_record(RequestRecordStatus::Success).await;
                assert_eq!(record.request_id, request_id, "{case_name}");
                let settlement = CreditAccountRepository::load_settlement_by_request(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .expect("direct CreditSettlement should load")
                .expect("dispatched METERED terminal should create one CreditSettlement");
                let cost = CostFactRepository::load(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .unwrap()
                .unwrap();
                let (source_amount, expected_settlement_status) = match cost.fact.status() {
                    RatingStatus::Rated => (
                        cost.fact.calculated(),
                        cyder_domain::enums::CreditSettlementStatus::Settled,
                    ),
                    RatingStatus::PartiallyRated => (
                        cost.fact.known_subtotal(),
                        cyder_domain::enums::CreditSettlementStatus::PartiallySettled,
                    ),
                    status => panic!("{case_name}: unexpected terminal rating {status:?}"),
                };
                let source_amount = source_amount.expect("known direct metered source amount");
                assert_eq!(settlement.credit_account_id, before.id, "{case_name}");
                assert_eq!(settlement.account_currency.as_str(), "CNY");
                let converted = settlement
                    .converted_amount_picos
                    .expect("known metered subtotal should convert");
                assert!(converted > 0, "{case_name}");
                assert_eq!(settlement.status, expected_settlement_status, "{case_name}");
                let after = CreditAccountRepository::load(&router.app_state.database(), before.id)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(after.projection.revision, before.projection.revision + 1);
                assert_eq!(
                    after.projection.available_amount_picos,
                    before.projection.available_amount_picos - converted,
                    "{case_name}",
                );
                assert_eq!(
                    after.projection.consumed_amount_picos,
                    before.projection.consumed_amount_picos + converted,
                    "{case_name}",
                );
                assert_eq!(
                    after.projection.unknown_exposure_count,
                    before.projection.unknown_exposure_count
                        + u64::from(
                            expected_settlement_status
                                != cyder_domain::enums::CreditSettlementStatus::Settled,
                        ),
                    "{case_name}",
                );
                let transactions = CreditAccountRepository::list_transactions(
                    &router.app_state.database(),
                    before.id,
                    None,
                    10,
                )
                .await
                .unwrap();
                assert_eq!(
                    transactions
                        .items
                        .iter()
                        .filter(|transaction| {
                            transaction.kind
                                == cyder_domain::enums::CreditTransactionKind::CostDebit
                        })
                        .count(),
                    1,
                    "{case_name}",
                );
                let analysis = CostAnalysisRepository::load_projection(
                    &router.app_state.database(),
                    record.internal_record_id(),
                    DatabaseWorkload::Foreground,
                )
                .await
                .unwrap()
                .expect("Cost Analysis projection should exist");
                assert_eq!(
                    analysis
                        .measure
                        .calculated_amount_picos
                        .or(analysis.measure.known_subtotal_amount_picos),
                    Some(source_amount.amount_picos),
                    "{case_name}: Cost Analysis local source amount must match settlement",
                );
                let deadline = Instant::now() + WAIT_TIMEOUT;
                loop {
                    let runtime = router
                        .app_state
                        .credit_runtime()
                        .snapshot(before.id)
                        .await
                        .unwrap()
                        .expect("committed credit runtime snapshot should exist");
                    if runtime.facts.revision.projection == after.projection.revision
                        && runtime.in_flight_count == 0
                    {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "{case_name}: runtime publish must precede lease release",
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn direct_execution_regression_stream_events_usage_and_single_call_golden() {
    for (name, fixture) in generation_evidence_fixtures() {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: fixture.stream.upstream_events.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{name}: stream status");
            assert!(response.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|value| value.starts_with(&fixture.stream.downstream_content_type)), "{name}: stream content type");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let actual_events = parse_downstream_events(fixture.protocol, &body);
            assert_eq!(
                normalized_events(actual_events.clone()),
                normalized_events(fixture.stream.downstream_events.clone()),
                "{name}: ordered stream events; body={}",
                String::from_utf8_lossy(&body)
            );
            assert_eq!(
                stream_text(fixture.protocol, &actual_events),
                fixture.stream.expected_text,
                "{name}: stream text"
            );
            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &fixture,
                &captured,
                &fixture.stream.upstream_path,
                fixture.stream.upstream_query.as_deref(),
                &fixture.stream.upstream_request,
                &router.requested_model(),
                &request_id,
            );
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("successful stream should persist one RequestRecord");
            assert_eq!(record.status, RequestRecordStatus::Success, "{name}");
            assert_eq!(record.stream_mode, RequestStreamMode::Streaming, "{name}");
            assert_eq!(record.provider_id, Some(router.provider_id), "{name}");
            assert_eq!(record.model_id, Some(router.model_id), "{name}");
            assert_eq!(record.source_id, Some(router.source_id), "{name}");
            assert_eq!(
                record.provider_key_id,
                Some(router.provider_key_id),
                "{name}"
            );
            assert_initial_cost_evidence(
                &router.app_state,
                &record,
                RatingStatus::NotBillable,
                ReportedCostProfile::None,
                ReportedCostState::Absent,
                name,
            )
            .await;
            let sent = record
                .upstream_request_sent_after_ms
                .expect("stream send timing");
            let headers = record
                .upstream_response_headers_after_ms
                .expect("stream headers timing");
            let upstream_body = record
                .upstream_first_body_chunk_after_ms
                .expect("stream upstream body timing");
            let response_body = record
                .first_response_body_after_ms
                .expect("stream downstream body timing");
            let first_token = record.first_token_after_ms.expect("stream TTFT timing");
            assert!(sent <= headers, "{name}");
            assert!(headers <= upstream_body, "{name}");
            assert!(sent <= response_body, "{name}");
            assert!(response_body <= first_token, "{name}");
            assert!(first_token <= record.total_duration_ms, "{name}");
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("successful stream diagnostics should query");
            assert!(
                diagnostics
                    .transform_segments
                    .iter()
                    .all(|segment| segment.segment != "NON_STREAM_RESPONSE"),
                "{name}: stream execution must never persist a non-stream segment"
            );
            let upstream_protocol =
                upstream_runtime_profile(&fixture.profile_type).upstream_protocol;
            let stream_segments = diagnostics
                .transform_segments
                .iter()
                .filter(|segment| segment.segment == "STREAM_RESPONSE")
                .collect::<Vec<_>>();
            if cyder_transform::protocols_share_wire_format(fixture.protocol, upstream_protocol) {
                assert!(
                    stream_segments.is_empty(),
                    "{name}: same-wire normal is sparse"
                );
            } else {
                assert_eq!(stream_segments.len(), 1, "{name}: one stream summary");
                assert!(stream_segments[0].total_fact_count > 0, "{name}");
            }
            assert_complete_stream_response_artifacts(
                &router.app_state,
                &request_id,
                &events_to_sse_bytes(&fixture.stream.upstream_events),
                &body,
            )
            .await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn successful_stream_without_upstream_usage_keeps_tokens_unknown() {
    let (_, mut fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    fixture.stream.upstream_events.retain(|event| {
        event.data == Value::String("[DONE]".to_string()) || event.data.get("usage").is_none()
    });
    run_case("openai-missing-usage", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: fixture.stream.upstream_events.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, true, &fixture.stream.downstream_request)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("stream response should complete");
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &log.request_id,
        )
        .await
        .expect("missing stream usage diagnostics should query");
        let usage_fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            log.internal_record_id(),
        )
        .await
        .expect("missing OpenAI stream UsageFact should load")
        .expect("a completed dispatched stream must retain a partial UsageFact");
        assert_eq!(
            usage_fact.finality(),
            cyder_domain::usage::UsageFinality::Final
        );
        assert_eq!(
            usage_fact.meters().get(UsageMeter::TokenOutput),
            UsageValue::Unavailable,
        );
        assert!(
            diagnostics
                .events
                .iter()
                .any(|event| { event.kind.as_str() == "USAGE_OBSERVATION_DEGRADED" })
        );
        assert!(diagnostics.usage.iter().any(|usage| {
            usage.reason == cyder_domain::usage::UsageIssueReason::ExpectedFieldMissing.as_str()
        }));
        upstream.shutdown().await;
    });
}

#[test]
fn four_public_protocols_reject_sse_encoding_before_headers() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("text/event-stream; charset=utf-8".to_string()),
                content_encoding: Some("gzip".to_string()),
                body: gzip_bytes(b"data: provider-secret\n\n"),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let persisted_sink = router.install_recording_persisted_sink();

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{name}");
            assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("pre-commit SSE encoding error should be a readable envelope");
            let body: Value = serde_json::from_slice(&body)
                .expect("pre-commit SSE encoding error should use the protocol envelope");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_response_error"),
                "{name}"
            );
            assert_eq!(
                downstream_error_message(&body),
                Some("The gateway could not read a valid response from the upstream provider."),
                "{name}"
            );
            assert!(body.get("upstream_error").is_none(), "{name}");

            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}: no retry");
            assert_eq!(
                captured[0].headers.get("accept-encoding").unwrap(),
                "identity"
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.error_code.as_deref(), Some("upstream_response_error"));
            assert_eq!(log.upstream_http_status, Some(200));
            assert_single_persisted_terminal_fact(
                &persisted_sink,
                ExecutionStage::UpstreamResponse,
                ResponseVisibility::NotVisible,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn four_public_protocols_emit_one_native_terminal_on_cross_wire_stream_decode_failure() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
                first_event: GoldenEvent {
                    event: None,
                    data: Value::String("malformed-upstream-private-marker".to_string()),
                },
                dropped: Arc::clone(&dropped),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let source_id = match fixture.protocol {
                DownstreamProtocol::Openai => {
                    router
                        .replace_default_source_profile(
                            &upstream.base_url,
                            UpstreamProfileType::Gemini,
                        )
                        .await
                }
                DownstreamProtocol::Gemini => {
                    router
                        .replace_default_source_profile(
                            &upstream.base_url,
                            UpstreamProfileType::Openai,
                        )
                        .await
                }
                DownstreamProtocol::Responses | DownstreamProtocol::Anthropic => router.source_id,
            };
            let persisted_sink = router.install_recording_persisted_sink();

            let response = router
                .send(&fixture, true, &fixture.cancellation.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            assert_no_public_transform_diagnostics(&response);
            let request_id = assert_downstream_request_identity(&response);
            let mut body = response.into_body().into_data_stream();
            let terminal_chunk = timeout(WAIT_TIMEOUT, body.next())
                .await
                .expect("fatal terminal should arrive before deadline")
                .expect("fatal stream should contain one terminal chunk")
                .expect("native fatal terminal should close the Body normally");
            assert!(
                timeout(WAIT_TIMEOUT, body.next()).await.unwrap().is_none(),
                "{name}: native fatal must be the only Body terminal"
            );
            let terminal_events = parse_downstream_events(fixture.protocol, &terminal_chunk);
            assert_eq!(terminal_events.len(), 1, "{name}");
            assert_native_fatal_stream_event(fixture.protocol, &terminal_events[0], &request_id);
            dropped.wait().await;

            let log = router
                .wait_for_record_for_source(source_id, RequestRecordStatus::Error)
                .await;
            assert_eq!(log.request_id, request_id, "{name}");
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{name}"
            );
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("stream decode failure diagnostics should query");
            let stream_summary = diagnostics
                .transform_segments
                .iter()
                .find(|segment| segment.segment == "STREAM_RESPONSE")
                .expect("stream decode failure should persist one Summary");
            assert_eq!(stream_summary.highest_outcome, "FATAL_ERROR", "{name}");
            let stream_issues = diagnostics
                .transform_issues
                .iter()
                .filter(|issue| issue.segment == "STREAM_RESPONSE")
                .collect::<Vec<_>>();
            assert_eq!(stream_issues.len(), 1, "{name}");
            assert_eq!(stream_issues[0].outcome, "FATAL_ERROR", "{name}");
            assert_eq!(
                stream_issues[0].failure_origin.as_deref(),
                Some("UPSTREAM_PAYLOAD"),
                "{name}"
            );
            assert_single_persisted_terminal_fact(
                &persisted_sink,
                ExecutionStage::UpstreamResponse,
                ResponseVisibility::HeadersCommitted,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(
                upstream.requests().await.len(),
                1,
                "{name}: no retry or fallback"
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn cross_wire_target_stream_rejection_emits_one_native_terminal_and_releases_resources() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        const PRIVATE_MARKER: &str = "target-image-private-marker";
        const CODE: &str = "unsupported_capability_error";
        const MESSAGE: &str = "The selected target does not support the requested capability.";
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: GoldenEvent {
                event: None,
                data: json!({
                    "candidates":[{
                        "index":0,
                        "content":{
                            "role":"model",
                            "parts":[{
                                "inlineData":{
                                    "mimeType":"image/png",
                                    "data":PRIVATE_MARKER
                                }
                            }]
                        }
                    }]
                }),
            },
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let source_id = router
            .replace_default_source_profile(&upstream.base_url, UpstreamProfileType::Gemini)
            .await;
        let persisted_sink = router.install_recording_persisted_sink();

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let mut body = response.into_body().into_data_stream();
        let terminal_chunk = timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("target rejection terminal should arrive before deadline")
            .expect("target rejection should emit one terminal chunk")
            .expect("native target rejection terminal should close normally");
        assert!(
            timeout(WAIT_TIMEOUT, body.next()).await.unwrap().is_none(),
            "target rejection terminal must be the only downstream chunk"
        );
        assert_payload_free_transform_bytes(&terminal_chunk, PRIVATE_MARKER);
        let terminal_events = parse_downstream_events(fixture.protocol, &terminal_chunk);
        assert_eq!(terminal_events.len(), 1);
        let event = &terminal_events[0];
        assert_eq!(event.event, None);
        assert_eq!(event.data["error"]["code"], CODE);
        assert_eq!(event.data["error"]["type"], "invalid_request_error");
        assert_eq!(event.data["error"]["message"], MESSAGE);
        assert_eq!(event.data["request_id"], request_id);
        dropped.wait().await;

        let log = router
            .wait_for_record_for_source(source_id, RequestRecordStatus::Error)
            .await;
        assert_eq!(log.request_id, request_id);
        assert_eq!(log.error_code.as_deref(), Some(CODE));
        assert_eq!(
            log.source_selection_reason.as_deref(),
            Some("provider_default_transform")
        );
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("stream target rejection diagnostics should query");
        let stream_summary = diagnostics
            .transform_segments
            .iter()
            .find(|segment| segment.segment == "STREAM_RESPONSE")
            .expect("stream target rejection should persist one Summary");
        assert_eq!(stream_summary.highest_outcome, "EXPLICIT_REJECT");
        let stream_issues = diagnostics
            .transform_issues
            .iter()
            .filter(|issue| issue.segment == "STREAM_RESPONSE")
            .collect::<Vec<_>>();
        assert_eq!(stream_issues.len(), 1);
        assert_eq!(stream_issues[0].outcome, "EXPLICIT_REJECT");
        assert_eq!(stream_issues[0].action, "REJECT");
        assert_eq!(
            stream_issues[0].failure_origin.as_deref(),
            Some("TARGET_CAPABILITY")
        );
        assert_single_persisted_terminal_fact(
            &persisted_sink,
            ExecutionStage::Capability,
            ResponseVisibility::HeadersCommitted,
        )
        .await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(
            upstream.requests().await.len(),
            1,
            "target rejection must not switch Source, retry, or fall back"
        );
        upstream.shutdown().await;
    });
}

#[test]
fn four_public_protocols_terminate_body_on_sse_parser_failure() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                content_encoding: None,
                chunks: vec![
                    events_to_sse_bytes(&[fixture.cancellation.first_upstream_event.clone()]),
                    b"data: \xff\n\n".to_vec(),
                ],
                hang_after_chunks: true,
                dropped: Some(Arc::clone(&dropped)),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let persisted_sink = router.install_recording_persisted_sink();

            let response = router
                .send(&fixture, true, &fixture.cancellation.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            let request_id = assert_downstream_request_identity(&response);
            let mut body = response.into_body().into_data_stream();
            let mut successful_body = Vec::new();
            let mut saw_error = false;
            loop {
                let item = timeout(WAIT_TIMEOUT, body.next())
                    .await
                    .expect("post-commit parser failure should terminate before deadline");
                match item {
                    Some(Ok(chunk)) => successful_body.extend_from_slice(&chunk),
                    Some(Err(_)) => {
                        saw_error = true;
                        break;
                    }
                    None => break,
                }
            }
            assert!(
                saw_error,
                "{name}: parser failure must surface as a Body error"
            );
            assert!(
                !successful_body.is_empty(),
                "{name}: a valid event must precede failure"
            );
            assert!(
                !successful_body
                    .windows("upstream_response_error".len())
                    .any(|window| window == b"upstream_response_error"),
                "{name}: no second protocol envelope may be written after Body start"
            );
            assert!(
                timeout(WAIT_TIMEOUT, body.next()).await.unwrap().is_none(),
                "{name}: Body must end immediately after its single error"
            );
            dropped.wait().await;

            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.request_id, request_id, "{name}");
            assert_eq!(log.error_code.as_deref(), Some("upstream_response_error"));
            assert_eq!(log.upstream_http_status, Some(200));
            assert_single_persisted_terminal_fact(
                &persisted_sink,
                ExecutionStage::UpstreamResponse,
                ResponseVisibility::BodyStarted,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{name}");
            assert_eq!(upstream.requests().await.len(), 1, "{name}: no retry");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_sse_eof_residual_is_discarded() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let first_event = events_to_sse_bytes(&[fixture.cancellation.first_upstream_event.clone()]);
        let split = first_event.len() / 2;
        let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
            content_encoding: Some("identity".to_string()),
            chunks: vec![
                first_event[..split].to_vec(),
                first_event[split..].to_vec(),
                b"data: unterminated residual".to_vec(),
            ],
            hang_after_chunks: false,
            dropped: None,
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("EOF residual should be discarded without failing the stream");
        assert_eq!(parse_downstream_events(fixture.protocol, &body).len(), 1);
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert!(log.error_code.is_none());
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_stream_emits_one_event_per_downstream_body_chunk() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: fixture.stream.upstream_events.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let response = router
            .send(&fixture, true, &fixture.stream.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body().into_data_stream();
        let mut body_chunks = 0usize;
        while let Some(chunk) = body.next().await {
            let chunk = chunk.expect("valid stream chunk");
            assert_eq!(
                parse_downstream_events(fixture.protocol, &chunk).len(),
                1,
                "each downstream Body chunk must contain one transformed SSE event"
            );
            body_chunks += 1;
        }
        assert_eq!(body_chunks, fixture.stream.downstream_events.len());
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert!(log.error_code.is_none());
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_invalid_gzip_never_falls_back_to_compressed_bytes() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    for upstream_status in [StatusCode::OK, StatusCode::TOO_MANY_REQUESTS] {
        let fixture = fixture.clone();
        let case_name = if upstream_status.is_success() {
            "invalid-gzip-success"
        } else {
            "invalid-gzip-provider-error"
        };
        run_case(case_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: upstream_status,
                content_type: Some("application/json".to_string()),
                content_encoding: Some("gzip".to_string()),
                body: b"not-a-gzip-provider-body-secret".to_vec(),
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
                .unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_response_error"),
                "{case_name}"
            );
            assert!(body.get("upstream_error").is_none(), "{case_name}");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.upstream_http_status,
                Some(i32::from(upstream_status.as_u16())),
                "{case_name}"
            );
            assert!(
                !log.error_summary
                    .unwrap_or_default()
                    .contains("provider-body-secret"),
                "{case_name}"
            );
            assert_upstream_response_artifact_failure(
                &router.app_state,
                &request_id,
                ArtifactFailureCodeV4::BodyDecodeFailed,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_regression_interrupted_stream_logs_same_request_id() {
    for (name, fixture) in openai_target_fixtures() {
        let case_name = format!("interrupted-stream-{name}");
        run_case(&case_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::InterruptedSse {
                first_event: fixture.cancellation.first_upstream_event.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let persisted_sink = router.install_recording_persisted_sink();
            let response = router
                .send(&fixture, true, &fixture.cancellation.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            let request_id = assert_downstream_request_identity(&response);
            let mut body = response.into_body().into_data_stream();
            let first = timeout(WAIT_TIMEOUT, body.next())
                .await
                .expect("first downstream frame deadline")
                .expect("first downstream frame")
                .expect("first downstream frame should be readable");
            assert!(!first.is_empty(), "{name}");
            loop {
                match timeout(WAIT_TIMEOUT, body.next())
                    .await
                    .expect("stream interruption deadline")
                {
                    Some(Ok(chunk)) => {
                        assert!(
                            !chunk.is_empty(),
                            "{name}: native terminal frames must not be empty"
                        );
                    }
                    Some(Err(_)) | None => break,
                }
            }

            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.request_id, request_id,
                "{name}: interrupted stream response and persisted canonical request id"
            );
            assert_request_record_common(&router, &fixture, &log);
            assert_eq!(log.status, RequestRecordStatus::Error, "{name}");
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{name}"
            );
            assert_single_persisted_terminal_fact(
                &persisted_sink,
                ExecutionStage::UpstreamResponse,
                ResponseVisibility::BodyStarted,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{name}");
            assert_eq!(
                upstream.requests().await.len(),
                1,
                "{name}: partial stream must not retry or select another Source"
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_stream_interruption_before_first_chunk_is_headers_committed() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::InterruptedSseBeforeFirstEvent).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let persisted_sink = router.install_recording_persisted_sink();

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let first = timeout(WAIT_TIMEOUT, response.into_body().into_data_stream().next())
            .await
            .expect("pre-first-chunk interruption deadline")
            .expect("stream should yield an interruption");
        assert!(
            first.is_err(),
            "downstream body should fail before its first non-empty chunk"
        );

        persisted_sink.wait_for_count(1).await;
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("pre-first-chunk interruption should persist one RequestRecord");
        assert_eq!(record.request_id, request_id);
        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(
            record.error_code.as_deref(),
            Some("upstream_response_error")
        );
        assert_eq!(record.terminal_stage, ExecutionStage::UpstreamResponse);
        assert_eq!(record.visibility, ResponseVisibility::HeadersCommitted);
        assert!(record.upstream_request_sent_after_ms.is_some());
        assert!(record.upstream_response_headers_after_ms.is_some());
        assert!(record.upstream_first_body_chunk_after_ms.is_none());
        assert!(record.first_token_after_ms.is_none());
        assert!(record.first_response_body_after_ms.is_none());
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ExecutionInterrupted),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ExecutionInterrupted),
        )
        .await;
        assert!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::UpstreamResponse,
            )
            .await
            .is_empty()
        );
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("pre-first-chunk diagnostics should query");
        assert!(diagnostics.transform_segments.iter().all(|segment| {
            segment.segment != "STREAM_RESPONSE" && segment.segment != "NON_STREAM_RESPONSE"
        }));
        assert_single_persisted_terminal_fact(
            &persisted_sink,
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::HeadersCommitted,
        )
        .await;
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}
