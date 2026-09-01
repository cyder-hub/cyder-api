use super::*;

fn process_metric_sum(body: &str, metric_name: &str, protocol: DownstreamProtocol) -> f64 {
    let protocol = crate::logging::downstream_protocol_name(protocol);
    let protocol_label = format!("downstream_protocol=\"{protocol}\"");
    body.lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let sample = fields.next()?;
            let value = fields.next()?.parse::<f64>().ok()?;
            let sample_name = sample.split_once('{').map_or(sample, |(name, _)| name);
            (sample_name == metric_name && sample.contains(&protocol_label)).then_some(value)
        })
        .sum()
}

fn assert_single_terminal_proxy_metric(
    router: &RouterFixture,
    protocol: DownstreamProtocol,
    expected_errors: f64,
) {
    let body = router
        .app_state
        .prometheus_exporter()
        .expect("enabled test fixture should own an exporter")
        .encode()
        .expect("metrics should encode");
    for (metric_name, expected) in [
        ("cyder_api_proxy_requests_started_total", 1.0),
        ("cyder_api_proxy_requests_completed_total", 1.0),
        ("cyder_api_proxy_request_duration_seconds_count", 1.0),
        ("cyder_api_proxy_requests_in_flight", 0.0),
        ("cyder_api_proxy_request_errors_total", expected_errors),
    ] {
        assert_eq!(
            process_metric_sum(&body, metric_name, protocol),
            expected,
            "unexpected {metric_name} exposition:\n{body}"
        );
    }
}

#[test]
fn request_record_provider_key_selection_failure_keeps_target_but_no_key_or_upstream_send() {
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
        ProviderApiKeyRepository::update_metadata(
            &router.app_state.database(),
            router.provider_id,
            router.provider_key_id,
            &UpdateProviderApiKeyMetadata {
                description: Some("disabled for RequestRecord matrix".to_string()),
                is_enabled: false,
            },
        )
        .await
        .expect("provider key should be disabled");
        router
            .app_state
            .catalog()
            .invalidate_provider_api_keys(router.provider_id)
            .await
            .expect("provider key snapshot should refresh");

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("provider key selection failure response should be readable");
        wait_for_artifact_success(&router.app_state, 3).await;
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("provider key selection failure should persist one RequestRecord");

        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(record.terminal_stage, ExecutionStage::Governance);
        assert_eq!(record.visibility, ResponseVisibility::NotVisible);
        assert_eq!(
            record.error_code.as_deref(),
            Some("provider_configuration_error")
        );
        assert_eq!(record.provider_id, Some(router.provider_id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(record.source_id, Some(router.source_id));
        assert!(record.provider_key_id.is_none());
        assert_eq!(record.upstream_method.as_deref(), Some("POST"));
        assert!(record.upstream_request_url.is_some());
        assert!(record.upstream_request_sent_after_ms.is_none());
        assert!(record.upstream_http_status.is_none());
        assert!(upstream.requests().await.is_empty());
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("provider key selection failure diagnostics should persist");
        assert_eq!(
            diagnostics
                .events
                .iter()
                .map(|event| event.kind.as_str())
                .collect::<Vec<_>>(),
            vec![
                "ACL_ALLOWED",
                "SOURCE_SELECTED",
                "GOVERNANCE_ADMITTED",
                "PROVIDER_KEY_SELECTION_FAILED",
            ]
        );
        assert_eq!(diagnostics.provider_keys.len(), 1);
        assert!(!diagnostics.provider_keys[0].selected);
        assert_eq!(diagnostics.provider_keys[0].strategy, "QUEUE");
        assert_eq!(diagnostics.provider_keys[0].eligible_count, 0);
        assert!(diagnostics.provider_keys[0].provider_key_id.is_none());
        assert_eq!(
            diagnostics.provider_keys[0].failure_kind.as_deref(),
            Some("NO_ENABLED_KEY")
        );
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_upstream_status_error_keeps_safe_error_and_null_summaries() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Raw {
            status: StatusCode::TOO_MANY_REQUESTS,
            content_type: Some("application/json".to_string()),
            content_encoding: None,
            body: br#"{"error":{"message":"raw-provider-secret"},"usage":{"prompt_tokens":11,"completion_tokens":7,"total_tokens":18,"prompt_tokens_details":{"cached_tokens":3},"completion_tokens_details":{"reasoning_tokens":2}}}"#.to_vec(),
        })
        .await;
        let router =
            RouterFixture::new_with_process_metrics(context, &fixture, &upstream.base_url).await;
        let credit_before = configure_metered_ready_router(&router).await;

        let response = router
            .send(&fixture, false, &fixture.error.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        let request_id = assert_downstream_request_identity(&response);
        let downstream_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("upstream status error response should be readable");
        wait_for_artifact_success(&router.app_state, 4).await;
        assert!(!downstream_body.is_empty());
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("upstream status error should persist one RequestRecord");

        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(record.terminal_stage, ExecutionStage::UpstreamResponse);
        assert_eq!(record.upstream_http_status, Some(429));
        assert_eq!(record.error_http_status, Some(429));
        assert!(
            record
                .error_summary
                .as_deref()
                .is_some_and(|summary| !summary.contains("raw-provider-secret"))
        );
        assert!(record.upstream_request_sent_after_ms.is_some());
        assert!(record.upstream_response_headers_after_ms.is_some());
        assert!(record.upstream_first_body_chunk_after_ms.is_some());
        assert!(record.first_response_body_after_ms.is_none());
        assert!(record.first_token_after_ms.is_none());
        let usage_fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .expect("OpenAI error-body UsageFact should load")
        .expect("a dispatched OpenAI status failure must retain its observed UsageFact");
        assert_eq!(
            usage_fact.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::known(8, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            usage_fact.meters().get(UsageMeter::TokenCacheRead),
            UsageValue::known(3, UsageEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            usage_fact.meters().get(UsageMeter::TokenOutput),
            UsageValue::known(7, UsageEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            usage_fact.details().get(UsageDetail::ReasoningOutputTokens),
            UsageValue::known(2, UsageEvidenceSource::ProviderReported).unwrap(),
        );
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_stream_eof_finishes_success_once() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: GoldenEvent {
                event: None,
                data: Value::String("[DONE]".to_string()),
            },
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router =
            RouterFixture::new_with_process_metrics(context, &fixture, &upstream.base_url).await;
        let sink = router.install_recording_persisted_sink();

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("[DONE] should finish the stream cleanly");
        assert_eq!(body, Bytes::from_static(b"data: [DONE]\n\n"));
        dropped.wait().await;
        sink.wait_for_count(1).await;
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("immediate stream terminalization should persist one RequestRecord");
        assert_eq!(record.actual_response_mode, ActualResponseMode::Streaming);
        assert_eq!(record.downstream_http_status, Some(200));
        assert_eq!(record.status, RequestRecordStatus::Success);
        assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(record.visibility, ResponseVisibility::BodyStarted);
        assert_eq!(record.stream_mode, RequestStreamMode::Streaming);
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Complete,
            ExpectedStreamArtifact::Complete,
        )
        .await;
        assert_eq!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::DownstreamResponse,
            )
            .await,
            body
        );
        assert_eq!(sink.contexts.lock().await.len(), 1);
        assert_single_terminal_proxy_metric(&router, fixture.protocol, 0.0);
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_stream_interruption_finishes_error_once() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::InterruptedSse {
            first_event: fixture.cancellation.first_upstream_event.clone(),
        })
        .await;
        let router =
            RouterFixture::new_with_process_metrics(context, &fixture, &upstream.base_url).await;
        let credit_before = configure_metered_ready_router(&router).await;
        let sink = router.install_recording_persisted_sink();

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let mut body = response.into_body().into_data_stream();
        while let Some(frame) = timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("interrupted stream should terminate")
        {
            if frame.is_err() {
                break;
            }
        }
        sink.wait_for_count(1).await;
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("stream interruption should persist one RequestRecord");
        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(record.terminal_stage, ExecutionStage::UpstreamResponse);
        assert_eq!(record.visibility, ResponseVisibility::BodyStarted);
        assert_eq!(
            record.error_code.as_deref(),
            Some("upstream_response_error")
        );
        assert_stream_failure_retains_usage_fact_with_rating(
            &router,
            &record,
            RatingStatus::Unrated,
            "indeterminate stream interruption",
        )
        .await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ExecutionInterrupted),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ExecutionInterrupted),
        )
        .await;
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        assert_eq!(sink.contexts.lock().await.len(), 1);
        assert_single_terminal_proxy_metric(&router, fixture.protocol, 1.0);
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_body_drop_finishes_cancelled_once() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: fixture.cancellation.first_upstream_event.clone(),
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router =
            RouterFixture::new_with_process_metrics(context, &fixture, &upstream.base_url).await;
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
        let usage_fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .expect("cancelled stream UsageFact should load")
        .expect("a dispatched cancelled stream must retain a UsageFact");
        assert_eq!(
            usage_fact.finality(),
            cyder_domain::usage::UsageFinality::NonFinal
        );
        assert_initial_cost_evidence(
            &router.app_state,
            &record,
            RatingStatus::Unrated,
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            "body drop",
        )
        .await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
        )
        .await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("body drop diagnostics should persist atomically");
        assert_eq!(
            diagnostics
                .events
                .iter()
                .map(|event| (event.sequence, event.kind.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (1, "ACL_ALLOWED"),
                (2, "SOURCE_SELECTED"),
                (3, "GOVERNANCE_ADMITTED"),
                (4, "PROVIDER_KEY_SELECTED"),
                (5, "USAGE_OBSERVATION_DEGRADED"),
                (6, "BILLING_DECISION"),
            ]
        );
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        assert_eq!(upstream.requests().await.len(), 1);
        assert_eq!(sink.contexts.lock().await.len(), 1);
        assert_single_terminal_proxy_metric(&router, fixture.protocol, 0.0);
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_explicit_stream_cancellation_finishes_once() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: fixture.cancellation.first_upstream_event.clone(),
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router =
            RouterFixture::new_with_process_metrics(context, &fixture, &upstream.base_url).await;
        let sink = router.install_recording_persisted_sink();
        let cancellation = ProxyCancellationContext::new();

        let response = router
            .send_with_cancellation(
                &fixture,
                true,
                &fixture.cancellation.downstream_request,
                cancellation.clone(),
            )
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
        cancellation.cancel_now("task 4 explicit cancellation");
        let terminal = timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("cancelled stream should terminate");
        assert!(terminal.is_none() || terminal.is_some_and(|frame| frame.is_err()));
        dropped.wait().await;
        sink.wait_for_count(1).await;
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("explicit cancellation should persist one RequestRecord");
        assert_eq!(record.status, RequestRecordStatus::Cancelled);
        assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(record.visibility, ResponseVisibility::BodyStarted);
        assert_eq!(record.upstream_outcome, UpstreamOutcome::Indeterminate);
        assert_eq!(record.error_code.as_deref(), Some("client_cancelled_error"));
        let usage_fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .expect("explicitly cancelled stream UsageFact should load")
        .expect("a dispatched explicitly cancelled stream must retain a UsageFact");
        assert_eq!(
            usage_fact.finality(),
            cyder_domain::usage::UsageFinality::NonFinal
        );
        assert_initial_cost_evidence(
            &router.app_state,
            &record,
            RatingStatus::NotBillable,
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            "explicit cancellation",
        )
        .await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
        )
        .await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("explicit cancellation diagnostics should persist atomically");
        assert_eq!(
            diagnostics
                .events
                .iter()
                .map(|event| (event.sequence, event.kind.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (1, "ACL_ALLOWED"),
                (2, "SOURCE_SELECTED"),
                (3, "GOVERNANCE_ADMITTED"),
                (4, "PROVIDER_KEY_SELECTED"),
                (5, "BILLING_DECISION"),
                (6, "USAGE_OBSERVATION_DEGRADED"),
            ]
        );
        assert_eq!(upstream.requests().await.len(), 1);
        assert_eq!(sink.contexts.lock().await.len(), 1);
        assert_single_terminal_proxy_metric(&router, fixture.protocol, 0.0);
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_writer_rejection_does_not_change_non_stream_http_result() {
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
        router.app_state.evidence_writer().close_and_drain().await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("writer rejection must not change the successful response body");
        assert!(!body.is_empty());
        router.app_state.flush_request_records().await;
        assert!(
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id,)
                .await
                .is_err()
        );
        let evidence = router.app_state.evidence_writer().snapshot();
        assert_eq!(evidence.gap_total, 1);
        assert_eq!(
            evidence.gaps_by_reason[&EvidenceGapReason::WriterNotAccepting],
            1
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}
