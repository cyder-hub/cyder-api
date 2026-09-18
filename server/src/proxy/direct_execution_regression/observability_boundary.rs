use super::*;

use crate::logging::TestEventObserver;
use cyder_domain::request_patch::UNSUPPORTED_OBSERVABILITY_HEADERS;

const PRIVATE_HEADER_MARKERS: [&str; 6] = [
    "r83-traceparent-first",
    "r83-traceparent-second",
    "r83-tracestate-first",
    "r83-tracestate-second",
    "r83-baggage-first",
    "r83-baggage-second",
];

fn observability_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (index, header) in UNSUPPORTED_OBSERVABILITY_HEADERS.into_iter().enumerate() {
        headers.append(
            header,
            PRIVATE_HEADER_MARKERS[index * 2]
                .parse()
                .expect("first observability fixture value"),
        );
        headers.append(
            header,
            PRIVATE_HEADER_MARKERS[index * 2 + 1]
                .parse()
                .expect("second observability fixture value"),
        );
    }
    headers.insert("x-r83-observability-control", "preserved".parse().unwrap());
    headers
}

fn assert_observability_headers_absent(
    captured: &CapturedRequest,
    expected_request_id: &str,
    case_name: &str,
) {
    for header in UNSUPPORTED_OBSERVABILITY_HEADERS {
        assert!(
            !captured.headers.contains_key(header),
            "{case_name}: {header}"
        );
        assert_eq!(
            captured.headers.get_all(header).iter().count(),
            0,
            "{case_name}: {header} values"
        );
    }
    assert_eq!(
        captured
            .headers
            .get("x-r83-observability-control")
            .and_then(|value| value.to_str().ok()),
        Some("preserved"),
        "{case_name}: non-target Header"
    );
    assert_eq!(
        captured
            .headers
            .get(&X_REQUEST_ID)
            .and_then(|value| value.to_str().ok()),
        Some(expected_request_id),
        "{case_name}: canonical Request ID"
    );
    assert!(!captured.headers.contains_key(&X_CLIENT_REQUEST_ID));
}

fn assert_observability_input_is_not_recorded(
    record: &RequestRecordRow,
    observer: &TestEventObserver,
    case_name: &str,
) {
    let serialized_record = serde_json::to_string(record).expect("RequestRecord should serialize");
    for header in UNSUPPORTED_OBSERVABILITY_HEADERS {
        assert!(
            !serialized_record.contains(header),
            "{case_name}: RequestRecord contains {header}"
        );
    }
    for marker in PRIVATE_HEADER_MARKERS {
        assert!(
            !serialized_record.contains(marker),
            "{case_name}: RequestRecord contains private Header value"
        );
    }
    for event in observer.events() {
        for (field, value) in &event.fields {
            assert!(
                !UNSUPPORTED_OBSERVABILITY_HEADERS.contains(&field.as_str()),
                "{case_name}: log field contains unsupported Header name"
            );
            for header in UNSUPPORTED_OBSERVABILITY_HEADERS {
                assert!(
                    !value.contains(header),
                    "{case_name}: log value contains Header name"
                );
            }
            for marker in PRIVATE_HEADER_MARKERS {
                assert!(
                    !value.contains(marker),
                    "{case_name}: log value contains private Header value"
                );
            }
        }
    }
}

fn same_wire_observability_fixtures() -> Vec<(&'static str, DirectExecutionFixture)> {
    [
        ("openai", openai_target_fixtures()),
        ("responses", responses_target_fixtures()),
        ("anthropic", anthropic_target_fixtures()),
        ("gemini", gemini_target_fixtures()),
    ]
    .into_iter()
    .map(|(protocol_name, fixtures)| {
        fixtures
            .into_iter()
            .find(|(downstream_name, _)| *downstream_name == protocol_name)
            .unwrap_or_else(|| panic!("{protocol_name}: same-wire observability fixture"))
    })
    .collect()
}

#[test]
fn r83_observability_headers_are_silently_removed_for_four_public_protocol_successes() {
    for (protocol_name, fixture) in same_wire_observability_fixtures() {
        let case_name = format!("r83-observability-boundary-{protocol_name}-success");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let observer = TestEventObserver::default();
            let response = router
                .send_observed_with_headers(
                    &fixture,
                    false,
                    &fixture.request.downstream,
                    observer.clone(),
                    &observability_headers(),
                )
                .await;

            assert_eq!(
                response.status().as_u16(),
                fixture.non_stream.downstream_status,
                "{case_name}"
            );
            for header in UNSUPPORTED_OBSERVABILITY_HEADERS {
                assert!(
                    !response.headers().contains_key(header),
                    "{case_name}: {header}"
                );
            }
            let request_id = assert_downstream_request_identity(&response);
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("downstream response should be readable");
            let actual: Value =
                serde_json::from_slice(&response_body).expect("downstream response should be JSON");
            assert_eq!(
                normalized(actual),
                normalized(fixture.non_stream.downstream_response.clone()),
                "{case_name}: response body"
            );

            let captured = upstream.requests().await;
            assert_upstream(
                &case_name,
                &fixture,
                &captured,
                &fixture.request.upstream_path,
                fixture.request.upstream_query.as_deref(),
                &fixture.request.upstream,
                &router.requested_model(),
                &request_id,
            );
            assert_observability_headers_absent(&captured[0], &request_id, &case_name);

            let record = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_request_record_common(&router, &fixture, &record);
            assert_observability_input_is_not_recorded(&record, &observer, &case_name);
            let usage = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                record.internal_record_id(),
            )
            .await
            .expect("UsageFact should load")
            .expect("successful dispatch should retain one UsageFact");
            assert_eq!(usage.finality(), UsageFinality::Final, "{case_name}");
            assert_initial_cost_evidence(
                &router.app_state,
                &record,
                RatingStatus::NotBillable,
                &case_name,
            )
            .await;
            let settlement = CreditAccountRepository::load_settlement_by_request(
                &router.app_state.database(),
                record.internal_record_id(),
            )
            .await
            .expect("CreditSettlement lookup should succeed");
            assert!(
                settlement.is_none(),
                "{case_name}: FREE request must not create a monetary settlement"
            );
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(captured.len(), 1, "{case_name}: exactly one dispatch");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r83_observability_headers_are_removed_on_cross_wire_upstream_error() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI downstream to Responses upstream fixture");
    run_case(
        "r83-observability-boundary-cross-wire-error",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::from_u16(fixture.error.upstream_status).unwrap(),
                fixture.error.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let response = router
                .send_with_headers(
                    &fixture,
                    false,
                    &fixture.error.downstream_request,
                    &observability_headers(),
                )
                .await;

            assert_eq!(response.status().as_u16(), fixture.error.downstream_status);
            let request_id = assert_downstream_request_identity(&response);
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("error response should be readable");
            let actual: Value =
                serde_json::from_slice(&response_body).expect("error response JSON");
            assert_eq!(
                normalized(actual),
                normalized(fixture.error.downstream_response.clone())
            );
            let captured = upstream.requests().await;
            assert_observability_headers_absent(
                &captured[0],
                &request_id,
                "r83-observability-boundary-cross-wire-error",
            );
            let record = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_request_record_common(&router, &fixture, &record);
            assert_eq!(
                record.upstream_http_status,
                Some(i32::from(fixture.error.upstream_status))
            );
            assert_stream_failure_retains_usage_fact(
                &router,
                &record,
                "r83-observability-boundary-cross-wire-error",
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            router
                .assert_no_api_key_usage_charge("r83-observability-boundary-cross-wire-error")
                .await;
            assert_eq!(captured.len(), 1, "exactly one upstream error dispatch");
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r83_observability_headers_are_removed_before_streaming_body_drop() {
    let (protocol_name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "anthropic")
        .expect("Anthropic streaming fixture");
    run_case(
        "r83-observability-boundary-stream-body-drop",
        move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
                first_event: fixture.cancellation.first_upstream_event.clone(),
                dropped: Arc::clone(&dropped),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let response = router
                .send_with_headers(
                    &fixture,
                    true,
                    &fixture.cancellation.downstream_request,
                    &observability_headers(),
                )
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let request_id = assert_downstream_request_identity(&response);
            let mut body = response.into_body().into_data_stream();
            let first = timeout(WAIT_TIMEOUT, body.next())
                .await
                .expect("first downstream frame deadline")
                .expect("first downstream frame")
                .expect("first downstream frame should read");
            assert!(!first.is_empty());
            drop(body);
            dropped.wait().await;

            let captured = upstream.requests().await;
            assert_observability_headers_absent(&captured[0], &request_id, protocol_name);
            let record = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            assert_request_record_common(&router, &fixture, &record);
            assert_eq!(record.error_code.as_deref(), Some("client_cancelled_error"));
            assert_stream_failure_retains_usage_fact(&router, &record, protocol_name).await;
            router.wait_for_api_key_lease_release().await;
            router.assert_no_api_key_usage_charge(protocol_name).await;
            assert_eq!(captured.len(), 1, "stream Body Drop must not retry");
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r83_observability_headers_are_removed_from_real_embedding_dispatch() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(
        "r83-observability-boundary-embedding",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({
                    "object":"list",
                    "data":[],
                    "model":UPSTREAM_MODEL,
                    "usage":{"prompt_tokens":1,"total_tokens":1}
                }),
            )
            .await;
            let router = RouterFixture::new_with_model_kind(
                context,
                &fixture,
                &upstream.base_url,
                ModelKind::Embedding,
            )
            .await;
            let response = router
                .send_raw_post_with_headers(
                    "/openai/v1/embeddings".to_string(),
                    json!({"model":router.requested_model(),"input":"hello"}),
                    DownstreamAuth::Bearer,
                    &observability_headers(),
                )
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let request_id = canonical_request_id(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Embedding response should be readable");
            let captured = upstream.requests().await;
            assert_eq!(captured[0].path, "/v1/embeddings");
            assert_observability_headers_absent(
                &captured[0],
                &request_id,
                "r83-observability-boundary-embedding",
            );
            assert_eq!(captured.len(), 1, "Embedding must dispatch exactly once");
            let record = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(record.model_kind, Some(ModelKind::Embedding));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r83_corrupted_persisted_observability_header_patch_fails_before_dispatch() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(
        "r83-observability-boundary-corrupted-patch",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let variant = router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    RequestPatchVariantInput {
                        provider_id: router.provider_id,
                        request_contract: router.request_contract,
                        model_id: None,
                        suffix: None,
                        enabled: true,
                        expose_in_models: false,
                        rules: vec![RequestPatchRuleInput {
                            placement: RequestPatchPlacement::Header,
                            target: "x-r83-safe".to_string(),
                            operation: RequestPatchOperation::Set,
                            value_json: Some(Some(json!("safe"))),
                            description: Some("R8.3 corruption fixture".to_string()),
                        }],
                    },
                )
                .await
                .expect("safe Header Patch should save");
            RequestPatchVariantRepository::replace_rule_target_for_test(
                &router.app_state.database(),
                variant.variant.id,
                i64::from(variant.rules[0].ordinal),
                "TrAcEpArEnT".to_string(),
            )
            .await
            .expect("test corruption should update the persisted Header target");
            router
                .app_state
                .catalog()
                .invalidate_models_catalog()
                .await
                .expect("corrupted Patch catalog should invalidate");

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("corrupted Patch response should be readable");
            assert!(upstream.requests().await.is_empty());
            let record = router
                .wait_for_record_without_source(RequestRecordStatus::Error)
                .await;
            assert_eq!(record.terminal_stage, ExecutionStage::Capability);
            assert_eq!(record.error_code.as_deref(), Some("server_error"));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}
