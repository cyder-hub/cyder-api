use super::*;

// Keep the dispatch linearization and force-terminal cases under one stable
// R9.3 filter while retaining their focused source files.
mod dispatch_fence {
    include!("dispatch_fence.rs");
}

mod force_terminal {
    include!("force_terminal.rs");
}

#[test]
fn client_first_body_drop_keeps_one_terminal_and_releases_every_lease() {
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
        let sink = router.install_recording_persisted_sink();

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
        drop(body);

        dropped.wait().await;
        sink.wait_for_count(1).await;
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("body drop should persist one RequestRecord");
        assert_eq!(record.status, RequestRecordStatus::Cancelled);
        assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(record.visibility, ResponseVisibility::BodyStarted);
        assert_eq!(record.upstream_outcome, UpstreamOutcome::Indeterminate);
        assert_eq!(record.error_code.as_deref(), Some("client_cancelled_error"));
        let usage = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .expect("body-drop UsageFact should load")
        .expect("dispatched body-drop terminal must retain UsageFact");
        assert_eq!(usage.finality(), UsageFinality::NonFinal);
        assert_initial_cost_evidence(
            &router.app_state,
            &record,
            RatingStatus::Unrated,
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            "shutdown client-first body drop",
        )
        .await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            StatusCode::OK.as_u16(),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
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

#[test]
fn timeout_first_stream_terminal_stays_first_when_shutdown_follows() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
            content_encoding: None,
            chunks: Vec::new(),
            hang_after_chunks: true,
            dropped: Some(Arc::clone(&dropped)),
        })
        .await;
        let mut router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router.replace_proxy_request_config_for_timeout_test(first_byte_timeout_proxy_config());
        let credit_before = configure_metered_ready_router(&router).await;
        let sink = router.install_recording_persisted_sink();

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let terminal = timeout(WAIT_TIMEOUT, response.into_body().into_data_stream().next())
            .await
            .expect("stream first-byte timeout should terminate")
            .expect("stream first-byte timeout should emit one Body error");
        assert!(terminal.is_err());
        dropped.wait().await;
        sink.wait_for_count(1).await;

        // A later gateway shutdown must not replace the timeout terminal.
        router
            .app_state
            .proxy_lifecycle()
            .begin_shutdown(crate::service::lifecycle::ShutdownCause::ExternalSignal);
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("timeout-first RequestRecord should load");
        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(record.error_code.as_deref(), Some("upstream_timeout_error"));
        assert_eq!(record.terminal_stage, ExecutionStage::UpstreamResponse);
        assert_eq!(record.visibility, ResponseVisibility::HeadersCommitted);
        assert_eq!(record.upstream_outcome, UpstreamOutcome::Indeterminate);
        let usage = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .expect("timeout-first UsageFact should load")
        .expect("dispatched timeout must retain UsageFact");
        assert_eq!(usage.finality(), UsageFinality::NonFinal);
        assert_initial_cost_evidence(
            &router.app_state,
            &record,
            RatingStatus::Unrated,
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            "shutdown timeout-first",
        )
        .await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            StatusCode::OK.as_u16(),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::Timeout),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::Timeout),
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
