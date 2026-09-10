use super::*;

#[test]
fn r3_19_gemini_invalid_usage_degrades_fact_without_replacing_content_or_status() {
    const PRIVATE_MARKER: &str = "private-gemini-usage-marker";
    for protocol in [DownstreamProtocol::Gemini, DownstreamProtocol::Openai] {
        let (_, fixture) = gemini_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == protocol)
            .expect("Gemini usage boundary fixture");
        let upstream_body = json!({
            "candidates":[{"index":0,"content":{"role":"model","parts":[
                {"text":"ok"}
            ]},"finishReason":"STOP"}],
            "usageMetadata":{
                "promptTokenCount":3,
                "candidatesTokenCount":0,
                "cachedContentTokenCount":4,
                "totalTokenCount":3
            },
            "futureResponseField":PRIVATE_MARKER
        });
        let raw = serde_json::to_vec_pretty(&upstream_body)
            .expect("invalid Gemini usage fixture serializes");
        let case_name = format!("r3-19-gemini-invalid-usage-{protocol:?}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                body: raw.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            if protocol == DownstreamProtocol::Gemini {
                assert_eq!(response.status(), StatusCode::OK, "{case_name}");
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("same-wire invalid usage should read");
                assert_eq!(body.as_ref(), raw.as_slice(), "{case_name}");
            } else {
                assert_eq!(response.status(), StatusCode::OK, "{case_name}");
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("cross-wire invalid usage response should read");
                assert_payload_free_transform_bytes(&body, PRIVATE_MARKER);
                assert_eq!(
                    serde_json::from_slice::<Value>(&body)
                        .expect("OpenAI response JSON")
                        .pointer("/choices/0/message/content")
                        .and_then(Value::as_str),
                    Some("ok")
                );
            }
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_gemini_usage_fact_values(
                &router,
                &log,
                [
                    UsageValue::Unavailable,
                    UsageValue::Unavailable,
                    UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
                ],
                [
                    UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
                    UsageValue::Unavailable,
                    UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
                ],
                UsageFinality::Final,
                &case_name,
            )
            .await;
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(PRIVATE_MARKER),
                "{case_name}"
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_gemini_success_without_usage_records_one_invocation() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Gemini missing usage fixture");
    run_case(
        "r3-19-gemini-missing-usage-invocation",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({"candidates":[{"index":0,"content":{"role":"model","parts":[
                {"text":"partial"}
            ]},"finishReason":"MAX_TOKENS"}]}),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("missing usage response should read");
            assert_eq!(upstream.requests().await.len(), 1);
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(log.upstream_outcome, UpstreamOutcome::Succeeded);
            let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                log.internal_record_id(),
            )
            .await
            .expect("successful missing-usage Fact should load")
            .expect("a successful real dispatch must retain a Fact");
            assert_eq!(fact.finality(), cyder_domain::usage::UsageFinality::Final);
            for meter in [
                UsageMeter::TokenUncachedInput,
                UsageMeter::TokenCacheRead,
                UsageMeter::TokenOutput,
            ] {
                assert_eq!(fact.meters().get(meter), UsageValue::Unavailable);
            }
            for detail in [
                UsageDetail::ReasoningOutputTokens,
                UsageDetail::ImageInputTokens,
                UsageDetail::ImageOutputTokens,
            ] {
                assert_eq!(fact.details().get(detail), UsageValue::Unavailable);
            }
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r3_19_vertex_extended_safety_finish_and_usage_use_the_shared_gemini_observer() {
    let (_, base_fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Vertex extension fixture");

    for is_stream in [false, true] {
        let mut fixture = base_fixture.clone();
        fixture.profile_type = UpstreamProfileType::Vertex;
        fixture.upstream_headers = BTreeMap::from([(
            "authorization".to_string(),
            "Bearer vertex-extension-token".to_string(),
        )]);
        let upstream_response = json!({
            "responseId":"vertex-extension-response",
            "candidates":[{"index":0,"finishReason":"MODEL_ARMOR"}],
            "usageMetadata":{"promptTokenCount":3,"totalTokenCount":3}
        });
        let upstream_events = vec![GoldenEvent {
            event: None,
            data: json!({
                "responseId":"vertex-extension-stream",
                "promptFeedback":{"blockReason":"JAILBREAK"},
                "usageMetadata":{"promptTokenCount":3,"totalTokenCount":3}
            }),
        }];
        let case_name = format!(
            "r3-19-vertex-extension-{}",
            if is_stream {
                "stream-jailbreak"
            } else {
                "model-armor"
            }
        );
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = if is_stream {
                TestUpstream::spawn(ScriptedReply::Sse {
                    events: upstream_events,
                })
                .await
            } else {
                TestUpstream::spawn_json(StatusCode::OK, upstream_response).await
            };
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let runtime_source_id = router
                .replace_default_gemini_profile_in_place(
                    &upstream.base_url,
                    UpstreamProfileType::Vertex,
                )
                .await;
            let runtime_provider_key_id = router
                .prepare_cached_vertex_credential("vertex-extension-token")
                .await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();
            let request_body = if is_stream {
                &fixture.stream.downstream_request
            } else {
                &fixture.request.downstream
            };

            let response = router.send(&fixture, is_stream, request_body).await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Vertex extension response should read");
            if is_stream {
                let events = parse_downstream_events(fixture.protocol, &body);
                assert_eq!(
                    events
                        .iter()
                        .filter(|event| {
                            event.data.pointer("/choices/0/finish_reason")
                                == Some(&json!("content_filter"))
                        })
                        .count(),
                    1,
                    "{case_name}"
                );
                assert_eq!(
                    events.iter().filter(|event| event.data == "[DONE]").count(),
                    1,
                    "{case_name}"
                );
            } else {
                let body: Value = serde_json::from_slice(&body)
                    .expect("Vertex MODEL_ARMOR response should be JSON");
                assert_eq!(
                    body.pointer("/choices/0/finish_reason"),
                    Some(&json!("content_filter")),
                    "{case_name}"
                );
            }

            let captured = upstream.requests().await;
            assert_upstream(
                &case_name,
                &fixture,
                &captured,
                &format!(
                    "/v1/projects/project-fixture/locations/us-central1/publishers/google/models/{UPSTREAM_MODEL}:{}",
                    if is_stream {
                        "streamGenerateContent"
                    } else {
                        "generateContent"
                    }
                ),
                is_stream.then_some("alt=sse"),
                if is_stream {
                    &fixture.stream.upstream_request
                } else {
                    &fixture.request.upstream
                },
                &router.requested_model(),
                &request_id,
            );
            assert!(vertex_token_is_cached_for_test(runtime_provider_key_id));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 1);
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_request_record_common_with_runtime_ids(
                &router,
                &fixture,
                &log,
                runtime_provider_key_id,
                runtime_source_id,
            );
            assert_eq!(log.source_profile_type, Some(UpstreamProfileType::Vertex));
            assert!(log.error_code.is_none(), "{case_name}");
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            assert_eq!(captured.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_count_tokens_two_legal_shapes_use_gemini_and_vertex_once_without_usage() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .map(|(_, fixture)| fixture)
        .expect("Gemini fixture");
    let target = gemini_target_golden();
    for (profile_type, profile_name) in [
        (UpstreamProfileType::Gemini, "gemini"),
        (UpstreamProfileType::Vertex, "vertex"),
    ] {
        for (shape_name, version, request_body) in [
            (
                "contents",
                "v1beta",
                target.count_tokens.contents_request.clone(),
            ),
            (
                "generate-content-request",
                "v1",
                target.count_tokens.generate_content_request.clone(),
            ),
        ] {
            let fixture = fixture.clone();
            let upstream_response = serde_json::to_vec(&target.count_tokens.response)
                .expect("CountTokens fixture response should serialize");
            let case_name = format!("r3-19-count-tokens-{profile_name}-{shape_name}");
            let runtime_name = case_name.clone();
            run_case(&runtime_name, move |context| async move {
                let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                    status: StatusCode::OK,
                    content_type: Some("application/json; charset=utf-8".to_string()),
                    content_encoding: None,
                    body: upstream_response.clone(),
                })
                .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                let (runtime_source_id, runtime_provider_key_id) =
                    if profile_type == UpstreamProfileType::Vertex {
                        let source_id = router
                            .replace_default_gemini_profile_in_place(
                                &upstream.base_url,
                                UpstreamProfileType::Vertex,
                            )
                            .await;
                        let provider_key_id = router
                            .prepare_cached_vertex_credential("vertex-count-tokens-access-token")
                            .await;
                        (source_id, provider_key_id)
                    } else {
                        (router.source_id, router.provider_key_id)
                    };
                router
                    .app_state
                    .admin()
                    .request_patch
                    .create_source_variant(
                        runtime_source_id,
                        RequestPatchVariantInput {
                            source_id: runtime_source_id,
                            model_id: None,
                            suffix: None,
                            enabled: true,
                            expose_in_models: false,
                            rules: vec![
                                RequestPatchRuleInput {
                                    placement: RequestPatchPlacement::Query,
                                    target: "trace".to_string(),
                                    operation: RequestPatchOperation::Set,
                                    value_json: Some(Some(json!("must-not-apply"))),
                                    description: Some(
                                        "CountTokens generation-only Patch boundary".to_string(),
                                    ),
                                },
                                RequestPatchRuleInput {
                                    placement: RequestPatchPlacement::Body,
                                    target: "/patchMustNotApply".to_string(),
                                    operation: RequestPatchOperation::Set,
                                    value_json: Some(Some(json!(true))),
                                    description: Some(
                                        "CountTokens body Patch boundary".to_string(),
                                    ),
                                },
                            ],
                        },
                    )
                    .await
                    .expect("generation Patch fixture should save");
                router
                    .app_state
                    .catalog()
                    .invalidate_models_catalog()
                    .await
                    .expect("Patch catalog should invalidate");
                router
                    .app_state
                    .secret_encryption()
                    .reset_decrypt_call_count();

                let uri = format!(
                    "/gemini/{version}/models/{}:countTokens?key={}&alt=client-owned&trace=client-owned",
                    router.requested_model(),
                    router.downstream_key
                );
                let response = router
                    .send_raw_post(uri, request_body.clone(), DownstreamAuth::Bearer)
                    .await;

                assert_eq!(response.status(), StatusCode::OK, "{case_name}");
                let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("CountTokens response body should read");
                wait_for_artifact_success(&router.app_state, 4).await;
                assert_eq!(
                    response_body.as_ref(),
                    upstream_response.as_slice(),
                    "{case_name}"
                );
                let decoded: Value = serde_json::from_slice(&response_body)
                    .expect("CountTokens raw response should remain JSON");
                assert_eq!(decoded["futureCountField"], json!(true), "{case_name}");

                let captured = upstream.requests().await;
                assert_eq!(captured.len(), 1, "{case_name}");
                assert_eq!(captured[0].method, Method::POST, "{case_name}");
                assert_eq!(
                    captured[0].path,
                    if profile_type == UpstreamProfileType::Vertex {
                        format!(
                            "/v1/projects/project-fixture/locations/us-central1/publishers/google/models/{UPSTREAM_MODEL}:countTokens"
                        )
                    } else {
                        format!("/v1beta/models/{UPSTREAM_MODEL}:countTokens")
                    },
                    "{case_name}"
                );
                assert_eq!(captured[0].query, None, "{case_name}");
                let captured_body: Value = serde_json::from_slice(&captured[0].body)
                    .expect("captured CountTokens request should be JSON");
                assert_eq!(captured_body, request_body, "{case_name}");
                if profile_type == UpstreamProfileType::Vertex {
                    assert_eq!(
                        captured[0]
                            .headers
                            .get("authorization")
                            .and_then(|value| value.to_str().ok()),
                        Some("Bearer vertex-count-tokens-access-token"),
                        "{case_name}"
                    );
                    assert!(!captured[0].headers.contains_key("x-goog-api-key"));
                    assert!(
                        vertex_token_is_cached_for_test(runtime_provider_key_id),
                        "{case_name}: cached OAuth token remains the only token source"
                    );
                } else {
                    assert_eq!(
                        captured[0]
                            .headers
                            .get("x-goog-api-key")
                            .and_then(|value| value.to_str().ok()),
                        Some(PROVIDER_SECRET),
                        "{case_name}"
                    );
                    assert!(!captured[0].headers.contains_key("authorization"));
                }
                assert_eq!(
                    router.app_state.secret_encryption().decrypt_call_count(),
                    1,
                    "{case_name}: one Provider credential resolution"
                );

                let log = router.wait_for_record(RequestRecordStatus::Success).await;
                assert_eq!(log.source_id, Some(runtime_source_id), "{case_name}");
                assert_eq!(
                    log.provider_key_id,
                    Some(runtime_provider_key_id),
                    "{case_name}"
                );
                assert_eq!(log.source_profile_type, Some(profile_type), "{case_name}");
                assert_eq!(log.upstream_http_status, Some(200), "{case_name}");
                let fact =
                    cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                        &router.app_state.database(),
                        log.internal_record_id(),
                    )
                    .await
                    .expect("CountTokens UsageFact should load")
                    .expect("a dispatched CountTokens call must retain one UsageFact");
                assert_eq!(
                    fact.billability(),
                    cyder_domain::usage::UsageBillability::NotBillable,
                    "{case_name}"
                );
                assert_eq!(
                    fact.completeness(),
                    cyder_domain::usage::UsageCompleteness::Complete,
                    "{case_name}"
                );
                assert_eq!(fact.finality(), UsageFinality::Final, "{case_name}");
                assert_eq!(
                    fact.meters().get(UsageMeter::TokenUncachedInput),
                    UsageValue::NotApplicable,
                    "{case_name}: CountTokens result is not generation consumption",
                );
                assert_eq!(
                    fact.meters().get(UsageMeter::RequestCount),
                    UsageValue::known(1, UsageEvidenceSource::DerivedExact).unwrap(),
                    "{case_name}: dispatch count remains exact",
                );
                assert_initial_cost_evidence(
                    &router.app_state,
                    &log,
                    RatingStatus::NotBillable,
                    ReportedCostProfile::None,
                    ReportedCostState::Absent,
                    &case_name,
                )
                .await;
                router.wait_for_api_key_lease_release().await;
                router.assert_no_api_key_usage_charge(&case_name).await;
                assert_eq!(router.request_records().await.len(), 1, "{case_name}");
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn r3_19_count_tokens_malformed_2xx_is_raw_observation_degraded_without_usage() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .map(|(_, fixture)| fixture)
        .expect("Gemini fixture");
    run_case(
        "r3-19-count-tokens-malformed-observation",
        move |context| async move {
            let upstream_response =
                br#"{"totalTokens":"private-invalid-count","futureCountField":true}"#.to_vec();
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                body: upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let uri = format!(
                "/gemini/v1beta/models/{}:countTokens?key={}",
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

            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("malformed CountTokens response should read");
            assert_eq!(body.as_ref(), upstream_response.as_slice());
            assert_eq!(upstream.requests().await.len(), 1);
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            router
                .assert_no_api_key_usage_charge("CountTokens malformed 2xx")
                .await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn anthropic_complete_http_error_body_retains_final_usage_for_all_downstreams() {
    for (name, fixture) in anthropic_target_fixtures() {
        let case_name = format!("anthropic-http-error-usage-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let mut upstream_body = anthropic_target_golden().error.http_429.response;
            upstream_body["usage"] = json!({
                "input_tokens": 11,
                "cache_creation_input_tokens": 2,
                "cache_read_input_tokens": 3,
                "output_tokens": 7,
            });
            let upstream =
                TestUpstream::spawn_json(StatusCode::TOO_MANY_REQUESTS, upstream_body).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(
                response.status(),
                StatusCode::TOO_MANY_REQUESTS,
                "{case_name}"
            );
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Anthropic HTTP error response should read");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.upstream_http_status, Some(429), "{case_name}");
            assert_eq!(log.upstream_outcome, UpstreamOutcome::Failed, "{case_name}");
            assert_anthropic_usage_fact(
                &router,
                &log,
                [Some(11), Some(2), Some(3), Some(7)],
                UsageFinality::Final,
                &case_name,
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
fn anthropic_malformed_usage_degrades_fact_without_replacing_valid_content() {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Anthropic target fixture");
    let mut upstream_body = fixture.non_stream.upstream_response.clone();
    upstream_body["usage"]["cache_read_input_tokens"] = json!("three");
    run_case(
        "anthropic-malformed-usage-keeps-content",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_body).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("valid content with malformed Usage should read");
            let body: Value = serde_json::from_slice(&body).expect("response should remain JSON");
            assert!(body.to_string().contains("baseline pong"));
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_anthropic_usage_fact(
                &router,
                &log,
                [Some(11), Some(2), None, Some(7)],
                UsageFinality::Final,
                "anthropic-malformed-usage-keeps-content",
            )
            .await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}

#[test]
fn responses_non_stream_completed_usage_and_missing_usage_drive_success_usage() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("Responses target fixture");

    for missing_usage in [false, true] {
        let fixture = fixture.clone();
        let case_name = if missing_usage {
            "responses-non-stream-missing-usage"
        } else {
            "responses-non-stream-completed-usage"
        };
        run_case(case_name, move |context| async move {
            let mut upstream_body = fixture.non_stream.upstream_response.clone();
            if missing_usage {
                upstream_body
                    .as_object_mut()
                    .expect("response fixture object")
                    .remove("usage");
            } else {
                upstream_body["usage"]["total_tokens"] = json!(999);
            }
            upstream_body["vendor_extension"] = json!({"preserved": true});
            let raw_body = serde_json::to_vec_pretty(&upstream_body).expect("response serializes");
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json; charset=utf-8".to_string()),
                content_encoding: None,
                body: raw_body.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let downstream_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Responses body should read");
            assert_eq!(downstream_body.as_ref(), raw_body.as_slice(), "{case_name}");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            let usage_fact =
                cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    log.internal_record_id(),
                )
                .await
                .expect("Responses non-stream UsageFact should load")
                .expect("a complete Responses body must retain one UsageFact");
            assert_eq!(
                usage_fact.finality(),
                cyder_domain::usage::UsageFinality::Final
            );
            assert_eq!(
                usage_fact.meters().get(UsageMeter::TokenOutput),
                UsageValue::Unavailable,
                "{case_name}: missing or conflicting Usage must not be chosen as fact",
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_non_stream_failed_usage_is_final_for_all_downstreams() {
    let target = responses_target_golden();
    for (name, fixture) in responses_target_fixtures() {
        let case_name = format!("responses-non-stream-{name}-failed-final-usage");
        let runtime_name = case_name.clone();
        let mut failed = target.error.failed_response.clone();
        failed["usage"] = json!({
            "input_tokens": 11,
            "output_tokens": 7,
            "total_tokens": 18,
            "input_tokens_details": {"cached_tokens": 3},
            "output_tokens_details": {"reasoning_tokens": 2}
        });
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, failed).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            let expected_http = if fixture.protocol == DownstreamProtocol::Responses {
                StatusCode::OK
            } else {
                StatusCode::BAD_GATEWAY
            };
            assert_eq!(response.status(), expected_http, "{case_name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("failed Responses response should be readable");

            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.upstream_outcome, UpstreamOutcome::Failed, "{case_name}");
            let usage_fact =
                cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    log.internal_record_id(),
                )
                .await
                .expect("failed Responses non-stream UsageFact should load")
                .expect("complete application failure must retain final Usage");
            assert_eq!(
                usage_fact.finality(),
                cyder_domain::usage::UsageFinality::Final
            );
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
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_same_wire_non_stream_preserves_unknown_output_bytes_and_observes_usage() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("Responses target fixture");
    run_case(
        "responses-same-wire-non-stream-extension",
        move |context| async move {
            let original = br#"{
  "id": "resp_extension",
  "object": "response",
  "status": "completed",
  "model": "baseline-upstream-model",
  "output": [{"type":"vendor_future_item","private":{"opaque":true}}],
  "usage": {"input_tokens":11,"output_tokens":7,"total_tokens":18},
  "vendor_extension": {"spacing":"must remain exact"}
}
"#
            .to_vec();
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                body: original.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("same-wire extension response should read");
            assert_eq!(body.as_ref(), original.as_slice());
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1);
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}

#[test]
fn generation_usage_fact_and_downstream_projection_matrix_covers_32_cells() {
    let target_fixtures = [
        ("openai", openai_target_fixtures()),
        ("responses", responses_target_fixtures()),
        ("anthropic", anthropic_target_fixtures()),
        ("gemini", gemini_target_fixtures()),
    ];

    for (upstream_name, fixtures) in target_fixtures {
        for (downstream_name, fixture) in fixtures {
            for is_stream in [false, true] {
                let mode = if is_stream { "stream" } else { "non-stream" };
                let cell_name = format!("{downstream_name}-to-{upstream_name}-{mode}-usage-fact");
                let runtime_name = cell_name.clone();
                let fixture = fixture.clone();
                run_case(&runtime_name, move |context| async move {
                    let upstream = if is_stream {
                        TestUpstream::spawn(ScriptedReply::Sse {
                            events: fixture.stream.upstream_events.clone(),
                        })
                        .await
                    } else {
                        TestUpstream::spawn(ScriptedReply::Json {
                            status: StatusCode::OK,
                            body: fixture.non_stream.upstream_response.clone(),
                        })
                        .await
                    };
                    let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                    let downstream_request = if is_stream {
                        &fixture.stream.downstream_request
                    } else {
                        &fixture.request.downstream
                    };

                    let response = router.send(&fixture, is_stream, downstream_request).await;
                    assert_eq!(response.status(), StatusCode::OK, "{cell_name}");
                    let request_id = assert_downstream_request_identity(&response);
                    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                        .await
                        .expect("usage matrix response should drain");

                    assert_generation_downstream_usage_projection(
                        fixture.protocol,
                        upstream_runtime_profile(&fixture.profile_type).upstream_protocol,
                        is_stream,
                        &body,
                        &cell_name,
                    );

                    router.app_state.flush_request_records().await;
                    let record = RequestRecordRepository::get_by_request_id(
                        &router.app_state.database(),
                        &request_id,
                    )
                    .await
                    .expect("usage matrix cell should persist one RequestRecord");
                    assert_eq!(record.status, RequestRecordStatus::Success, "{cell_name}");
                    assert_eq!(
                        record.stream_mode,
                        if is_stream {
                            RequestStreamMode::Streaming
                        } else {
                            RequestStreamMode::NonStreaming
                        },
                        "{cell_name}",
                    );
                    let upstream_protocol =
                        upstream_runtime_profile(&fixture.profile_type).upstream_protocol;
                    assert_generation_usage_fact(
                        &router,
                        &record,
                        upstream_protocol,
                        is_stream,
                        &cell_name,
                    )
                    .await;
                    assert_eq!(upstream.requests().await.len(), 1, "{cell_name}");
                    upstream.shutdown().await;
                });
            }
        }
    }
}

#[test]
fn embeddings_without_usage_records_success_without_estimating_tokens() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("embeddings-missing-usage", move |context| async move {
        let upstream = TestUpstream::spawn_json(
            StatusCode::OK,
            json!({"object": "list", "data": [], "model": UPSTREAM_MODEL}),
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
            .send_raw_post(
                "/openai/v1/embeddings".to_string(),
                json!({
                    "model": router.requested_model(),
                    "input": "a deliberately non-empty request body that must never be estimated"
                }),
                DownstreamAuth::Bearer,
            )
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = canonical_request_id(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("embedding response should be readable");
        assert_eq!(upstream.requests().await.len(), 1);
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("successful embedding should persist RequestRecord");
        let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .expect("missing-usage Embedding UsageFact should load")
        .expect("a dispatched Embedding call must retain one UsageFact");
        assert_eq!(fact.finality(), UsageFinality::Final);
        assert_eq!(
            fact.completeness(),
            cyder_domain::usage::UsageCompleteness::Partial
        );
        assert_eq!(
            fact.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::Unavailable
        );
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn chat_without_usage_records_success_without_estimating_tokens() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case(
        "chat-missing-usage-unmatched-invocation",
        move |context| async move {
            let mut upstream_response = fixture.non_stream.upstream_response.clone();
            upstream_response
                .as_object_mut()
                .expect("OpenAI response fixture should be an object")
                .remove("usage");
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("chat response should be readable");
            assert_eq!(upstream.requests().await.len(), 1);
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn compatible_rerank_is_a_single_call_transparent_transport_without_private_usage_parsing() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("compatible-rerank-success", move |context| async move {
        let upstream_response = br#"{ "results":[{"index":0,"score":0.98}], "meta":{"tokens":{"input_tokens":777}}, "vendor":"opaque" }"#.to_vec();
        let upstream = TestUpstream::spawn(ScriptedReply::Raw {
            status: StatusCode::CREATED,
            content_type: Some("application/vnd.rerank+json; version=2".to_string()),
            content_encoding: None,
            body: upstream_response.clone(),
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
                rerank_path_override: Some(Some("vendor/v2/rank".to_string())),
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            })
            .await;
        let request = json!({
            "model": router.requested_model(),
            "query": {"vendor_query": ["hello"]},
            "documents": "provider-defined-document-envelope",
            "top_n": "provider-default",
            "return_documents": {"opaque": true},
            "vendor_extension": [1, false, null]
        });

        let response = router
            .send_raw_post(
                "/openai/v1/rerank".to_string(),
                request.clone(),
                DownstreamAuth::Bearer,
            )
            .await;

        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(
            response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/vnd.rerank+json")
        );
        let downstream_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("rerank response should be readable");
        assert_eq!(downstream_body.as_ref(), upstream_response.as_slice());

        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, Method::POST);
        assert_eq!(requests[0].path, "/v1/vendor/v2/rank");
        let upstream_body: Value = serde_json::from_slice(&requests[0].body)
            .expect("rerank upstream request should be JSON");
        assert_eq!(upstream_body["model"], UPSTREAM_MODEL);
        for (field, value) in request
            .as_object()
            .expect("rerank test request should be an object")
        {
            if field != "model" {
                assert_eq!(upstream_body.get(field), Some(value), "{field}");
            }
        }

        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(log.model_kind, Some(ModelKind::Rerank));
        assert_eq!(
            log.source_profile_type,
            Some(UpstreamProfileType::OpenaiCompatible)
        );
        let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            log.internal_record_id(),
        )
        .await
        .expect("Rerank UsageFact should load")
        .expect("a dispatched Rerank call must retain one UsageFact");
        assert_eq!(fact.finality(), UsageFinality::Final);
        assert_eq!(
            fact.completeness(),
            cyder_domain::usage::UsageCompleteness::Complete
        );
        assert_eq!(
            fact.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::known(777, UsageEvidenceSource::ProviderReported).unwrap()
        );
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn openai_final_usage_survives_abnormal_eof_for_all_public_downstreams() {
    let mut openai_events = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture.stream.upstream_events)
        .expect("OpenAI stream fixture");
    let final_usage_event = openai_events
        .iter_mut()
        .find(|event| event.data.get("usage").is_some())
        .expect("OpenAI final Usage event");
    final_usage_event.data["usage"]["prompt_tokens_details"] = json!({"cached_tokens":3});
    final_usage_event.data["usage"]["completion_tokens_details"] = json!({"reasoning_tokens":2});
    let final_usage_event = final_usage_event.clone();

    for (name, fixture) in openai_target_fixtures() {
        let case_name = format!("openai-final-usage-eof-{name}");
        let runtime_name = case_name.clone();
        let final_usage_event = final_usage_event.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::InterruptedSse {
                first_event: final_usage_event,
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, true, &fixture.stream.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let _ = timeout(
                WAIT_TIMEOUT,
                axum::body::to_bytes(response.into_body(), usize::MAX),
            )
            .await
            .expect("OpenAI EOF should terminate the downstream Body");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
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
            .expect("OpenAI EOF UsageFact should load")
            .expect("an interrupted OpenAI stream must retain observed Usage");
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
