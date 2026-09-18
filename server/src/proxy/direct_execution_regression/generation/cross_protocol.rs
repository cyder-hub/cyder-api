use super::*;

#[test]
fn direct_execution_regression_fixtures_define_four_complete_protocols() {
    let fixtures = openai_target_fixtures();
    assert_eq!(fixtures.len(), 4);
    for (name, fixture) in fixtures {
        validate_fixture(name, &fixture);
        assert_eq!(
            fixture.channel_type,
            ChannelType::OpenaiCompatible,
            "{name}: baseline evidence must execute against the single Chat Completions API"
        );
    }
}

#[test]
fn same_wire_non_stream_normal_response_remains_sparse() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("same-wire response should read");
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &log.request_id,
        )
        .await
        .expect("same-wire diagnostics should query");
        assert!(
            diagnostics
                .transform_segments
                .iter()
                .all(|segment| segment.segment != "NON_STREAM_RESPONSE")
        );
        assert!(
            diagnostics
                .transform_issues
                .iter()
                .all(|issue| issue.segment != "NON_STREAM_RESPONSE")
        );
        assert_eq!(upstream.requests().await.len(), 1);
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn cross_wire_minor_loss_drops_private_metadata_and_persists_response_diagnostics() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "anthropic")
        .expect("anthropic fixture");
    run_case(name, move |context| async move {
        const PRIVATE_MARKER: &str = "minor-loss-private-operator-tag";
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let persisted_sink = router.install_recording_persisted_sink();
        let mut request = fixture.request.downstream.clone();
        request
            .as_object_mut()
            .expect("Anthropic request fixture must be an object")
            .insert("metadata".to_string(), json!({"user_id": PRIVATE_MARKER}));
        let transformed = cyder_transform::transform_request_data(
            router.app_state.transform_context(),
            request.clone(),
            fixture.protocol,
            UpstreamProtocol::Openai,
            false,
        )
        .expect("Anthropic metadata should be an explicit minor drop for OpenAI");
        assert!(transformed.summary.facts.iter().any(|fact| {
            fact.outcome == TransformOutcomeKind::ControlledLossMinor
                && fact.semantic_unit == TransformSemanticUnit::Metadata
                && fact.safe_summary.is_none()
        }));

        let response = router.send(&fixture, false, &request).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("minor-loss response should be readable");
        assert_payload_free_transform_bytes(&body, PRIVATE_MARKER);
        let captured = upstream.requests().await;
        assert_upstream(
            "retained-cross-wire-minor-loss",
            &fixture,
            &captured,
            &fixture.request.upstream_path,
            fixture.request.upstream_query.as_deref(),
            &fixture.request.upstream,
            &router.requested_model(),
            &request_id,
        );
        let upstream_body: Value = serde_json::from_slice(&captured[0].body)
            .expect("OpenAI upstream request should be JSON");
        assert!(upstream_body.get("metadata").is_none());
        assert!(
            !String::from_utf8_lossy(&captured[0].body).contains(PRIVATE_MARKER),
            "the audited metadata field must be dropped before upstream send"
        );
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(
            log.channel_api_selection_reason_for_test(),
            Some(cyder_domain::request_evidence::ChannelApiSelectionReason::InstanceDefault)
        );
        assert!(log.error_code.is_none());
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &log.request_id,
        )
        .await
        .expect("controlled-loss request diagnostics should query");
        let request_summary = diagnostics
            .transform_segments
            .iter()
            .find(|segment| segment.segment == "REQUEST")
            .expect("Channel planning should persist the audited request loss");
        assert_eq!(request_summary.highest_outcome, "CONTROLLED_LOSS_MINOR");
        assert!(diagnostics.transform_issues.iter().any(|issue| {
            issue.segment == "REQUEST"
                && issue.semantic_unit == "METADATA"
                && issue.outcome == "CONTROLLED_LOSS_MINOR"
                && issue.action == "DROP"
                && issue.failure_origin.is_none()
        }));
        let response_summary = diagnostics
            .transform_segments
            .iter()
            .find(|segment| segment.segment == "NON_STREAM_RESPONSE")
            .expect("cross-wire response should persist a response summary");
        assert!(response_summary.total_fact_count > 0);
        assert_eq!(response_summary.highest_outcome, "OBSERVATION_DEGRADED");
        assert!(diagnostics.transform_issues.iter().any(|issue| {
            issue.segment == "NON_STREAM_RESPONSE"
                && issue.semantic_unit == "USAGE"
                && issue.outcome == "OBSERVATION_DEGRADED"
                && issue.action == "DROP"
                && issue.reason_code == "UPSTREAM_USAGE_MISSING"
                && issue.failure_origin.is_none()
        }));
        {
            let contexts = persisted_sink.contexts.lock().await;
            assert_eq!(contexts.len(), 1);
            assert_eq!(contexts[0].request_record_id, log.record_id());
            assert!(contexts[0].final_error_stage.is_none());
            assert_eq!(
                contexts[0].response_visibility,
                ResponseVisibility::HeadersCommitted
            );
        }
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn four_public_downstream_generation_paths_call_upstream_at_most_once() {
    for (name, fixture) in openai_target_fixtures() {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{name}");
            assert!(
                response
                    .headers()
                    .keys()
                    .all(|header| !header.as_str().contains("credit")),
                "{name}: successful responses must not expose credit headers"
            );
            assert_eq!(
                upstream.requests().await.len(),
                1,
                "{name}: direct execution must issue exactly one upstream request"
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn provider_channel_switch_keeps_one_dispatch_and_freezes_the_selected_api() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let alternate_channel = match fixture.protocol {
                DownstreamProtocol::Openai => ChannelType::ResponsesCompatible,
                DownstreamProtocol::Responses => ChannelType::Anthropic,
                DownstreamProtocol::Anthropic => ChannelType::ResponsesCompatible,
                DownstreamProtocol::Gemini => ChannelType::Openai,
            };
            let alternate_path = match alternate_channel {
                ChannelType::Openai => "/v1/chat/completions",
                ChannelType::ResponsesCompatible => "/v1/responses",
                ChannelType::Anthropic => "/v1/messages",
                _ => unreachable!(),
            };
            let alternate_path = if fixture.protocol == DownstreamProtocol::Gemini {
                "/v1/responses"
            } else {
                alternate_path
            };
            let alternate_response = match alternate_channel {
                ChannelType::Openai => fixtures()
                    .into_iter()
                    .find(|(fixture_name, _)| *fixture_name == "openai")
                    .map(|(_, fixture)| fixture.non_stream.upstream_response)
                    .unwrap(),
                ChannelType::ResponsesCompatible => responses_target_golden().non_stream_response,
                ChannelType::Anthropic => anthropic_target_golden().non_stream_response,
                _ => unreachable!(),
            };
            let alternate_response = if fixture.protocol == DownstreamProtocol::Gemini {
                responses_target_golden().non_stream_response
            } else {
                alternate_response
            };
            let upstream = TestUpstream::spawn(ScriptedReply::JsonByPath {
                status: StatusCode::OK,
                default_body: fixture.non_stream.upstream_response.clone(),
                path_bodies: BTreeMap::from([(alternate_path.to_string(), alternate_response)]),
            })
            .await;
            let router = RouterFixture::new_deepseek(context, &fixture, &upstream.base_url).await;
            let first = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(first.status(), StatusCode::OK, "{name}");
            axum::body::to_bytes(first.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_eq!(
                router
                    .wait_for_record(RequestRecordStatus::Success)
                    .await
                    .provider_id,
                Some(router.provider_id)
            );
            router
                .replace_channel_type(&upstream.base_url, alternate_channel)
                .await;
            let second = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(second.status(), StatusCode::OK, "{name}");
            axum::body::to_bytes(second.into_body(), usize::MAX)
                .await
                .unwrap();
            let requests = upstream.requests().await;
            assert_eq!(
                requests.len(),
                2,
                "{name}: each request dispatches exactly once"
            );
            assert_eq!(requests[1].path, alternate_path, "{name}");
            let second_log = router
                .wait_for_record_for_provider(router.provider_id, RequestRecordStatus::Success)
                .await;
            assert_eq!(second_log.channel_type_for_test(), Some(alternate_channel));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn zen_fixture_uses_the_shared_selection_contract_for_all_public_downstreams() {
    for (name, fixture) in fixtures() {
        let case_name = format!("zen-{name}");
        run_case(&case_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new_zen(context, &fixture, &upstream.base_url).await;
            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Zen fixture response should be consumed");
            assert_eq!(
                upstream.requests().await.len(),
                1,
                "{name}: one upstream call"
            );
            assert!(router.provider_name.starts_with("Zen Provider"));
            assert!(router.model_name.starts_with("zen-chat-"));
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            let expected_reason = fixture_selection_reason(&fixture);
            let same_wire = fixture_upstream_protocol(&fixture)
                == match fixture.protocol {
                    DownstreamProtocol::Openai => UpstreamProtocol::Openai,
                    DownstreamProtocol::Responses => UpstreamProtocol::Responses,
                    DownstreamProtocol::Anthropic => UpstreamProtocol::Anthropic,
                    DownstreamProtocol::Gemini => UpstreamProtocol::Gemini,
                };
            assert_eq!(
                log.channel_api_selection_reason_for_test(),
                Some(expected_reason),
                "{name}: Zen fixture should use the shared selector"
            );
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &log.request_id,
            )
            .await
            .expect("successful Source diagnostics should persist");
            let expected_events = match fixture.protocol {
                DownstreamProtocol::Openai | DownstreamProtocol::Gemini => vec![
                    (1, "CHANNEL_API_SELECTED"),
                    (2, "PROVIDER_KEY_SELECTED"),
                    (3, "GOVERNANCE_ADMITTED"),
                    (4, "BILLING_DECISION"),
                ],
                DownstreamProtocol::Responses => vec![
                    (1, "TRANSFORM_SEGMENT_SUMMARIZED"),
                    (2, "CHANNEL_API_SELECTED"),
                    (3, "PROVIDER_KEY_SELECTED"),
                    (4, "GOVERNANCE_ADMITTED"),
                    (5, "BILLING_DECISION"),
                    (6, "TRANSFORM_SEGMENT_SUMMARIZED"),
                ],
                DownstreamProtocol::Anthropic => vec![
                    (1, "TRANSFORM_SEGMENT_SUMMARIZED"),
                    (2, "CHANNEL_API_SELECTED"),
                    (3, "PROVIDER_KEY_SELECTED"),
                    (4, "GOVERNANCE_ADMITTED"),
                    (5, "BILLING_DECISION"),
                    (6, "TRANSFORM_ISSUE_GROUPED"),
                    (7, "TRANSFORM_ISSUE_GROUPED"),
                    (8, "TRANSFORM_SEGMENT_SUMMARIZED"),
                ],
            };
            let core_events = diagnostics
                .events
                .iter()
                .filter(|event| event.kind.as_str() != "USAGE_OBSERVATION_DEGRADED")
                .map(|event| (event.sequence, event.kind.as_str()))
                .collect::<Vec<_>>();
            assert_eq!(core_events, expected_events, "{name}");
            assert!(
                diagnostics
                    .events
                    .iter()
                    .any(|event| { event.kind.as_str() == "USAGE_OBSERVATION_DEGRADED" })
            );
            assert_eq!(
                diagnostics
                    .events
                    .iter()
                    .map(|event| event.sequence)
                    .collect::<Vec<_>>(),
                (1..=i32::try_from(diagnostics.events.len()).unwrap()).collect::<Vec<_>>(),
                "{name}: diagnostic sequence remains contiguous"
            );
            assert_eq!(
                diagnostics.transform_segments.len(),
                if same_wire { 0 } else { 2 },
                "{name}: same-Wire remains sparse and cross-Wire records both segments"
            );
            assert_eq!(
                diagnostics.transform_issues.len(),
                match fixture.protocol {
                    DownstreamProtocol::Anthropic => 2,
                    DownstreamProtocol::Openai
                    | DownstreamProtocol::Responses
                    | DownstreamProtocol::Gemini => 0,
                },
                "{name}: grouped response issues include exact usage omission"
            );
            if fixture.protocol == DownstreamProtocol::Anthropic {
                assert!(diagnostics.transform_issues.iter().any(|issue| {
                    issue.semantic_unit == "USAGE"
                        && issue.outcome == "OBSERVATION_DEGRADED"
                        && issue.action == "DROP"
                        && issue.reason_code == "UPSTREAM_USAGE_MISSING"
                }));
            }
            assert!(diagnostics.acls.is_empty(), "{name}");
            assert_eq!(diagnostics.channel_apis.len(), 1, "{name}");
            assert!(diagnostics.channel_apis[0].selected, "{name}");
            assert_eq!(
                diagnostics.channel_apis[0].downstream_protocol, fixture.protocol,
                "{name}"
            );
            assert_eq!(diagnostics.channel_apis[0].provider_id, router.provider_id);
            let expected_total_count = i64::try_from(
                fixture
                    .channel_type
                    .definition()
                    .apis
                    .iter()
                    .filter(|api| api.operation == RequestOperation::Generation)
                    .count(),
            )
            .unwrap();
            let expected_eligible_count = match fixture.channel_type {
                ChannelType::Openai | ChannelType::Gemini => 2,
                _ => 1,
            };
            assert_eq!(
                diagnostics.channel_apis[0].total_count, expected_total_count,
                "{name}"
            );
            assert_eq!(
                diagnostics.channel_apis[0].eligible_count, expected_eligible_count,
                "{name}"
            );
            assert_eq!(
                diagnostics.channel_apis[0].protocol_match_count,
                i64::from(
                    expected_reason
                        == cyder_domain::request_evidence::ChannelApiSelectionReason::ProtocolMatch
                ),
                "{name}"
            );
            assert_eq!(diagnostics.governance.len(), 1, "{name}");
            assert_eq!(diagnostics.governance[0].decision, "ADMITTED", "{name}");
            assert_eq!(diagnostics.provider_keys.len(), 1, "{name}");
            assert!(diagnostics.provider_keys[0].selected, "{name}");
            assert_eq!(diagnostics.provider_keys[0].strategy, "QUEUE", "{name}");
            assert_eq!(diagnostics.provider_keys[0].eligible_count, 1, "{name}");
            assert_eq!(
                diagnostics.provider_keys[0].provider_key_id,
                Some(router.provider_key_id),
                "{name}"
            );
            assert!(
                diagnostics.provider_keys[0].failure_kind.is_none(),
                "{name}"
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_channel_switch_and_disabled_provider_have_stable_call_counts() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .unwrap();
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::JsonByPath {
            status: StatusCode::OK,
            default_body: fixture.non_stream.upstream_response.clone(),
            path_bodies: BTreeMap::from([(
                "/v1/responses".to_string(),
                responses_target_golden().non_stream_response,
            )]),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let first = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(first.status(), StatusCode::OK);
        axum::body::to_bytes(first.into_body(), usize::MAX)
            .await
            .unwrap();
        router
            .replace_channel_type(&upstream.base_url, ChannelType::ResponsesCompatible)
            .await;
        let second = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(second.status(), StatusCode::OK);
        axum::body::to_bytes(second.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(upstream.requests().await.len(), 2);
        router.set_provider_enabled(false).await;
        let rejected = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
        axum::body::to_bytes(rejected.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(upstream.requests().await.len(), 2);
        upstream.shutdown().await;
    });
}

#[test]
fn request_patch_suffix_selects_a_contract_scoped_api_without_cross_application() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .unwrap();
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::JsonByPath {
            status: StatusCode::OK,
            default_body: fixture.non_stream.upstream_response.clone(),
            path_bodies: BTreeMap::from([(
                "/v1/responses".to_string(),
                responses_target_golden().non_stream_response,
            )]),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let patch = |request_contract| RequestPatchVariantInput {
            provider_id: router.provider_id,
            request_contract,
            model_id: None,
            suffix: Some("isolated".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![RequestPatchRuleInput {
                placement: RequestPatchPlacement::Body,
                target: "/temperature".to_string(),
                operation: RequestPatchOperation::Set,
                value_json: Some(Some(json!(0.25))),
                description: Some("contract isolation regression".to_string()),
            }],
        };
        router
            .app_state
            .admin()
            .request_patch
            .create_variant(
                router.provider_id,
                None,
                patch(ApiRequestContractId::Responses),
            )
            .await
            .unwrap();
        let requested_model = format!("{}-isolated", router.requested_model());
        let response = router
            .send_raw_post(
                fixture
                    .downstream_path
                    .replace("$REQUESTED_MODEL", &requested_model),
                render_value(&fixture.request.downstream, &requested_model),
                fixture.downstream_auth,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let first_requests = upstream.requests().await;
        assert_eq!(first_requests.len(), 1);
        assert_eq!(first_requests[0].path, "/v1/responses");

        router
            .app_state
            .admin()
            .request_patch
            .create_variant(
                router.provider_id,
                None,
                patch(ApiRequestContractId::ChatCompletions),
            )
            .await
            .unwrap();
        let response = router
            .send_raw_post(
                fixture
                    .downstream_path
                    .replace("$REQUESTED_MODEL", &requested_model),
                render_value(&fixture.request.downstream, &requested_model),
                fixture.downstream_auth,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].path, "/v1/chat/completions");
        upstream.shutdown().await;
    });
}

#[test]
fn unconsumed_terminal_times_out_without_double_finish() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: GoldenEvent {
                event: None,
                data: json!({
                    "candidates":[{
                        "index":0,
                        "content":{"role":"model","parts":[{
                            "inlineData":{"mimeType":"image/png","data":"AA=="}
                        }]}
                    }]
                }),
            },
            dropped: Arc::clone(&dropped),
        })
        .await;
        let mut router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let source_id = router
            .replace_channel_type(&upstream.base_url, ChannelType::GeminiCompatible)
            .await;
        router.replace_proxy_request_config_for_timeout_test(
            terminal_delivery_timeout_proxy_config(),
        );
        let persisted_sink = router.install_recording_persisted_sink();

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let mut body = response.into_body().into_data_stream();
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        let terminal = timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("unconsumed terminal delivery should time out")
            .expect("timed out Body should expose one terminal error");
        assert!(terminal.is_err());
        dropped.wait().await;

        let log = router
            .wait_for_record_for_provider(source_id, RequestRecordStatus::Error)
            .await;
        assert_eq!(log.request_id, request_id);
        assert_eq!(log.error_code.as_deref(), Some("upstream_timeout_error"));
        assert_eq!(log.terminal_stage, ExecutionStage::DownstreamSend);
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("unconsumed terminal diagnostics should query");
        assert!(
            diagnostics
                .transform_segments
                .iter()
                .all(|segment| segment.segment != "NON_STREAM_RESPONSE")
        );
        assert!(
            diagnostics
                .transform_segments
                .iter()
                .any(|segment| segment.segment == "STREAM_RESPONSE")
        );
        assert_single_persisted_terminal_fact(
            &persisted_sink,
            ExecutionStage::DownstreamSend,
            ResponseVisibility::HeadersCommitted,
        )
        .await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ExecutionInterrupted),
            ExpectedStreamArtifact::Complete,
        )
        .await;
        let produced_terminal = read_artifact_identity(
            &router.app_state,
            &request_id,
            ArtifactKindV4::DownstreamResponse,
        )
        .await;
        let produced_events = parse_downstream_events(fixture.protocol, &produced_terminal);
        assert_eq!(produced_events.len(), 1);
        assert_eq!(
            produced_events[0].data["error"]["code"], "unsupported_capability_error",
            "{produced_events:?}"
        );
        assert_eq!(produced_events[0].data["request_id"], request_id);
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_regression_upstream_429_is_authentic_logged_and_never_retried() {
    for (name, fixture) in generation_evidence_fixtures() {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::from_u16(fixture.error.upstream_status).unwrap(),
                body: fixture.error.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let response = router
                .send(&fixture, false, &fixture.error.downstream_request)
                .await;
            assert_eq!(
                response.status().as_u16(),
                fixture.error.downstream_status,
                "{name}: error status"
            );
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                body,
                render_request_id(&fixture.error.downstream_response, &request_id),
                "{name}: complete protocol error envelope and authentic upstream extension"
            );
            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &fixture,
                &captured,
                &fixture.request.upstream_path,
                fixture.request.upstream_query.as_deref(),
                &fixture.request.upstream,
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.request_id, request_id,
                "{name}: error response and persisted canonical request id"
            );
            assert_request_record_common(&router, &fixture, &log);
            assert_eq!(log.upstream_http_status, Some(429));
            assert_eq!(log.error_code.as_deref(), Some("upstream_rate_limit_error"));
            assert_eq!(
                log.error_summary.as_deref(),
                downstream_error_message(&body)
            );
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains("baseline throttled")
            );
            assert_stream_failure_retains_usage_fact(&router, &log, name).await;
            router.wait_for_api_key_lease_release().await;
            router.assert_no_api_key_usage_charge(name).await;
            assert_eq!(captured.len(), 1, "{name}: HTTP failure must not retry");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn explicit_upstream_statuses_preserve_json_text_binary_empty_and_truncated_bodies() {
    #[derive(Clone)]
    enum ExpectedBody {
        Json(Value),
        Text(String),
        Base64(Vec<u8>),
    }

    #[derive(Clone)]
    struct ErrorCase {
        name: &'static str,
        upstream_status: StatusCode,
        content_type: Option<&'static str>,
        upstream_body: Vec<u8>,
        downstream_status: StatusCode,
        downstream_code: &'static str,
        downstream_message: &'static str,
        expected_body: ExpectedBody,
        truncated: bool,
    }

    let long_body = "x".repeat(65_537);
    let cases = [
        ErrorCase {
            name: "upstream-401-json",
            upstream_status: StatusCode::UNAUTHORIZED,
            content_type: Some("application/json"),
            upstream_body: br#"{"detail":"invalid provider credential"}"#.to_vec(),
            downstream_status: StatusCode::BAD_GATEWAY,
            downstream_code: "upstream_authentication_error",
            downstream_message: "Upstream provider rejected its credentials.",
            expected_body: ExpectedBody::Json(json!({"detail":"invalid provider credential"})),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-403-text",
            upstream_status: StatusCode::FORBIDDEN,
            content_type: Some("text/plain; charset=utf-8"),
            upstream_body: b"provider credential lacks scope".to_vec(),
            downstream_status: StatusCode::BAD_GATEWAY,
            downstream_code: "upstream_authentication_error",
            downstream_message: "Upstream provider rejected its credentials.",
            expected_body: ExpectedBody::Text("provider credential lacks scope".to_string()),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-413-text",
            upstream_status: StatusCode::PAYLOAD_TOO_LARGE,
            content_type: Some("text/plain"),
            upstream_body: b"provider payload limit".to_vec(),
            downstream_status: StatusCode::PAYLOAD_TOO_LARGE,
            downstream_code: "upstream_payload_too_large_error",
            downstream_message: "Upstream provider rejected the request payload as too large.",
            expected_body: ExpectedBody::Text("provider payload limit".to_string()),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-404-json",
            upstream_status: StatusCode::NOT_FOUND,
            content_type: Some("application/json"),
            upstream_body: br#"{"error":"model not found"}"#.to_vec(),
            downstream_status: StatusCode::BAD_REQUEST,
            downstream_code: "upstream_invalid_request_error",
            downstream_message: "Upstream provider rejected the request.",
            expected_body: ExpectedBody::Json(json!({"error":"model not found"})),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-409-text",
            upstream_status: StatusCode::CONFLICT,
            content_type: Some("text/plain; charset=utf-8"),
            upstream_body: b"provider request conflict".to_vec(),
            downstream_status: StatusCode::BAD_REQUEST,
            downstream_code: "upstream_invalid_request_error",
            downstream_message: "Upstream provider rejected the request.",
            expected_body: ExpectedBody::Text("provider request conflict".to_string()),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-500-binary",
            upstream_status: StatusCode::INTERNAL_SERVER_ERROR,
            content_type: Some("application/octet-stream"),
            upstream_body: vec![0xff, 0x00, 0x01, 0xfe],
            downstream_status: StatusCode::SERVICE_UNAVAILABLE,
            downstream_code: "upstream_service_error",
            downstream_message: "Upstream provider service failed.",
            expected_body: ExpectedBody::Base64(vec![0xff, 0x00, 0x01, 0xfe]),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-502-text",
            upstream_status: StatusCode::BAD_GATEWAY,
            content_type: Some("text/plain"),
            upstream_body: b"provider gateway failure".to_vec(),
            downstream_status: StatusCode::SERVICE_UNAVAILABLE,
            downstream_code: "upstream_service_error",
            downstream_message: "Upstream provider service failed.",
            expected_body: ExpectedBody::Text("provider gateway failure".to_string()),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-503-json",
            upstream_status: StatusCode::SERVICE_UNAVAILABLE,
            content_type: Some("application/json"),
            upstream_body: br#"{"error":"temporarily unavailable"}"#.to_vec(),
            downstream_status: StatusCode::SERVICE_UNAVAILABLE,
            downstream_code: "upstream_service_error",
            downstream_message: "Upstream provider service failed.",
            expected_body: ExpectedBody::Json(json!({"error":"temporarily unavailable"})),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-504-text",
            upstream_status: StatusCode::GATEWAY_TIMEOUT,
            content_type: Some("text/plain"),
            upstream_body: b"provider timeout".to_vec(),
            downstream_status: StatusCode::GATEWAY_TIMEOUT,
            downstream_code: "upstream_timeout_error",
            downstream_message: "Upstream provider timed out.",
            expected_body: ExpectedBody::Text("provider timeout".to_string()),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-302-empty",
            upstream_status: StatusCode::FOUND,
            content_type: None,
            upstream_body: Vec::new(),
            downstream_status: StatusCode::BAD_GATEWAY,
            downstream_code: "upstream_unexpected_status_error",
            downstream_message: "Upstream provider returned an unexpected HTTP status.",
            expected_body: ExpectedBody::Text(String::new()),
            truncated: false,
        },
        ErrorCase {
            name: "upstream-400-truncated",
            upstream_status: StatusCode::BAD_REQUEST,
            content_type: Some("application/json"),
            upstream_body: long_body.as_bytes().to_vec(),
            downstream_status: StatusCode::BAD_REQUEST,
            downstream_code: "upstream_invalid_request_error",
            downstream_message: "Upstream provider rejected the request.",
            expected_body: ExpectedBody::Text("x".repeat(65_536)),
            truncated: true,
        },
    ];

    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");

    for case in cases {
        let fixture = fixture.clone();
        run_case(case.name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::RawWithRetryAfter {
                status: case.upstream_status,
                content_type: case.content_type.map(str::to_string),
                body: case.upstream_body.clone(),
                retry_after: "7".to_string(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), case.downstream_status, "{}", case.name);
            assert!(
                response.headers().get("retry-after").is_none(),
                "{}: provider Retry-After must not pass through",
                case.name
            );
            assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("error response should read");
            let body: Value = serde_json::from_slice(&body).expect("error response should be json");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some(case.downstream_code),
                "{}",
                case.name
            );
            assert_eq!(
                downstream_error_message(&body),
                Some(case.downstream_message),
                "{}",
                case.name
            );
            let upstream_error = &body["upstream_error"];
            assert_eq!(
                upstream_error["status"],
                case.upstream_status.as_u16(),
                "{}",
                case.name
            );
            assert_eq!(
                upstream_error["content_type"],
                case.content_type
                    .map_or(Value::Null, |value| Value::String(value.to_string())),
                "{}",
                case.name
            );
            assert_eq!(upstream_error["truncated"], case.truncated, "{}", case.name);
            assert_eq!(
                upstream_error["captured_bytes"],
                case.upstream_body.len().min(65_536),
                "{}",
                case.name
            );
            assert_eq!(upstream_error["limit_bytes"], 65_536, "{}", case.name);

            match &case.expected_body {
                ExpectedBody::Json(expected) => {
                    assert_eq!(&upstream_error["body"], expected, "{}", case.name);
                }
                ExpectedBody::Text(expected) => {
                    assert_eq!(&upstream_error["body_text"], expected, "{}", case.name);
                }
                ExpectedBody::Base64(expected) => {
                    use base64::{Engine as _, engine::general_purpose::STANDARD};
                    let encoded = upstream_error["body_base64"]
                        .as_str()
                        .expect("binary error body should be base64");
                    assert_eq!(
                        STANDARD.decode(encoded).expect("base64 should decode"),
                        *expected,
                        "{}",
                        case.name
                    );
                    assert_eq!(upstream_error["body_encoding"], "base64", "{}", case.name);
                }
            }
            if case.truncated {
                assert_eq!(
                    upstream_error["notice"], "Upstream error body was truncated by the gateway.",
                    "{}",
                    case.name
                );
                assert!(upstream_error.get("body").is_none(), "{}", case.name);
            } else {
                assert!(upstream_error.get("notice").is_none(), "{}", case.name);
            }

            assert_eq!(upstream.requests().await.len(), 1, "{}", case.name);
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some(case.downstream_code),
                "{}",
                case.name
            );
            assert_eq!(
                log.upstream_http_status,
                Some(i32::from(case.upstream_status.as_u16())),
                "{}",
                case.name
            );
            assert_eq!(
                log.provider_id,
                Some(router.provider_id),
                "{}: no source switch",
                case.name
            );
            if let Ok(upstream_text) = std::str::from_utf8(&case.upstream_body)
                && !upstream_text.is_empty()
            {
                assert!(
                    !log.error_summary
                        .as_deref()
                        .unwrap_or_default()
                        .contains(upstream_text),
                    "{}: RequestRecord must not persist the complete upstream body",
                    case.name
                );
            }
            assert_eq!(router.request_records().await.len(), 1, "{}", case.name);
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_channel_root_with_trailing_slash_resolves_request() {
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
        let configured_endpoint = format!("{}/v1/", upstream.base_url);
        router
            .update_channel_connection(Some(configured_endpoint.clone()), None)
            .await;

        assert_eq!(
            cyder_database::provider::ProviderRepository::get_by_id(
                &router.app_state.database(),
                router.provider_id
            )
            .await
            .expect("provider should remain persisted")
            .channel_config
            .explicit_base_url(),
            Some(configured_endpoint.as_str())
        );

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(upstream.requests().await.len(), 1);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("successful response body should be consumed before log assertion");
        router.wait_for_record(RequestRecordStatus::Success).await;
        upstream.shutdown().await;
    });
}
