use super::*;

#[test]
fn saturated_artifact_admission_does_not_delay_stream_cancellation_or_lease_release() {
    for (name, fixture) in fixtures() {
        run_case(
            &format!("saturated-artifact-cancel-{name}"),
            move |context| async move {
                let dropped = Arc::new(DropSignal::default());
                let gate = Arc::new(UpstreamReplyGate::default());
                let upstream = TestUpstream::spawn(ScriptedReply::GatedHangingSse {
                    first_event: fixture.cancellation.first_upstream_event.clone(),
                    gate: Arc::clone(&gate),
                    dropped: Arc::clone(&dropped),
                })
                .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                let response = router
                    .send(&fixture, true, &fixture.cancellation.downstream_request)
                    .await;
                assert_eq!(response.status(), StatusCode::OK);
                let request_id = assert_downstream_request_identity(&response);
                let mut body = response.into_body().into_data_stream();
                let first = timeout(WAIT_TIMEOUT, body.next())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                assert!(!first.is_empty());
                let capacity = router
                    .app_state
                    .artifact_writer()
                    .hold_queue_capacity_for_test()
                    .await;
                gate.release();
                // Drive the next event into admission with every item permit held.
                while let Ok(frame) = timeout(Duration::from_millis(50), body.next()).await {
                    assert!(!frame.expect("stream must remain open").unwrap().is_empty());
                }
                drop(body);
                dropped.wait().await;
                router.wait_for_api_key_lease_release().await;
                // Persistence still owns the accepted prefix until capacity returns.
                drop(capacity);
                let record = router.wait_for_record(RequestRecordStatus::Cancelled).await;
                assert_eq!(record.request_id, request_id);
                assert_stream_response_facts_with_registered_response_artifacts(
                    &router.app_state,
                    &request_id,
                    200,
                    ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
                    ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
                )
                .await;
                assert_artifact_runtime_released(&router.app_state, &request_id).await;
                upstream.shutdown().await;
            },
        );
    }
}

#[test]
fn r98_three_client_cancel_cycles_per_public_protocol_release_all_owners() {
    for (name, fixture) in fixtures() {
        for cycle in 0..3 {
            let fixture = fixture.clone();
            let case_name = format!("r98-{name}-client-cancel-cycle-{cycle}");
            let runtime_name = case_name.clone();
            run_case(&case_name, move |context| async move {
                let dropped = Arc::new(DropSignal::default());
                let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
                    first_event: fixture.cancellation.first_upstream_event.clone(),
                    dropped: Arc::clone(&dropped),
                })
                .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                let response = router
                    .send(&fixture, true, &fixture.cancellation.downstream_request)
                    .await;
                assert_eq!(response.status(), StatusCode::OK, "{runtime_name}");
                let request_id = assert_downstream_request_identity(&response);
                let mut body = response.into_body().into_data_stream();
                let first = timeout(WAIT_TIMEOUT, body.next())
                    .await
                    .expect("first cancellation frame deadline")
                    .expect("first cancellation frame")
                    .expect("first cancellation frame should be readable");
                assert!(!first.is_empty(), "{runtime_name}");
                drop(body);
                dropped.wait().await;

                let record = router.wait_for_record(RequestRecordStatus::Cancelled).await;
                assert_eq!(record.request_id, request_id, "{runtime_name}");
                assert_eq!(
                    record.error_code.as_deref(),
                    Some("client_cancelled_error"),
                    "{runtime_name}"
                );
                assert_stream_failure_retains_usage_fact(&router, &record, &runtime_name).await;
                assert_stream_response_facts_with_registered_response_artifacts(
                    &router.app_state,
                    &request_id,
                    200,
                    ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
                    ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
                )
                .await;
                router.wait_for_api_key_lease_release().await;
                assert_eq!(router.request_records().await.len(), 1, "{runtime_name}");
                assert_eq!(upstream.requests().await.len(), 1, "{runtime_name}");
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn r3_19_count_tokens_http_error_and_cancellation_are_single_call_and_release_resources() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .map(|(_, fixture)| fixture)
        .expect("Gemini fixture");
    let error_fixture = fixture.clone();
    run_case("r3-19-count-tokens-http-error", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Raw {
            status: StatusCode::TOO_MANY_REQUESTS,
            content_type: Some("application/json".to_string()),
            content_encoding: None,
            body: br#"{"error":{"message":"rate limited"}}"#.to_vec(),
        })
        .await;
        let router = RouterFixture::new(context, &error_fixture, &upstream.base_url).await;
        let uri = format!(
            "/gemini/v1/models/{}:countTokens?key={}",
            router.requested_model(),
            router.downstream_key
        );

        let response = router
            .send_raw_post(
                uri,
                json!({"contents": [{"parts": [{"text": "count"}]}]}),
                DownstreamAuth::Bearer,
            )
            .await;

        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("CountTokens HTTP error should read");
        assert_eq!(upstream.requests().await.len(), 1);
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(log.upstream_http_status, Some(429));
        router.wait_for_api_key_lease_release().await;
        router
            .assert_no_api_key_usage_charge("CountTokens HTTP error")
            .await;
        upstream.shutdown().await;
    });

    run_case(
        "r3-19-count-tokens-cancellation",
        move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::HangingBody {
                content_type: "application/json".to_string(),
                first_chunk: br#"{"totalTokens":"#.to_vec(),
                dropped: Arc::clone(&dropped),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let cancellation = ProxyCancellationContext::new();
            let cancellation_trigger = cancellation.clone();
            let captured = Arc::clone(&upstream.captured);
            let cancel_task = tokio::spawn(async move {
                let deadline = Instant::now() + WAIT_TIMEOUT;
                loop {
                    if !captured.lock().await.is_empty() {
                        cancellation_trigger.cancel_now("CountTokens client disconnected");
                        return;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "CountTokens should reach upstream"
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            });
            let uri = format!(
                "/gemini/v1beta/models/{}:countTokens?key={}",
                router.requested_model(),
                router.downstream_key
            );

            let response = timeout(
                WAIT_TIMEOUT,
                router.send_raw_post_with_cancellation(
                    uri,
                    json!({"contents": [{"parts": [{"text": "count"}]}]}),
                    DownstreamAuth::Bearer,
                    cancellation,
                ),
            )
            .await
            .expect("cancelled CountTokens request should finish");
            cancel_task.await.expect("cancellation trigger should join");

            assert_eq!(response.status().as_u16(), 499);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("CountTokens cancellation response should read");
            dropped.wait().await;
            assert_eq!(upstream.requests().await.len(), 1);
            let log = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            assert_eq!(log.error_code.as_deref(), Some("client_cancelled_error"));
            assert!(matches!(log.upstream_http_status, None | Some(200)));
            assert_eq!(log.actual_response_mode, ActualResponseMode::NonStreaming);
            assert_eq!(log.downstream_http_status, Some(499));
            router.wait_for_api_key_lease_release().await;
            router
                .assert_no_api_key_usage_charge("CountTokens cancellation")
                .await;
            assert_eq!(router.request_records().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}

#[test]
fn embeddings_cancellation_closes_the_upstream_and_logs_one_terminal_request() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("embeddings-cancellation", move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingBody {
            content_type: "application/json".to_string(),
            first_chunk: br#"{"object":"list","data":["#.to_vec(),
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new_with_model_kind(
            context,
            &fixture,
            &upstream.base_url,
            ModelKind::Embedding,
        )
        .await;
        let cancellation = ProxyCancellationContext::new();
        let cancellation_trigger = cancellation.clone();
        let captured = Arc::clone(&upstream.captured);
        let cancel_task = tokio::spawn(async move {
            let deadline = Instant::now() + WAIT_TIMEOUT;
            loop {
                if !captured.lock().await.is_empty() {
                    cancellation_trigger.cancel_now("embedding client disconnected");
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "embeddings request should reach upstream before cancellation"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });

        let response = timeout(
            WAIT_TIMEOUT,
            router.send_raw_post_with_cancellation(
                "/openai/v1/embeddings".to_string(),
                json!({"model": router.requested_model(), "input": "hello"}),
                DownstreamAuth::Bearer,
                cancellation,
            ),
        )
        .await
        .expect("cancelled embeddings request should finish");
        cancel_task
            .await
            .expect("embeddings cancellation trigger should join");

        assert_eq!(response.status().as_u16(), 499);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("cancellation response should be readable");
        dropped.wait().await;
        assert_eq!(upstream.requests().await.len(), 1);
        let log = router.wait_for_record(RequestRecordStatus::Cancelled).await;
        assert_eq!(log.error_code.as_deref(), Some("client_cancelled_error"));
        assert!(matches!(log.upstream_http_status, None | Some(200)));
        assert_eq!(log.actual_response_mode, ActualResponseMode::NonStreaming);
        assert_eq!(log.downstream_http_status, Some(499));
        let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            log.internal_record_id(),
        )
        .await
        .expect("cancelled Embedding UsageFact should load")
        .expect("a dispatched cancelled Embedding call must retain one UsageFact");
        assert_eq!(fact.finality(), UsageFinality::NonFinal);
        assert_eq!(
            fact.completeness(),
            cyder_domain::usage::UsageCompleteness::Partial
        );
        assert_artifact_runtime_released(&router.app_state, &log.request_id).await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn compatible_rerank_cancellation_closes_the_upstream_and_releases_resources() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("rerank-cancellation", move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingBody {
            content_type: "application/vnd.rerank+json".to_string(),
            first_chunk: br#"{"results":["#.to_vec(),
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new_with_model_kind(
            context,
            &fixture,
            &upstream.base_url,
            ModelKind::Rerank,
        )
        .await;
        router
            .replace_default_openai_profile_in_place(
                &upstream.base_url,
                UpstreamProfileType::OpenaiCompatible,
            )
            .await;
        router
            .update_source_operation(UpdateUpstreamSourceData {
                rerank_enabled: Some(true),
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            })
            .await;
        let cancellation = ProxyCancellationContext::new();
        let cancellation_trigger = cancellation.clone();
        let captured = Arc::clone(&upstream.captured);
        let cancel_task = tokio::spawn(async move {
            let deadline = Instant::now() + WAIT_TIMEOUT;
            loop {
                if !captured.lock().await.is_empty() {
                    cancellation_trigger.cancel_now("rerank client disconnected");
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "rerank request should reach upstream before cancellation"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });

        let response = timeout(
            WAIT_TIMEOUT,
            router.send_raw_post_with_cancellation(
                "/openai/v1/rerank".to_string(),
                json!({
                    "model": router.requested_model(),
                    "query": "hello",
                    "documents": ["world"]
                }),
                DownstreamAuth::Bearer,
                cancellation,
            ),
        )
        .await
        .expect("cancelled rerank request should finish");
        cancel_task
            .await
            .expect("rerank cancellation trigger should join");

        assert_eq!(response.status().as_u16(), 499);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("rerank cancellation response should be readable");
        dropped.wait().await;
        assert_eq!(upstream.requests().await.len(), 1);
        let log = router.wait_for_record(RequestRecordStatus::Cancelled).await;
        assert_eq!(log.error_code.as_deref(), Some("client_cancelled_error"));
        let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            log.internal_record_id(),
        )
        .await
        .expect("cancelled Rerank UsageFact should load")
        .expect("a dispatched cancelled Rerank call must retain one UsageFact");
        assert_eq!(fact.finality(), UsageFinality::NonFinal);
        assert_eq!(
            fact.completeness(),
            cyder_domain::usage::UsageCompleteness::Partial
        );
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn terminal_observed_before_client_disconnect_keeps_fact_final_for_each_wire() {
    let openai_fixture = openai_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .map(|(_, fixture)| fixture)
        .expect("OpenAI target fixture");
    let responses_fixture = responses_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Responses)
        .map(|(_, fixture)| fixture)
        .expect("Responses target fixture");
    let anthropic_fixture = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Anthropic)
        .map(|(_, fixture)| fixture)
        .expect("Anthropic target fixture");
    let gemini_fixture = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Gemini)
        .map(|(_, fixture)| fixture)
        .expect("Gemini target fixture");
    let cases = [
        (
            "openai",
            openai_fixture,
            GoldenEvent {
                event: None,
                data: Value::String("[DONE]".to_string()),
            },
            UpstreamOutcome::Succeeded,
            RequestRecordStatus::Success,
        ),
        (
            "responses",
            responses_fixture,
            responses_target_golden().error.error_event,
            UpstreamOutcome::Failed,
            RequestRecordStatus::Error,
        ),
        (
            "anthropic",
            anthropic_fixture,
            anthropic_target_golden().error.stream_error_event,
            UpstreamOutcome::Failed,
            RequestRecordStatus::Error,
        ),
        (
            "gemini",
            gemini_fixture,
            GoldenEvent {
                event: None,
                data: json!({"error":{"code":500,"message":"terminal before disconnect"}}),
            },
            UpstreamOutcome::Failed,
            RequestRecordStatus::Error,
        ),
    ];

    for (wire, fixture, terminal_event, expected_outcome, expected_status) in cases {
        let case_name = format!("{wire}-terminal-before-client-disconnect");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
                first_event: terminal_event,
                dropped: Arc::clone(&dropped),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let mut body = response.into_body().into_data_stream();
            let terminal = timeout(WAIT_TIMEOUT, body.next())
                .await
                .expect("source terminal should reach the downstream before its disconnect")
                .expect("source terminal should yield one downstream frame")
                .expect("source terminal should be readable");
            assert!(!terminal.is_empty(), "{case_name}");
            // Disconnect without polling EOF. A delivered terminal owns Fact
            // finality and must not be reclassified as an interrupted stream.
            drop(body);
            dropped.wait().await;

            let log = router.wait_for_record(expected_status).await;
            assert_eq!(log.request_id, request_id, "{case_name}");
            assert_eq!(log.upstream_outcome, expected_outcome, "{case_name}");
            let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                log.internal_record_id(),
            )
            .await
            .expect("terminal-disconnect UsageFact should load")
            .expect("a dispatched terminal stream must retain one UsageFact");
            assert_eq!(fact.finality(), UsageFinality::Final, "{case_name}");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_regression_client_cancellation_closes_upstream_and_logs_cancelled() {
    for (name, fixture) in generation_evidence_fixtures() {
        run_case(name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
                first_event: fixture.cancellation.first_upstream_event.clone(),
                dropped: Arc::clone(&dropped),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let persisted_sink = router.install_recording_persisted_sink();
            let response = router
                .send(&fixture, true, &fixture.cancellation.downstream_request)
                .await;
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "{name}: cancellation stream status"
            );
            let request_id = assert_downstream_request_identity(&response);
            let mut body = response.into_body().into_data_stream();
            let first = timeout(WAIT_TIMEOUT, body.next())
                .await
                .expect("first downstream frame deadline")
                .expect("first downstream frame")
                .expect("first downstream frame should be readable");
            assert!(!first.is_empty(), "{name}: first downstream frame");
            drop(body);
            dropped.wait().await;
            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &fixture,
                &captured,
                &fixture.cancellation.upstream_path,
                fixture.cancellation.upstream_query.as_deref(),
                &fixture.cancellation.upstream_request,
                &router.requested_model(),
                &request_id,
            );
            let log = router
                .wait_for_record(fixture.cancellation.expected_status.clone())
                .await;
            assert_eq!(
                log.request_id, request_id,
                "{name}: cancelled stream response and persisted canonical request id"
            );
            assert_request_record_common(&router, &fixture, &log);
            assert_request_record_timing_order(&log);
            assert_eq!(log.status, RequestRecordStatus::Cancelled);
            assert_eq!(log.error_code.as_deref(), Some("client_cancelled_error"));
            assert_eq!(
                log.error_summary.as_deref(),
                Some("The client cancelled the request."),
                "{name}: cancelled stream must persist the bounded public summary"
            );
            assert_stream_failure_retains_usage_fact(&router, &log, name).await;
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("cancelled stream diagnostics should query");
            assert!(
                diagnostics
                    .transform_segments
                    .iter()
                    .all(|segment| segment.segment != "NON_STREAM_RESPONSE"),
                "{name}"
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
                    "{name}: cancellation must not infer unformed same-wire issues"
                );
            } else {
                assert_eq!(
                    stream_segments.len(),
                    1,
                    "{name}: cancellation should retain facts formed before drop"
                );
            }
            router.wait_for_api_key_lease_release().await;
            router.assert_no_api_key_usage_charge(name).await;
            assert_eq!(
                router.request_records().await.len(),
                1,
                "{name}: cancelled stream must persist exactly one terminal RequestRecord"
            );
            assert_single_persisted_terminal_fact(
                &persisted_sink,
                ExecutionStage::DownstreamSend,
                ResponseVisibility::BodyStarted,
            )
            .await;
            assert_eq!(captured.len(), 1, "{name}: cancellation must not retry");
            upstream.shutdown().await;
        });
    }
}
