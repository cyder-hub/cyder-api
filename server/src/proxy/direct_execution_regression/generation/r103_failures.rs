use super::r103_channels::{APIS, force_api, native_stream_events};
use super::*;

#[derive(Clone, Copy, Debug)]
enum Failure {
    Http,
    Eof,
    Cancel,
}

fn verify_sixteen_failure_cells(failure: Failure) {
    let mut cells = 0;
    for (channel, api, path) in APIS {
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = channel;
            let case = format!(
                "r103-failure-{}-{}-{downstream}-{failure:?}",
                channel.as_str(),
                api.as_str()
            );
            let runtime_name = case.clone();
            run_case(&runtime_name, move |context| async move {
                let is_stream = !matches!(failure, Failure::Http);
                let dropped = Arc::new(DropSignal::default());
                let upstream_bytes = if is_stream {
                    {
                        let mut events = native_stream_events(api);
                        if matches!(failure, Failure::Cancel) {
                            events.truncate(3);
                        } else {
                            events.pop();
                        }
                        events_to_sse_bytes(&events)
                    }
                } else {
                    serde_json::to_vec(&json!({"error":{"message":"r103 upstream failure","type":"upstream_error","code":"upstream_error"}})).unwrap()
                };
                let reply = if is_stream {
                    ScriptedReply::ChunkedSse {
                        content_encoding: None,
                        chunks: vec![upstream_bytes.clone()],
                        hang_after_chunks: matches!(failure, Failure::Cancel),
                        dropped: matches!(failure, Failure::Cancel).then(|| Arc::clone(&dropped)),
                    }
                } else {
                    ScriptedReply::Raw {
                        status: StatusCode::BAD_GATEWAY,
                        content_type: Some("application/json".into()),
                        content_encoding: None,
                        body: upstream_bytes.clone(),
                    }
                };
                let upstream = TestUpstream::spawn(reply).await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                force_api(&router, channel, api).await;
                let before = configure_metered_ready_router_with_request_price(
                    &router,
                    "USD",
                    "USD",
                    "CNY",
                    Some(0),
                )
                .await;
                let sink = router.install_recording_persisted_sink();
                let request_body = if is_stream {
                    &fixture.stream.downstream_request
                } else {
                    &fixture.request.downstream
                };
                let response = router.send(&fixture, is_stream, request_body).await;
                assert_eq!(
                    response.status(),
                    if is_stream {
                        StatusCode::OK
                    } else {
                        StatusCode::SERVICE_UNAVAILABLE
                    },
                    "{case}"
                );
                let request_id = assert_downstream_request_identity(&response);
                let mut delivered = Vec::new();
                if matches!(failure, Failure::Cancel) {
                    let mut body = response.into_body().into_data_stream();
                    let first = timeout(WAIT_TIMEOUT, body.next())
                        .await
                        .unwrap()
                        .unwrap()
                        .unwrap();
                    assert!(!first.is_empty(), "{case}");
                    delivered.extend_from_slice(&first);
                    drop(body);
                    dropped.wait().await;
                } else {
                    let mut body = response.into_body().into_data_stream();
                    while let Some(frame) = timeout(WAIT_TIMEOUT, body.next()).await.unwrap() {
                        match frame {
                            Ok(frame) => delivered.extend_from_slice(&frame),
                            Err(_) => break,
                        }
                    }
                }
                sink.wait_for_count(1).await;
                let record = router
                    .wait_for_record(if matches!(failure, Failure::Cancel) {
                        RequestRecordStatus::Cancelled
                    } else {
                        RequestRecordStatus::Error
                    })
                    .await;
                assert_eq!(record.request_id, request_id);
                assert_ne!(
                    record.upstream_outcome,
                    UpstreamOutcome::Succeeded,
                    "{case}"
                );
                assert_ne!(
                    record.upstream_outcome,
                    UpstreamOutcome::NotDispatched,
                    "{case}"
                );
                let frozen = record
                    .target
                    .as_ref()
                    .unwrap()
                    .channel_api
                    .as_ref()
                    .unwrap();
                assert_eq!(frozen.identity.api().channel_type, channel);
                assert_eq!(frozen.identity.api().api_id, api);
                assert_eq!(
                    frozen.generation_selection.as_ref().unwrap().selected_api(),
                    api
                );
                let usage =
                    cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                        &router.app_state.database(),
                        record.internal_record_id(),
                    )
                    .await
                    .unwrap()
                    .unwrap();
                usage
                    .validate_for_profile(
                        UsageProducerProfile::for_channel_api(&frozen.identity.api()).unwrap(),
                    )
                    .unwrap();
                assert_eq!(
                    usage.meters().get(UsageMeter::RequestCount).quantity(),
                    Some(1)
                );
                if is_stream {
                    assert_eq!(
                        usage.finality(),
                        cyder_domain::usage::UsageFinality::NonFinal,
                        "{case}"
                    );
                }
                let subtotal = if matches!(failure, Failure::Eof)
                    && api != cyder_domain::channel::ChannelApiId::Responses
                {
                    assert_eq!(
                        usage
                            .meters()
                            .get(UsageMeter::TokenUncachedInput)
                            .quantity(),
                        Some(5),
                        "{case}: preserve terminal usage before missing protocol close"
                    );
                    assert_eq!(
                        usage.meters().get(UsageMeter::TokenOutput).quantity(),
                        Some(7),
                        "{case}: reported output stays known"
                    );
                    12_000_000_000_000
                } else if matches!(failure, Failure::Cancel)
                    && api == cyder_domain::channel::ChannelApiId::Messages
                {
                    assert_eq!(
                        usage
                            .meters()
                            .get(UsageMeter::TokenUncachedInput)
                            .quantity(),
                        Some(5),
                        "{case}: preserve message_start usage"
                    );
                    assert_eq!(
                        usage.meters().get(UsageMeter::TokenOutput).quantity(),
                        Some(0),
                        "{case}: reported initial zero stays known"
                    );
                    5_000_000_000_000
                } else {
                    assert_eq!(
                        usage.meters().get(UsageMeter::TokenUncachedInput),
                        UsageValue::Unavailable,
                        "{case}: missing input stays unknown"
                    );
                    assert_eq!(
                        usage.meters().get(UsageMeter::TokenOutput),
                        UsageValue::Unavailable,
                        "{case}: missing output stays unknown"
                    );
                    0
                };
                let cost = CostFactRepository::load(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .unwrap()
                .unwrap();
                assert_eq!(
                    cost.fact.status(),
                    RatingStatus::PartiallyRated,
                    "{case}: {:?}",
                    cost.fact.issues()
                );
                assert!(
                    cost.fact.calculated().is_none(),
                    "{case}: incomplete usage is never a full zero-price result"
                );
                assert_eq!(
                    cost.fact.known_subtotal().unwrap().amount_picos,
                    subtotal,
                    "{case}"
                );
                assert_initial_cost_evidence(
                    &router.app_state,
                    &record,
                    RatingStatus::PartiallyRated,
                    &case,
                )
                .await;
                assert_metered_terminal_settlement_applied(&router, &record, &before).await;
                let settlement = CreditAccountRepository::load_settlement_by_request(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .unwrap()
                .unwrap();
                assert_ne!(
                    settlement.status,
                    cyder_domain::enums::CreditSettlementStatus::Settled,
                    "{case}"
                );
                assert_eq!(
                    settlement.converted_amount_picos,
                    Some(subtotal * 7),
                    "{case}"
                );
                let captured = upstream.requests().await;
                assert_eq!(captured.len(), 1, "{case}: no retry after dispatch");
                assert_eq!(captured[0].path, path, "{case}");
                wait_for_artifact_success(&router.app_state, if is_stream { 2 } else { 4 }).await;
                if is_stream {
                    let reason = if matches!(failure, Failure::Cancel) {
                        ArtifactPartialReasonV4::ClientCancelled
                    } else {
                        ArtifactPartialReasonV4::ExecutionInterrupted
                    };
                    assert_stream_response_facts_with_registered_response_artifacts(
                        &router.app_state,
                        &request_id,
                        200,
                        if matches!(failure, Failure::Cancel) {
                            ExpectedStreamArtifact::Partial(reason)
                        } else {
                            ExpectedStreamArtifact::Complete
                        },
                        if matches!(failure, Failure::Cancel) {
                            ExpectedStreamArtifact::Partial(reason)
                        } else {
                            ExpectedStreamArtifact::Complete
                        },
                    )
                    .await;
                }
                for (kind, expected) in [
                    (
                        ArtifactKindV4::DownstreamRequest,
                        serde_json::to_vec(&render_value(request_body, &router.requested_model()))
                            .unwrap(),
                    ),
                    (ArtifactKindV4::UpstreamRequest, captured[0].body.to_vec()),
                    (ArtifactKindV4::UpstreamResponse, upstream_bytes),
                ] {
                    let captured_bytes =
                        read_artifact_identity(&router.app_state, &request_id, kind).await;
                    if matches!(failure, Failure::Cancel)
                        && kind == ArtifactKindV4::UpstreamResponse
                    {
                        // Cancellation can stop between source frames already buffered
                        // by HTTP. Preserve only the exact observed raw SSE prefix.
                        assert!(
                            !captured_bytes.is_empty(),
                            "{case}: observed source frame is retained"
                        );
                        assert!(
                            expected.starts_with(&captured_bytes),
                            "{case}: source Artifact is a byte-identical prefix"
                        );
                        assert!(
                            captured_bytes.ends_with(b"\n\n"),
                            "{case}: capture ends at the observed frame boundary"
                        );
                    } else {
                        assert_eq!(
                            captured_bytes.as_ref(),
                            expected.as_slice(),
                            "{case}: {kind:?}"
                        );
                    }
                }
                let downstream_artifact = read_artifact_identity(
                    &router.app_state,
                    &request_id,
                    ArtifactKindV4::DownstreamResponse,
                )
                .await;
                if matches!(failure, Failure::Cancel) {
                    assert!(
                        downstream_artifact.starts_with(&delivered),
                        "{case}: delivered prefix belongs to produced Artifact"
                    );
                } else {
                    assert_eq!(
                        downstream_artifact.as_ref(),
                        delivered.as_slice(),
                        "{case}: exact produced error bytes"
                    );
                }
                assert_artifact_runtime_released(&router.app_state, &request_id).await;
                router.wait_for_api_key_lease_release().await;
                assert_eq!(router.request_records().await.len(), 1);
                assert_eq!(sink.contexts.lock().await.len(), 1);
                upstream.shutdown().await;
            });
            cells += 1;
        }
    }
    assert_eq!(cells, 16);
}

#[test]
fn r103_sixteen_http_error_cells_preserve_dispatched_financial_artifact_facts() {
    verify_sixteen_failure_cells(Failure::Http);
}

#[test]
fn r103_sixteen_premature_eof_cells_preserve_reported_financial_facts_and_exact_error_artifacts() {
    verify_sixteen_failure_cells(Failure::Eof);
}

#[test]
fn r103_sixteen_cancelled_cells_preserve_reported_usage_settlement_and_partial_artifacts() {
    verify_sixteen_failure_cells(Failure::Cancel);
}
