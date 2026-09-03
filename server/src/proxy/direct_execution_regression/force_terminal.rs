use super::*;
use crate::service::lifecycle::{CriticalTaskFault, ShutdownCause, TaskFailureCategory, TaskId};
use cyder_database::usage_fact::UsageFactRepository;

fn force_shutdown(router: &RouterFixture) {
    router
        .app_state
        .proxy_lifecycle()
        .begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        }));
}

async fn assert_post_dispatch_gateway_terminal(
    router: &RouterFixture,
    request_id: &str,
    expected_visibility: ResponseVisibility,
    expected_downstream_status: u16,
) -> RequestRecordRow {
    let record = router.wait_for_record(RequestRecordStatus::Cancelled).await;
    assert_eq!(record.request_id, request_id);
    assert_eq!(record.status, RequestRecordStatus::Cancelled);
    assert_eq!(record.error_code.as_deref(), Some("gateway_shutdown_error"));
    assert_eq!(record.upstream_outcome, UpstreamOutcome::Indeterminate);
    assert_eq!(record.visibility, expected_visibility);
    assert_eq!(
        record.downstream_http_status,
        Some(i32::from(expected_downstream_status))
    );
    assert!(record.upstream_request_sent_after_ms.is_some());
    let usage = UsageFactRepository::load_for_request_record(
        &router.app_state.database(),
        record.internal_record_id(),
    )
    .await
    .expect("gateway shutdown UsageFact should load")
    .expect("post-dispatch gateway shutdown must retain one UsageFact");
    assert_eq!(usage.finality(), UsageFinality::NonFinal);
    record
}

#[test]
fn non_stream_force_interrupts_body_read_and_settles_once() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(name, move |context| async move {
        let body_polled = Arc::new(BodyPollSignal::default());
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::ObservedHangingBody {
            content_type: "application/json".to_string(),
            first_chunk: br#"{"choices":["#.to_vec(),
            body_polled: Arc::clone(&body_polled),
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
        let credit_before = configure_metered_ready_router(&router).await;
        let cancellation = ProxyCancellationContext::new();
        let observed_timing = cancellation.timing();
        let task = tokio::spawn({
            let router = Arc::clone(&router);
            let fixture = fixture.clone();
            async move {
                router
                    .send_with_cancellation(
                        &fixture,
                        false,
                        &fixture.request.downstream,
                        cancellation,
                    )
                    .await
            }
        });

        body_polled.wait().await;
        timeout(WAIT_TIMEOUT, async {
            while observed_timing
                .snapshot()
                .upstream_first_raw_body_at
                .is_none()
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("non-stream gateway should observe the first upstream body chunk");
        force_shutdown(&router);

        let response = timeout(WAIT_TIMEOUT, task)
            .await
            .expect("forced non-stream request should finish")
            .expect("forced non-stream request should join");
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("gateway shutdown envelope should be readable");
        dropped.wait().await;
        let record = assert_post_dispatch_gateway_terminal(
            &router,
            &request_id,
            ResponseVisibility::NotVisible,
            StatusCode::SERVICE_UNAVAILABLE.as_u16(),
        )
        .await;
        assert!(record.upstream_response_headers_after_ms.is_some());
        assert!(record.upstream_first_body_chunk_after_ms.is_some());
        assert!(
            CostFactRepository::load(&router.app_state.database(), record.internal_record_id())
                .await
                .expect("forced non-stream CostFact should load")
                .is_some()
        );
        assert!(
            CreditAccountRepository::load_settlement_by_request(
                &router.app_state.database(),
                record.internal_record_id(),
            )
            .await
            .expect("forced non-stream settlement should load")
            .is_some()
        );
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(upstream.requests().await.len(), 1);
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn non_stream_dispatched_request_completes_during_external_grace() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(name, move |context| async move {
        let (upstream, gate) = TestUpstream::spawn_gated_json(
            StatusCode::OK,
            fixture.non_stream.upstream_response.clone(),
        )
        .await;
        let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
        let credit_before = configure_metered_ready_router(&router).await;
        let sink = router.install_recording_persisted_sink();
        let task = tokio::spawn({
            let router = Arc::clone(&router);
            let fixture = fixture.clone();
            async move {
                router
                    .send(&fixture, false, &fixture.request.downstream)
                    .await
            }
        });

        gate.wait_arrived().await;
        router
            .app_state
            .proxy_lifecycle()
            .begin_shutdown(ShutdownCause::ExternalSignal);
        gate.release();

        let response = task.await.expect("graceful non-stream request should join");
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("graceful non-stream body should complete");
        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(record.request_id, request_id);
        assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(record.visibility, ResponseVisibility::HeadersCommitted);
        assert_eq!(record.upstream_outcome, UpstreamOutcome::Succeeded);
        let usage = UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .expect("graceful non-stream UsageFact should load")
        .expect("successful dispatched request must retain UsageFact");
        assert_eq!(usage.finality(), UsageFinality::Final);
        assert!(
            CostFactRepository::load(&router.app_state.database(), record.internal_record_id())
                .await
                .expect("graceful non-stream CostFact should load")
                .is_some()
        );
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(upstream.requests().await.len(), 1);
        assert_eq!(sink.contexts.lock().await.len(), 1);
        assert_eq!(router.request_records().await.len(), 1);
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("graceful non-stream Artifact metadata should load");
        assert_eq!(artifacts.len(), 4);
        assert!(artifacts.iter().all(|artifact| {
            artifact.initial_manifest.capture_outcome() == ArtifactCaptureOutcomeV4::Complete
        }));
        upstream.shutdown().await;
    });
}

#[test]
fn stream_force_before_headers_returns_gateway_envelope_and_post_dispatch_facts() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(name, move |context| async move {
        let (upstream, gate) =
            TestUpstream::spawn_gated_sse(fixture.stream.upstream_events.clone()).await;
        let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
        let credit_before = configure_metered_ready_router(&router).await;
        let sink = router.install_recording_persisted_sink();
        let task = tokio::spawn({
            let router = Arc::clone(&router);
            let fixture = fixture.clone();
            async move {
                router
                    .send(&fixture, true, &fixture.stream.downstream_request)
                    .await
            }
        });

        gate.wait_arrived().await;
        force_shutdown(&router);

        let response = task.await.expect("pre-headers stream request should join");
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("pre-headers gateway envelope should be readable");
        let record = assert_post_dispatch_gateway_terminal(
            &router,
            &request_id,
            ResponseVisibility::NotVisible,
            StatusCode::SERVICE_UNAVAILABLE.as_u16(),
        )
        .await;
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(record.terminal_stage, ExecutionStage::Connect);
        assert!(
            CostFactRepository::load(&router.app_state.database(), record.internal_record_id())
                .await
                .expect("pre-headers CostFact should load")
                .is_some()
        );
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(upstream.requests().await.len(), 1);
        assert_eq!(sink.contexts.lock().await.len(), 1);
        assert_eq!(router.request_records().await.len(), 1);
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("pre-headers Artifact metadata should load");
        assert_eq!(artifacts.len(), 3);
        gate.release();
        upstream.shutdown().await;
    });
}

#[test]
fn stream_force_after_headers_preserves_four_protocol_status_body_and_facts() {
    for (name, fixture) in fixtures() {
        let case_name = format!("stream-force-after-headers-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                content_encoding: None,
                chunks: Vec::new(),
                hang_after_chunks: true,
                dropped: Some(Arc::clone(&dropped)),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let credit_before = configure_metered_ready_router(&router).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            force_shutdown(&router);
            let body_result = axum::body::to_bytes(response.into_body(), usize::MAX).await;
            assert!(
                body_result.is_err(),
                "{case_name}: committed response must end through Body error"
            );
            dropped.wait().await;

            let record = assert_post_dispatch_gateway_terminal(
                &router,
                &request_id,
                ResponseVisibility::HeadersCommitted,
                StatusCode::OK.as_u16(),
            )
            .await;
            assert_eq!(
                record.terminal_stage,
                ExecutionStage::DownstreamSend,
                "{case_name}"
            );
            assert_stream_response_facts_with_registered_response_artifacts(
                &router.app_state,
                &request_id,
                StatusCode::OK.as_u16(),
                ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ShutdownInterrupted),
                ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ShutdownInterrupted),
            )
            .await;
            assert!(
                CreditAccountRepository::load_settlement_by_request(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .expect("headers-committed settlement should load")
                .is_some()
            );
            assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn stream_force_releases_slow_client_ack_and_preserves_body_started() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: fixture.cancellation.first_upstream_event.clone(),
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let credit_before = configure_metered_ready_router(&router).await;

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let mut body = response.into_body().into_data_stream();
        let first = timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("first stream frame deadline")
            .expect("first stream frame")
            .expect("first stream frame should be readable");
        assert!(!first.is_empty());

        force_shutdown(&router);
        dropped.wait().await;
        let terminal = timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("gateway shutdown must release slow client ack");
        assert!(terminal.is_none() || terminal.is_some_and(|frame| frame.is_err()));

        let record = assert_post_dispatch_gateway_terminal(
            &router,
            &request_id,
            ResponseVisibility::BodyStarted,
            StatusCode::OK.as_u16(),
        )
        .await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            StatusCode::OK.as_u16(),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ShutdownInterrupted),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ShutdownInterrupted),
        )
        .await;
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(upstream.requests().await.len(), 1);
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn stream_dispatched_request_completes_during_external_grace() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(name, move |context| async move {
        let (upstream, gate) =
            TestUpstream::spawn_gated_sse(fixture.stream.upstream_events.clone()).await;
        let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
        let credit_before = configure_metered_ready_router(&router).await;
        let sink = router.install_recording_persisted_sink();
        let task = tokio::spawn({
            let router = Arc::clone(&router);
            let fixture = fixture.clone();
            async move {
                router
                    .send(&fixture, true, &fixture.stream.downstream_request)
                    .await
            }
        });

        gate.wait_arrived().await;
        router
            .app_state
            .proxy_lifecycle()
            .begin_shutdown(ShutdownCause::ExternalSignal);
        gate.release();

        let response = task.await.expect("graceful stream request should join");
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("graceful stream body should complete");
        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(record.request_id, request_id);
        assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(record.upstream_outcome, UpstreamOutcome::Succeeded);
        assert_eq!(record.visibility, ResponseVisibility::BodyStarted);
        let usage = UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .expect("graceful stream UsageFact should load")
        .expect("successful stream must retain UsageFact");
        assert_eq!(usage.finality(), UsageFinality::Final);
        assert_complete_stream_response_artifacts(
            &router.app_state,
            &request_id,
            &events_to_sse_bytes(&fixture.stream.upstream_events),
            &body,
        )
        .await;
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(upstream.requests().await.len(), 1);
        assert_eq!(sink.contexts.lock().await.len(), 1);
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}
