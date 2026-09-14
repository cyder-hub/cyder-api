use super::*;

#[test]
fn r98_eight_mib_non_stream_response_keeps_complete_artifacts_and_releases_budgets() {
    const CONTENT_BYTES: usize = 8 * 1024 * 1024;
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(name, move |context| async move {
        let mut upstream_body = fixture.non_stream.upstream_response.clone();
        upstream_body["choices"][0]["message"]["content"] = json!("x".repeat(CONTENT_BYTES));
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: upstream_body,
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("8 MiB response should remain readable");
        let body: Value = serde_json::from_slice(&body).expect("large response should remain JSON");
        assert_eq!(
            body["choices"][0]["message"]["content"]
                .as_str()
                .map(str::len),
            Some(CONTENT_BYTES)
        );

        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        wait_for_artifact_success(&router.app_state, 4).await;
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("large response Artifact metadata should query");
        assert_eq!(artifacts.len(), 4);
        assert!(artifacts.iter().all(|artifact| {
            artifact.initial_manifest.capture_outcome() == ArtifactCaptureOutcomeV4::Complete
        }));
        assert!(artifacts.iter().any(|artifact| {
            artifact.initial_manifest.artifact_kind() == ArtifactKindV4::UpstreamResponse
                && artifact
                    .initial_manifest
                    .original_size_bytes()
                    .is_some_and(|bytes| bytes >= CONTENT_BYTES as i64)
        }));
        assert_eq!(record.request_id, request_id);
        assert_artifact_runtime_released(&router.app_state, &request_id).await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn upstream_stream_body_limit_allows_an_exact_complete_terminal() {
    const LIMIT: usize = 1_048_576;
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let terminal = b"data: [DONE]\n\n";
        let mut raw = Vec::with_capacity(LIMIT);
        append_comment_records_to_total_len(&mut raw, LIMIT - terminal.len());
        raw.extend_from_slice(terminal);
        assert_eq!(raw.len(), LIMIT);
        let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
            content_encoding: None,
            chunks: vec![raw.clone()],
            hang_after_chunks: false,
            dropped: None,
        })
        .await;
        let mut router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .replace_proxy_request_config(one_mib_upstream_sse_body_proxy_config())
            .await;

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("exact-limit terminal should complete");
        assert_eq!(body, Bytes::from_static(terminal));
        router.wait_for_record(RequestRecordStatus::Success).await;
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
                ArtifactKindV4::UpstreamResponse,
            )
            .await,
            Bytes::from(raw)
        );
        assert_eq!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::DownstreamResponse,
            )
            .await,
            body
        );
        upstream.shutdown().await;
    });
}

#[test]
fn downstream_stream_body_limit_allows_an_exact_complete_terminal() {
    const LIMIT: usize = 1_048_576;
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let terminal = GoldenEvent {
            event: None,
            data: Value::String("[DONE]".to_string()),
        };
        let terminal_size = events_to_sse_bytes(std::slice::from_ref(&terminal)).len();
        let content = openai_content_event_with_sse_size(
            &fixture.cancellation.first_upstream_event,
            LIMIT - terminal_size,
        );
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: vec![content, terminal],
        })
        .await;
        let mut router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .replace_proxy_request_config(one_mib_downstream_sse_body_proxy_config())
            .await;

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("exact downstream limit should complete");
        assert_eq!(body.len(), LIMIT);
        router.wait_for_record(RequestRecordStatus::Success).await;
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
        upstream.shutdown().await;
    });
}

#[test]
fn downstream_stream_body_limit_rejects_the_crossing_event_as_one_unit() {
    const LIMIT: usize = 1_048_576;
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let crossing = openai_content_event_with_sse_size(
            &fixture.cancellation.first_upstream_event,
            LIMIT + 1,
        );
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: vec![crossing],
        })
        .await;
        let mut router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .replace_proxy_request_config(one_mib_downstream_sse_body_proxy_config())
            .await;

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        let request_id = assert_downstream_request_identity(&response);
        let first = timeout(WAIT_TIMEOUT, response.into_body().into_data_stream().next())
            .await
            .expect("downstream body limit should terminate")
            .expect("downstream body limit should emit one Body failure");
        assert!(first.is_err());
        let record = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(record.error_code.as_deref(), Some("downstream_send_error"));
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ExecutionInterrupted),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::BodyLimitExceeded),
        )
        .await;
        assert!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::DownstreamResponse,
            )
            .await
            .is_empty()
        );
        upstream.shutdown().await;
    });
}

#[test]
fn compatible_rerank_errors_and_success_body_limits_are_bounded_single_calls() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    for (case_name, upstream_status, upstream_body, expected_status, expected_code) in [
        (
            "rerank-upstream-error",
            StatusCode::SERVICE_UNAVAILABLE,
            br#"{"error":{"message":"rerank unavailable"}}"#.to_vec(),
            StatusCode::SERVICE_UNAVAILABLE,
            "upstream_service_error",
        ),
        (
            "rerank-success-body-limit",
            StatusCode::OK,
            vec![b'x'; 1_048_577],
            StatusCode::BAD_GATEWAY,
            "upstream_response_error",
        ),
    ] {
        let fixture = fixture.clone();
        run_case(case_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: upstream_status,
                content_type: Some("application/vnd.rerank+json".to_string()),
                content_encoding: None,
                body: upstream_body,
            })
            .await;
            let mut router = RouterFixture::new_with_model_kind(
                context.clone(),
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
            if upstream_status.is_success() {
                router
                    .replace_proxy_request_config(one_mib_non_stream_proxy_config(65_536))
                    .await;
            }

            let response = router
                .send_raw_post(
                    "/openai/v1/rerank".to_string(),
                    json!({
                        "model": router.requested_model(),
                        "query": "hello",
                        "documents": ["world"]
                    }),
                    DownstreamAuth::Bearer,
                )
                .await;

            assert_eq!(response.status(), expected_status, "{case_name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("rerank failure response should be readable");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.error_code.as_deref(), Some(expected_code));
            assert_eq!(
                log.upstream_http_status,
                Some(i32::from(upstream_status.as_u16()))
            );
            let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                log.internal_record_id(),
            )
            .await
            .expect("failed Rerank UsageFact should load")
            .expect("a dispatched failed Rerank call must retain one UsageFact");
            assert_eq!(
                fact.finality(),
                if upstream_status.is_success() {
                    UsageFinality::NonFinal
                } else {
                    UsageFinality::Final
                },
                "{case_name}"
            );
            assert_eq!(
                fact.completeness(),
                cyder_domain::usage::UsageCompleteness::Partial,
                "{case_name}"
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_sse_resource_limits_finalize_once() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    let first_event = events_to_sse_bytes(&[fixture.cancellation.first_upstream_event.clone()]);
    let exact_data_line = format!("data: {}\n", "x".repeat(1_017)).into_bytes();
    assert_eq!(exact_data_line.len(), 1_024);
    let partial_line = format!("data: {}", "x".repeat(1_019)).into_bytes();
    assert_eq!(partial_line.len(), 1_025);

    let cases = vec![
        (
            "sse-line-plus-one",
            sse_proxy_config(1_024, 2_048, 4_096, 100),
            vec![
                first_event.clone(),
                format!("data: {}\n\n", "x".repeat(1_019)).into_bytes(),
            ],
            ResponseVisibility::BodyStarted,
        ),
        (
            "sse-event-plus-one",
            sse_proxy_config(1_024, 2_048, 4_096, 100),
            vec![
                first_event.clone(),
                format!(
                    "data: {}\ndata: {}\ndata: {}\n\n",
                    "x".repeat(700),
                    "x".repeat(700),
                    "x".repeat(700)
                )
                .into_bytes(),
            ],
            ResponseVisibility::BodyStarted,
        ),
        (
            "sse-buffer-plus-one",
            sse_proxy_config(1_024, 2_048, 2_048, 100),
            vec![first_event.clone(), exact_data_line, partial_line],
            ResponseVisibility::BodyStarted,
        ),
        (
            "sse-frame-plus-one",
            sse_proxy_config(1_024, 2_048, 4_096, 1),
            vec![first_event.clone(), b":\n\n".to_vec()],
            ResponseVisibility::BodyStarted,
        ),
        (
            "sse-invalid-utf8",
            sse_proxy_config(1_024, 2_048, 4_096, 100),
            vec![first_event, b"data: \xff\n\n".to_vec()],
            ResponseVisibility::BodyStarted,
        ),
        (
            "sse-single-chunk-buffer-plus-one",
            sse_proxy_config(1_024, 2_048, 2_048, 100),
            vec![vec![b'x'; 2_049]],
            ResponseVisibility::HeadersCommitted,
        ),
    ];

    for (case_name, proxy_config, chunks, expected_visibility) in cases {
        let fixture = fixture.clone();
        run_case(case_name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                content_encoding: None,
                chunks,
                hang_after_chunks: true,
                dropped: Some(Arc::clone(&dropped)),
            })
            .await;
            let mut router =
                RouterFixture::new(context.clone(), &fixture, &upstream.base_url).await;
            router.replace_proxy_request_config(proxy_config).await;
            let persisted_sink = router.install_recording_persisted_sink();

            let response = router
                .send(&fixture, true, &fixture.cancellation.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let mut body = response.into_body().into_data_stream();
            let mut successful_chunks = 0usize;
            let mut saw_error = false;
            while let Some(item) = timeout(WAIT_TIMEOUT, body.next()).await.unwrap() {
                match item {
                    Ok(_) => successful_chunks += 1,
                    Err(_) => {
                        saw_error = true;
                        break;
                    }
                }
            }
            assert!(saw_error, "{case_name}");
            assert_eq!(
                successful_chunks > 0,
                expected_visibility == ResponseVisibility::BodyStarted,
                "{case_name}"
            );
            dropped.wait().await;
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.error_code.as_deref(), Some("upstream_response_error"));
            assert_single_persisted_terminal_fact(
                &persisted_sink,
                ExecutionStage::UpstreamResponse,
                expected_visibility,
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn cross_wire_stream_response_idle_timeout_preserves_only_formed_transform_facts() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("Responses downstream to OpenAI target fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: fixture.cancellation.first_upstream_event.clone(),
            dropped: Arc::clone(&dropped),
        })
        .await;
        let mut router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router.replace_proxy_request_config_for_timeout_test(response_idle_timeout_proxy_config());
        let persisted_sink = router.install_recording_persisted_sink();

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let mut body = response.into_body().into_data_stream();
        let first = timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("first transformed frame deadline")
            .expect("first transformed frame")
            .expect("first transformed frame should be readable");
        assert!(!first.is_empty());
        let mut additional_successful_frames = 0;
        loop {
            let terminal = timeout(WAIT_TIMEOUT, body.next())
                .await
                .expect("response idle timeout should terminate Body");
            match terminal {
                Some(Ok(frame)) => {
                    assert!(!frame.is_empty());
                    additional_successful_frames += 1;
                }
                Some(Err(_)) => break,
                None => panic!("response idle timeout must surface one Body error"),
            }
        }
        assert!(additional_successful_frames <= 4);
        dropped.wait().await;

        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(log.request_id, request_id);
        assert_eq!(log.error_code.as_deref(), Some("upstream_timeout_error"));
        assert_eq!(log.terminal_stage, ExecutionStage::UpstreamResponse);
        assert_eq!(log.visibility, ResponseVisibility::BodyStarted);
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::Timeout),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::Timeout),
        )
        .await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("stream timeout diagnostics should query");
        let stream_segments = diagnostics
            .transform_segments
            .iter()
            .filter(|segment| segment.segment == "STREAM_RESPONSE")
            .collect::<Vec<_>>();
        assert_eq!(stream_segments.len(), 1);
        assert!(stream_segments[0].total_fact_count > 0);
        assert!(
            diagnostics
                .transform_segments
                .iter()
                .all(|segment| segment.segment != "NON_STREAM_RESPONSE")
        );
        assert_single_persisted_terminal_fact(
            &persisted_sink,
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::BodyStarted,
        )
        .await;
        router.wait_for_api_key_lease_release().await;
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}
