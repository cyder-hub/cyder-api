use super::*;

#[test]
fn responses_stream_completed_and_incomplete_close_upstream_once_for_all_downstreams() {
    let target = responses_target_golden();
    for (name, fixture) in responses_target_fixtures() {
        for incomplete in [false, true] {
            let fixture = fixture.clone();
            let mut upstream_events = target.stream_events.clone();
            if incomplete {
                let terminal = upstream_events
                    .last_mut()
                    .expect("Responses stream terminal fixture");
                terminal.event = Some("response.incomplete".to_string());
                terminal.data["type"] = json!("response.incomplete");
                terminal.data["response"]["status"] = json!("incomplete");
                terminal.data["response"]["incomplete_details"] =
                    json!({"reason": "max_output_tokens"});
                terminal.data["response"]["output"][0]["status"] = json!("incomplete");
            }
            let terminal_sequence = upstream_events
                .last()
                .and_then(|event| event.data["sequence_number"].as_u64())
                .expect("terminal sequence number");
            upstream_events
                .last_mut()
                .expect("Responses stream terminal fixture")
                .data["sequence_number"] = json!(terminal_sequence + 1);
            upstream_events.insert(
                upstream_events.len() - 1,
                GoldenEvent {
                    event: Some("response.usage".to_string()),
                    data: json!({
                        "type": "response.usage",
                        "sequence_number": terminal_sequence,
                        "usage": {
                            "input_tokens": 1,
                            "output_tokens": 1,
                            "total_tokens": 2,
                            "input_tokens_details": {"cached_tokens": 0},
                            "output_tokens_details": {"reasoning_tokens": 0}
                        }
                    }),
                },
            );
            let transform_context = cyder_transform::TransformContext::new(Arc::new(
                cyder_domain::id::IdGenerator::new(0),
            ));
            let mut preflight = StreamTransformer::new(
                &transform_context,
                UpstreamProtocol::Responses,
                fixture.protocol,
            );
            for event in &upstream_events {
                preflight
                    .transform_event_with_observation(SseEvent {
                        event: event.event.clone(),
                        data: event_data_text(&event.data),
                        ..Default::default()
                    })
                    .unwrap_or_else(|failure| {
                        panic!(
                            "{name}: fixture event {:?} failed: {failure:?}",
                            event.event
                        )
                    });
            }
            let case_name = format!(
                "responses-stream-{name}-{}",
                if incomplete {
                    "incomplete"
                } else {
                    "completed"
                }
            );
            let runtime_name = case_name.clone();
            run_case(&runtime_name, move |context| async move {
                let dropped = Arc::new(DropSignal::default());
                let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                    content_encoding: None,
                    chunks: vec![events_to_sse_bytes(&upstream_events)],
                    hang_after_chunks: true,
                    dropped: Some(Arc::clone(&dropped)),
                })
                .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

                let response = router
                    .send(&fixture, true, &fixture.stream.downstream_request)
                    .await;

                assert_eq!(response.status(), StatusCode::OK, "{case_name}");
                let body = timeout(
                    WAIT_TIMEOUT,
                    axum::body::to_bytes(response.into_body(), usize::MAX),
                )
                .await
                .expect("typed terminal should close the downstream body")
                .expect("successful Responses stream should remain readable");
                let downstream_events = parse_downstream_events(fixture.protocol, &body);
                let terminal_count = downstream_events
                    .iter()
                    .filter(|event| match fixture.protocol {
                        DownstreamProtocol::Openai => event.data == json!("[DONE]"),
                        DownstreamProtocol::Responses => {
                            event.data["type"]
                                == json!(if incomplete {
                                    "response.incomplete"
                                } else {
                                    "response.completed"
                                })
                        }
                        DownstreamProtocol::Anthropic => {
                            event.event.as_deref() == Some("message_stop")
                        }
                        DownstreamProtocol::Gemini => event.data["candidates"][0]["finishReason"]
                            .as_str()
                            .is_some(),
                    })
                    .count();
                assert_eq!(
                    terminal_count,
                    1,
                    "{case_name}: one body terminal; events={downstream_events:?}; body={}",
                    String::from_utf8_lossy(&body)
                );
                dropped.wait().await;

                let log = router.wait_for_record(RequestRecordStatus::Success).await;
                let usage_fact =
                    cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                        &router.app_state.database(),
                        log.internal_record_id(),
                    )
                    .await
                    .expect("Responses completed/incomplete stream UsageFact should load")
                    .expect("a typed Responses terminal must retain one UsageFact");
                assert_eq!(
                    usage_fact.meters().get(UsageMeter::TokenUncachedInput),
                    UsageValue::known(8, UsageEvidenceSource::DerivedExact).unwrap(),
                    "{case_name}",
                );
                assert_eq!(
                    usage_fact.meters().get(UsageMeter::TokenOutput),
                    UsageValue::known(7, UsageEvidenceSource::ProviderReported).unwrap(),
                    "{case_name}",
                );
                assert_eq!(
                    usage_fact.finality(),
                    cyder_domain::usage::UsageFinality::Final
                );
                assert_complete_stream_response_artifacts(
                    &router.app_state,
                    &log.request_id,
                    &events_to_sse_bytes(&upstream_events),
                    &body,
                )
                .await;
                router.wait_for_api_key_lease_release().await;
                assert_eq!(router.request_records().await.len(), 1, "{case_name}");
                assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn responses_stream_failed_and_error_events_emit_one_terminal_for_all_downstreams() {
    let target = responses_target_golden();
    for (name, fixture) in responses_target_fixtures() {
        for independent_error in [false, true] {
            let fixture = fixture.clone();
            let usage_event = GoldenEvent {
                event: Some("response.usage".to_string()),
                data: json!({
                    "type": "response.usage",
                    "sequence_number": 1,
                    "usage": {
                        "input_tokens": 11,
                        "output_tokens": 7,
                        "total_tokens": 18,
                        "input_tokens_details": {"cached_tokens": 3},
                        "output_tokens_details": {"reasoning_tokens": 2}
                    }
                }),
            };
            let upstream_events = if independent_error {
                let mut error_event = target.error.error_event.clone();
                error_event.data["sequence_number"] = json!(2);
                vec![target.stream_events[0].clone(), usage_event, error_event]
            } else {
                let mut failed_response = target.error.failed_response.clone();
                failed_response["id"] = json!("resp_baseline");
                vec![
                    target.stream_events[0].clone(),
                    usage_event,
                    GoldenEvent {
                        event: Some("response.failed".to_string()),
                        data: json!({
                            "type": "response.failed",
                            "sequence_number": 2,
                            "response": failed_response,
                        }),
                    },
                ]
            };
            let case_name = format!(
                "responses-stream-{name}-{}",
                if independent_error { "error" } else { "failed" }
            );
            let runtime_name = case_name.clone();
            run_case(&runtime_name, move |context| async move {
                let dropped = Arc::new(DropSignal::default());
                let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                    content_encoding: None,
                    chunks: vec![events_to_sse_bytes(&upstream_events)],
                    hang_after_chunks: true,
                    dropped: Some(Arc::clone(&dropped)),
                })
                .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

                let response = router
                    .send(&fixture, true, &fixture.stream.downstream_request)
                    .await;

                assert_eq!(response.status(), StatusCode::OK, "{case_name}");
                let request_id = assert_downstream_request_identity(&response);
                let body = timeout(
                    WAIT_TIMEOUT,
                    axum::body::to_bytes(response.into_body(), usize::MAX),
                )
                .await
                .expect("failed Responses terminal should close the downstream body")
                .expect("native failure terminal should close normally");
                let downstream_events = parse_downstream_events(fixture.protocol, &body);
                if fixture.protocol == DownstreamProtocol::Responses {
                    let expected_type = if independent_error {
                        "error"
                    } else {
                        "response.failed"
                    };
                    assert_eq!(
                        downstream_events
                            .iter()
                            .filter(|event| event.data["type"] == expected_type)
                            .count(),
                        1,
                        "{case_name}: same-wire source terminal must be preserved once"
                    );
                    assert!(
                        downstream_events
                            .iter()
                            .all(|event| event.data["type"] != "response.error"),
                        "{case_name}: no second gateway terminal"
                    );
                } else {
                    let terminal = downstream_events
                        .last()
                        .expect("cross-wire application failure terminal");
                    assert_native_fatal_stream_event(fixture.protocol, terminal, &request_id);
                    let terminal_count = downstream_events
                        .iter()
                        .filter(|event| match fixture.protocol {
                            DownstreamProtocol::Openai => event.data.get("error").is_some(),
                            DownstreamProtocol::Anthropic => {
                                event.event.as_deref() == Some("error")
                            }
                            DownstreamProtocol::Gemini => event.data.get("error").is_some(),
                            DownstreamProtocol::Responses => unreachable!(),
                        })
                        .count();
                    assert_eq!(terminal_count, 1, "{case_name}: one body terminal");
                }
                dropped.wait().await;

                let log = router.wait_for_record(RequestRecordStatus::Error).await;
                assert_eq!(
                    log.error_code.as_deref(),
                    Some("upstream_response_error"),
                    "{case_name}"
                );
                let usage_fact =
                    cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                        &router.app_state.database(),
                        log.internal_record_id(),
                    )
                    .await
                    .expect("failed Responses stream UsageFact should load")
                    .expect("a failed terminal must preserve its prior final Usage snapshot");
                assert_eq!(
                    usage_fact.meters().get(UsageMeter::TokenUncachedInput),
                    UsageValue::known(8, UsageEvidenceSource::DerivedExact).unwrap(),
                    "{case_name}",
                );
                assert_eq!(
                    usage_fact.meters().get(UsageMeter::TokenCacheRead),
                    UsageValue::known(3, UsageEvidenceSource::ProviderReported).unwrap(),
                    "{case_name}",
                );
                assert_eq!(
                    usage_fact.meters().get(UsageMeter::TokenOutput),
                    UsageValue::known(7, UsageEvidenceSource::ProviderReported).unwrap(),
                    "{case_name}",
                );
                assert_eq!(
                    usage_fact.finality(),
                    cyder_domain::usage::UsageFinality::Final
                );
                assert_complete_stream_response_artifacts(
                    &router.app_state,
                    &request_id,
                    &events_to_sse_bytes(&upstream_events),
                    &body,
                )
                .await;
                router.wait_for_api_key_lease_release().await;
                router
                    .assert_api_key_known_token_lower_bound(&case_name, 18)
                    .await;
                assert_eq!(router.request_records().await.len(), 1, "{case_name}");
                assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn responses_stream_eof_without_terminal_fails_closed_for_all_downstreams() {
    let target = responses_target_golden();
    for (name, fixture) in responses_target_fixtures() {
        let upstream_events = vec![
            target.stream_events[0].clone(),
            GoldenEvent {
                event: Some("response.usage".to_string()),
                data: json!({
                    "type": "response.usage",
                    "sequence_number": 1,
                    "usage": {
                        "input_tokens": 11,
                        "output_tokens": 7,
                        "total_tokens": 18
                    }
                }),
            },
        ];
        let case_name = format!("responses-stream-{name}-missing-terminal");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: upstream_events,
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = timeout(
                WAIT_TIMEOUT,
                axum::body::to_bytes(response.into_body(), usize::MAX),
            )
            .await
            .expect("missing terminal EOF should fail before deadline")
            .expect("typed EOF failure should use one native terminal event");
            let downstream_events = parse_downstream_events(fixture.protocol, &body);
            let terminal = downstream_events
                .last()
                .expect("EOF failure terminal event");
            assert_native_fatal_stream_event(fixture.protocol, terminal, &request_id);
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{case_name}"
            );
            let usage_fact =
                cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    log.internal_record_id(),
                )
                .await
                .expect("Responses abnormal EOF UsageFact should load")
                .expect("an interrupted dispatched stream must retain observed Usage");
            assert_eq!(
                usage_fact.finality(),
                cyder_domain::usage::UsageFinality::NonFinal
            );
            assert_eq!(
                usage_fact.meters().get(UsageMeter::TokenOutput),
                UsageValue::known(7, UsageEvidenceSource::ProviderReported).unwrap(),
                "{case_name}",
            );
            router.wait_for_api_key_lease_release().await;
            router
                .assert_api_key_known_token_lower_bound(&case_name, 7)
                .await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_stream_client_cancellation_closes_upstream_once_for_all_downstreams() {
    let target = responses_target_golden();
    for (name, fixture) in responses_target_fixtures() {
        let mut first_events = target.stream_events[..3].to_vec();
        first_events[1].data["sequence_number"] = json!(2);
        first_events[2].data["sequence_number"] = json!(3);
        first_events.insert(
            1,
            GoldenEvent {
                event: Some("response.usage".to_string()),
                data: json!({
                    "type": "response.usage",
                    "sequence_number": 1,
                    "usage": {
                        "input_tokens": 11,
                        "output_tokens": 7,
                        "total_tokens": 18
                    }
                }),
            },
        );
        let case_name = format!("responses-stream-{name}-cancelled");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                content_encoding: None,
                chunks: vec![events_to_sse_bytes(&first_events)],
                hang_after_chunks: true,
                dropped: Some(Arc::clone(&dropped)),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let mut body = response.into_body().into_data_stream();
            loop {
                let frame = timeout(WAIT_TIMEOUT, body.next())
                    .await
                    .expect("transformed frame deadline")
                    .expect("transformed frame")
                    .expect("transformed frame should be readable");
                if String::from_utf8_lossy(&frame).contains("baseline ") {
                    break;
                }
            }
            drop(body);
            dropped.wait().await;
            let log = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("client_cancelled_error"),
                "{case_name}"
            );
            let usage_fact =
                cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    log.internal_record_id(),
                )
                .await
                .expect("cancelled Responses stream UsageFact should load")
                .expect("a cancelled dispatched stream must retain observed Usage");
            assert_eq!(
                usage_fact.finality(),
                cyder_domain::usage::UsageFinality::NonFinal
            );
            assert_eq!(
                usage_fact.meters().get(UsageMeter::TokenOutput),
                UsageValue::known(7, UsageEvidenceSource::ProviderReported).unwrap(),
                "{case_name}",
            );
            router.wait_for_api_key_lease_release().await;
            router
                .assert_api_key_known_token_lower_bound(&case_name, 7)
                .await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_target_success_body_limits_fail_for_all_downstreams() {
    const LIMIT: usize = 1_048_576;

    for (name, fixture) in responses_target_fixtures() {
        for compressed in [false, true] {
            let fixture = fixture.clone();
            let case_name = format!(
                "responses-target-{name}-{}-body-limit",
                if compressed { "decoded" } else { "raw" }
            );
            let runtime_name = case_name.clone();
            run_case(&runtime_name, move |context| async move {
                let (content_encoding, body) = if compressed {
                    let decoded =
                        serde_json::to_vec(&json_body_with_exact_serialized_size(LIMIT + 1))
                            .expect("decoded body-limit fixture should serialize");
                    let encoded = gzip_bytes(&decoded);
                    assert!(encoded.len() < LIMIT, "{case_name}: isolate decoded limit");
                    (Some("gzip".to_string()), encoded)
                } else {
                    (None, vec![b'x'; LIMIT + 1])
                };
                let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                    status: StatusCode::OK,
                    content_type: Some("application/json".to_string()),
                    content_encoding,
                    body,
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

                assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{case_name}");
                let request_id = assert_downstream_request_identity(&response);
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("Responses target body-limit envelope should read");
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
                assert_eq!(log.upstream_http_status, Some(200), "{case_name}");
                assert_eq!(
                    log.error_code.as_deref(),
                    Some("upstream_response_error"),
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
fn responses_target_precommit_client_cancellation_returns_499_and_releases_once() {
    for (name, fixture) in responses_target_fixtures() {
        let case_name = format!("responses-target-{name}-precommit-cancel");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::HangingBody {
                content_type: "application/json".to_string(),
                first_chunk: br#"{"#.to_vec(),
                dropped: Arc::clone(&dropped),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let cancellation = ProxyCancellationContext::new();
            let cancellation_trigger = cancellation.clone();
            let captured_requests = Arc::clone(&upstream.captured);
            let cancel_task = tokio::spawn(async move {
                let deadline = Instant::now() + WAIT_TIMEOUT;
                loop {
                    if !captured_requests.lock().await.is_empty() {
                        cancellation_trigger.cancel_now("Responses client disconnected");
                        return;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "Responses request should reach upstream before cancellation"
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            });

            let response = timeout(
                WAIT_TIMEOUT,
                router.send_with_cancellation(
                    &fixture,
                    false,
                    &fixture.request.downstream,
                    cancellation,
                ),
            )
            .await
            .expect("cancelled Responses target request should finish");
            cancel_task
                .await
                .expect("Responses cancellation trigger should join");

            assert_eq!(response.status().as_u16(), 499, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("cancellation envelope should read");
            dropped.wait().await;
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
            let log = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            assert_eq!(log.status, RequestRecordStatus::Cancelled, "{case_name}");
            assert_eq!(
                log.error_code.as_deref(),
                Some("client_cancelled_error"),
                "{case_name}"
            );
            assert!(
                matches!(log.upstream_http_status, None | Some(200)),
                "{case_name}: cancellation may win before or after authentic upstream headers"
            );
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_same_wire_sse_preserves_event_name_data_and_order_while_replacing_usage() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("Responses target fixture");
    run_case(
        "responses-same-wire-sse-extension",
        move |context| async move {
            let expected = vec![
            SseEvent {
                event: Some("response.created".to_string()),
                data: "{ \"type\" : \"response.created\", \"sequence_number\" : 0, \"response\" : {\"id\":\"resp_extension\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"baseline-upstream-model\",\"output\":[],\"vendor\":true}, \"vendor_top\" : true }".to_string(),
                ..Default::default()
            },
            SseEvent {
                event: Some("response.vendor.extension".to_string()),
                data: "{ \"type\" : \"response.vendor.extension\", \"sequence_number\" : 1, \"private\" : {\"opaque\":true} }".to_string(),
                ..Default::default()
            },
            SseEvent {
                event: Some("response.usage".to_string()),
                data: "{ \"type\" : \"response.usage\", \"sequence_number\" : 2, \"usage\" : {\"input_tokens\":1,\"output_tokens\":1,\"total_tokens\":2} }".to_string(),
                ..Default::default()
            },
            SseEvent {
                event: Some("response.completed".to_string()),
                data: "{ \"type\" : \"response.completed\", \"sequence_number\" : 3, \"response\" : {\"id\":\"resp_extension\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"baseline-upstream-model\",\"output\":[],\"usage\":{\"input_tokens\":11,\"output_tokens\":7,\"total_tokens\":18,\"input_tokens_details\":{\"cached_tokens\":3},\"output_tokens_details\":{\"reasoning_tokens\":2}},\"metadata\":{\"future_vendor_field\":true},\"vendor\":true}, \"vendor_top\" : true }".to_string(),
                ..Default::default()
            },
        ];
            let upstream_events = expected
                .iter()
                .map(|event| GoldenEvent {
                    event: event.event.clone(),
                    data: Value::String(event.data.clone()),
                })
                .collect::<Vec<_>>();
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                content_encoding: None,
                chunks: vec![events_to_sse_bytes(&upstream_events)],
                hang_after_chunks: true,
                dropped: Some(Arc::clone(&dropped)),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let body = timeout(
                WAIT_TIMEOUT,
                axum::body::to_bytes(response.into_body(), usize::MAX),
            )
            .await
            .expect("typed same-wire terminal should close Body")
            .expect("same-wire SSE body should remain readable");
            assert_eq!(parse_downstream_sse_events(&body), expected);
            dropped.wait().await;
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}
