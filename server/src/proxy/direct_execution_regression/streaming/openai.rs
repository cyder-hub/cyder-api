use super::*;

#[test]
fn all_public_downstreams_insert_openai_stream_usage_on_the_final_target() {
    let mut openai_events = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture.stream.upstream_events)
        .expect("openai stream fixture");
    let final_usage = openai_events
        .iter_mut()
        .find_map(|event| event.data.get_mut("usage"))
        .expect("OpenAI stream fixture must carry one final Usage snapshot");
    final_usage["prompt_tokens_details"] = json!({"cached_tokens": 3});
    final_usage["completion_tokens_details"] = json!({"reasoning_tokens": 2});

    for (name, fixture) in fixtures() {
        let upstream_events = openai_events.clone();
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Sse {
                events: upstream_events,
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let source_id = if fixture.channel_type != ChannelType::OpenaiCompatible {
                router
                    .replace_channel_type(&upstream.base_url, ChannelType::OpenaiCompatible)
                    .await
            } else {
                router.provider_id
            };

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            let status = response.status();
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("stream response should complete");
            if status != StatusCode::OK {
                let log = router
                    .wait_for_record_for_provider(source_id, RequestRecordStatus::Error)
                    .await;
                panic!(
                    "{name}: status={status}, response={}, operator={:?}",
                    String::from_utf8_lossy(&response_body),
                    log.error_summary
                );
            }
            assert_eq!(
                status,
                StatusCode::OK,
                "{name}: {}",
                String::from_utf8_lossy(&response_body)
            );
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}");
            let body: Value = serde_json::from_slice(&captured[0].body)
                .expect("OpenAI target request should be JSON");
            assert_eq!(
                body.pointer("/stream_options/include_usage"),
                Some(&Value::Bool(true)),
                "{name}: final OpenAI target must request usage"
            );
            let log = router
                .wait_for_record_for_provider(source_id, RequestRecordStatus::Success)
                .await;
            let usage_fact =
                cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    log.internal_record_id(),
                )
                .await
                .expect("OpenAI stream UsageFact should load")
                .expect("a completed OpenAI stream must retain one UsageFact");
            assert_eq!(
                usage_fact.meters().get(UsageMeter::TokenUncachedInput),
                UsageValue::known(8, UsageEvidenceSource::DerivedExact).unwrap(),
                "{name}",
            );
            assert_eq!(
                usage_fact.meters().get(UsageMeter::TokenCacheRead),
                UsageValue::known(3, UsageEvidenceSource::ProviderReported).unwrap(),
                "{name}",
            );
            assert_eq!(
                usage_fact.meters().get(UsageMeter::TokenOutput),
                UsageValue::known(7, UsageEvidenceSource::ProviderReported).unwrap(),
                "{name}",
            );
            assert_eq!(
                usage_fact.details().get(UsageDetail::ReasoningOutputTokens),
                UsageValue::known(2, UsageEvidenceSource::ProviderReported).unwrap(),
                "{name}",
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn openai_final_usage_survives_client_cancellation_for_all_public_downstreams() {
    let openai_events = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture.stream.upstream_events)
        .expect("OpenAI stream fixture");
    let mut final_usage_event = openai_events
        .iter()
        .find(|event| event.data.get("usage").is_some())
        .cloned()
        .expect("OpenAI final Usage event");
    final_usage_event.data["usage"]["prompt_tokens_details"] = json!({"cached_tokens":3});
    final_usage_event.data["usage"]["completion_tokens_details"] = json!({"reasoning_tokens":2});

    for (name, fixture) in openai_target_fixtures() {
        let case_name = format!("openai-final-usage-cancel-{name}");
        let runtime_name = case_name.clone();
        let upstream_prefix = vec![final_usage_event.clone()];
        run_case(&runtime_name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
                content_encoding: None,
                chunks: vec![events_to_sse_bytes(&upstream_prefix)],
                hang_after_chunks: true,
                dropped: Some(Arc::clone(&dropped)),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(response);
            dropped.wait().await;

            let log = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            assert_eq!(
                log.upstream_outcome,
                UpstreamOutcome::Indeterminate,
                "{case_name}"
            );
            let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                log.internal_record_id(),
            )
            .await
            .expect("cancelled OpenAI UsageFact should load")
            .expect("a cancelled OpenAI stream must retain observed Usage");
            assert_eq!(fact.finality(), UsageFinality::NonFinal, "{case_name}");
            assert_eq!(
                fact.meters().get(UsageMeter::TokenUncachedInput),
                UsageValue::known(8, UsageEvidenceSource::DerivedExact).unwrap(),
                "{case_name}",
            );
            assert_eq!(
                fact.meters().get(UsageMeter::TokenCacheRead),
                UsageValue::known(3, UsageEvidenceSource::ProviderReported).unwrap(),
                "{case_name}",
            );
            assert_eq!(
                fact.meters().get(UsageMeter::TokenOutput),
                UsageValue::known(7, UsageEvidenceSource::ProviderReported).unwrap(),
                "{case_name}",
            );
            assert_eq!(
                fact.details().get(UsageDetail::ReasoningOutputTokens),
                UsageValue::known(2, UsageEvidenceSource::ProviderReported).unwrap(),
                "{case_name}",
            );
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn explicit_false_openai_stream_usage_is_overridden_before_send() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case("openai-usage-override", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: fixture.stream.upstream_events.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .replace_channel_type(&upstream.base_url, ChannelType::OpenaiCompatible)
            .await;
        let mut request = fixture.stream.downstream_request.clone();
        request["stream_options"] = json!({"include_usage": false});

        let response = router.send(&fixture, true, &request).await;

        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("stream response should complete");
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1);
        let body: Value = serde_json::from_slice(&captured[0].body)
            .expect("OpenAI target request should be JSON");
        assert_eq!(
            body.pointer("/stream_options/include_usage"),
            Some(&Value::Bool(true))
        );
        upstream.shutdown().await;
    });
}

#[test]
fn malformed_openai_stream_usage_is_rejected_before_credentials() {
    const INVALID_USAGE_VALUE: &str = "payload-secret-marker";
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case("openai-usage-type", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: fixture.stream.upstream_events.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let mut request = fixture.stream.downstream_request.clone();
        request["stream_options"] = json!({"include_usage": INVALID_USAGE_VALUE});
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router.send(&fixture, true, &request).await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("usage rejection response should read");
        assert!(!String::from_utf8_lossy(&response_body).contains(INVALID_USAGE_VALUE));
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        upstream.shutdown().await;
    });
}
