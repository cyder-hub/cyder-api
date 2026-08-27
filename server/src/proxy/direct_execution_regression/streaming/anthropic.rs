use super::*;

#[test]
fn openai_to_anthropic_structured_tools_thinking_stream_is_verified() {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Anthropic target fixture");
    run_case(
        "openai-anthropic-structured-stream-combination",
        move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: anthropic_reasoning_stream_events(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let mut request = anthropic_structured_downstream_request(
                DownstreamProtocol::Openai,
                &router.requested_model(),
            );
            request["stream"] = json!(true);

            let response = router.send(&fixture, true, &request).await;

            assert_eq!(response.status(), StatusCode::OK);
            let body = timeout(
                WAIT_TIMEOUT,
                axum::body::to_bytes(response.into_body(), usize::MAX),
            )
            .await
            .expect("structured stream should terminate")
            .expect("structured stream should read");
            assert!(String::from_utf8_lossy(&body).contains("public answer"));
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1);
            let target: Value =
                serde_json::from_slice(&captured[0].body).expect("structured stream target JSON");
            assert_eq!(target["stream"], true);
            assert_eq!(target["tools"][0]["name"], "lookup");
            assert_eq!(target["thinking"], json!({"type":"adaptive"}));
            assert_eq!(target["output_config"]["effort"], "low");
            assert_eq!(target["output_config"]["format"]["type"], "json_schema");
            assert!(captured[0].headers.get("anthropic-beta").is_none());
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(log.stream_mode, RequestStreamMode::Streaming);
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}

#[test]
fn anthropic_stream_message_stop_closes_hanging_upstream_for_all_downstreams() {
    for (name, fixture) in anthropic_target_fixtures() {
        let case_name = format!("anthropic-stream-success-terminal-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                content_encoding: None,
                chunks: vec![events_to_sse_bytes(&fixture.stream.upstream_events)],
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
            .expect("message_stop should close the downstream Body")
            .expect("successful Anthropic stream should remain readable");
            let events = parse_downstream_events(fixture.protocol, &body);
            assert_eq!(
                stream_text(fixture.protocol, &events),
                "baseline pong",
                "{case_name}"
            );
            dropped.wait().await;

            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &fixture,
                &captured,
                &fixture.stream.upstream_path,
                None,
                &fixture.stream.upstream_request,
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_request_record_common(&router, &fixture, &log);
            assert!(log.error_code.is_none(), "{case_name}");
            assert_complete_stream_response_artifacts(
                &router.app_state,
                &request_id,
                &events_to_sse_bytes(&fixture.stream.upstream_events),
                &body,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(captured.len(), 1, "{case_name}: no retry");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn anthropic_stream_error_is_raw_same_wire_and_one_native_terminal_cross_wire() {
    let stream_error_event = anthropic_target_golden().error.stream_error_event;
    for (name, fixture) in anthropic_target_fixtures() {
        let case_name = format!("anthropic-stream-error-{name}");
        let runtime_name = case_name.clone();
        let stream_error_event = stream_error_event.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: vec![stream_error_event.clone()],
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let persisted_sink = router.install_recording_persisted_sink();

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
            .expect("Anthropic error event should terminate the Body")
            .expect("protocol terminal errors should close normally");
            let events = parse_downstream_events(fixture.protocol, &body);
            assert_eq!(events.len(), 1, "{case_name}: exactly one terminal event");
            if fixture.protocol == DownstreamProtocol::Anthropic {
                assert_eq!(events[0], stream_error_event, "{case_name}: raw same-wire");
            } else {
                assert_native_fatal_stream_event(fixture.protocol, &events[0], &request_id);
                assert!(
                    !body
                        .windows("baseline stream failure".len())
                        .any(|window| window == b"baseline stream failure"),
                    "{case_name}: upstream payload must not cross Wire"
                );
            }

            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_request_record_common(&router, &fixture, &log);
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{case_name}"
            );
            assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
            assert_anthropic_usage_fact(
                &router,
                &log,
                [None, None, None, None],
                UsageFinality::Final,
                &case_name,
            )
            .await;
            assert_complete_stream_response_artifacts(
                &router.app_state,
                &request_id,
                &events_to_sse_bytes(std::slice::from_ref(&stream_error_event)),
                &body,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            router.assert_no_api_key_usage_charge(&case_name).await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            assert_eq!(persisted_sink.contexts.lock().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn anthropic_stream_eof_emits_one_native_error_and_preserves_partial_usage() {
    for (name, fixture) in anthropic_target_fixtures() {
        let case_name = format!("anthropic-stream-eof-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: vec![fixture.stream.upstream_events[0].clone()],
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
            .expect("Anthropic EOF should terminate the downstream Body")
            .expect("EOF transform error should use a native terminal event");
            let events = parse_downstream_events(fixture.protocol, &body);
            let terminal = events.last().expect("EOF native terminal event");
            assert_native_fatal_stream_event(fixture.protocol, terminal, &request_id);
            assert_eq!(
                events
                    .iter()
                    .filter(|event| match fixture.protocol {
                        DownstreamProtocol::Openai => {
                            event.data["error"]["code"] == "upstream_response_error"
                        }
                        DownstreamProtocol::Responses => {
                            event.data["type"] == "response.error"
                                && event.data["error"]["code"] == "upstream_response_error"
                        }
                        DownstreamProtocol::Anthropic => {
                            event.event.as_deref() == Some("error")
                                && event.data["error"]["code"] == "upstream_response_error"
                        }
                        DownstreamProtocol::Gemini => {
                            event.data["error"]["details"][0]["reason"] == "UPSTREAM_RESPONSE_ERROR"
                        }
                    })
                    .count(),
                1,
                "{case_name}: exactly one target error terminal"
            );

            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_request_record_common(&router, &fixture, &log);
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_response_error"),
                "{case_name}"
            );
            assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
            assert_anthropic_usage_fact(
                &router,
                &log,
                [Some(11), Some(2), Some(3), None],
                UsageFinality::NonFinal,
                &case_name,
            )
            .await;
            assert_complete_stream_response_artifacts(
                &router.app_state,
                &request_id,
                &events_to_sse_bytes(&[fixture.stream.upstream_events[0].clone()]),
                &body,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            router
                .assert_api_key_known_token_lower_bound(&case_name, 16)
                .await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn anthropic_stream_client_cancellation_logs_cancelled_and_releases_once_for_all_downstreams() {
    for (name, fixture) in anthropic_target_fixtures() {
        let case_name = format!("anthropic-stream-cancel-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream_prefix = fixture.stream.upstream_events[..4].to_vec();
            let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                content_encoding: None,
                chunks: vec![events_to_sse_bytes(&upstream_prefix)],
                hang_after_chunks: true,
                dropped: Some(Arc::clone(&dropped)),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let persisted_sink = router.install_recording_persisted_sink();

            let response = router
                .send(&fixture, true, &fixture.cancellation.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let mut body = response.into_body().into_data_stream();
            let first = timeout(WAIT_TIMEOUT, body.next())
                .await
                .expect("first transformed frame deadline")
                .expect("first transformed frame")
                .expect("first transformed frame should be readable");
            assert!(!first.is_empty(), "{case_name}");
            drop(body);
            dropped.wait().await;

            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &fixture,
                &captured,
                &fixture.cancellation.upstream_path,
                None,
                &fixture.cancellation.upstream_request,
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            assert_request_record_common(&router, &fixture, &log);
            assert_eq!(log.status, RequestRecordStatus::Cancelled, "{case_name}");
            assert_eq!(
                log.error_code.as_deref(),
                Some("client_cancelled_error"),
                "{case_name}"
            );
            assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
            assert_anthropic_usage_fact(
                &router,
                &log,
                [Some(11), Some(2), Some(3), None],
                UsageFinality::NonFinal,
                &case_name,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            router
                .assert_api_key_known_token_lower_bound(&case_name, 16)
                .await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(captured.len(), 1, "{case_name}: no retry");
            assert_single_persisted_terminal_fact(
                &persisted_sink,
                ExecutionStage::DownstreamSend,
                ResponseVisibility::BodyStarted,
            )
            .await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn anthropic_target_precommit_client_cancellation_returns_499_and_releases_once() {
    for (name, fixture) in anthropic_target_fixtures() {
        let case_name = format!("anthropic-target-precommit-cancel-{name}");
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
                        cancellation_trigger.cancel_now("Anthropic target client disconnected");
                        return;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "Anthropic target request should reach upstream before cancellation"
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
            .expect("cancelled Anthropic target request should finish");
            cancel_task
                .await
                .expect("Anthropic target cancellation trigger should join");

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
                None,
                &fixture.request.upstream,
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            assert_request_record_common(&router, &fixture, &log);
            assert_eq!(log.status, RequestRecordStatus::Cancelled, "{case_name}");
            assert_eq!(
                log.error_code.as_deref(),
                Some("client_cancelled_error"),
                "{case_name}"
            );
            assert_stream_failure_retains_usage_fact(&router, &log, &case_name).await;
            router.wait_for_api_key_lease_release().await;
            router.assert_no_api_key_usage_charge(&case_name).await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(captured.len(), 1, "{case_name}: no retry");
            upstream.shutdown().await;
        });
    }
}
