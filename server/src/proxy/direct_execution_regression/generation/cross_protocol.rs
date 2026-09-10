use super::*;

#[test]
fn direct_execution_regression_fixtures_define_four_complete_protocols() {
    let fixtures = openai_target_fixtures();
    assert_eq!(fixtures.len(), 4);
    for (name, fixture) in fixtures {
        validate_fixture(name, &fixture);
        assert_eq!(
            fixture.profile_type,
            UpstreamProfileType::Openai,
            "{name}: R3.16 baseline evidence must execute against OpenAI Chat Completions"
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
fn retained_cross_wire_minor_loss_succeeds_once_and_drops_only_audited_metadata() {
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
            log.source_selection_reason.as_deref(),
            Some("provider_default_transform")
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
            .expect("cross-wire controlled loss should persist a Request summary");
        assert_eq!(request_summary.highest_outcome, "CONTROLLED_LOSS_MINOR");
        assert_eq!(request_summary.issue_group_retained_count, 1);
        let request_issues = diagnostics
            .transform_issues
            .iter()
            .filter(|issue| issue.segment == "REQUEST")
            .collect::<Vec<_>>();
        assert_eq!(request_issues.len(), 1);
        assert_eq!(request_issues[0].outcome, "CONTROLLED_LOSS_MINOR");
        assert_eq!(request_issues[0].semantic_unit, "METADATA");
        assert_eq!(request_issues[0].action, "DROP");
        assert_eq!(request_issues[0].failure_origin, None);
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
fn deepseek_multi_source_provider_freezes_exact_or_default_source_once_for_public_downstreams() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let alternate_profile = match fixture.protocol {
                DownstreamProtocol::Openai => UpstreamProfileType::Responses,
                DownstreamProtocol::Responses => UpstreamProfileType::Anthropic,
                DownstreamProtocol::Anthropic => UpstreamProfileType::Responses,
                DownstreamProtocol::Gemini => UpstreamProfileType::Openai,
            };
            let (alternate_path, alternate_response) = match alternate_profile {
                UpstreamProfileType::Openai => (
                    "/v1/chat/completions".to_string(),
                    fixtures()
                        .into_iter()
                        .find(|(fixture_name, _)| *fixture_name == "openai")
                        .map(|(_, fixture)| fixture.non_stream.upstream_response)
                        .expect("OpenAI response fixture"),
                ),
                UpstreamProfileType::Responses => (
                    "/v1/responses".to_string(),
                    responses_target_golden().non_stream_response,
                ),
                UpstreamProfileType::Anthropic => (
                    "/v1/messages".to_string(),
                    anthropic_target_golden().non_stream_response,
                ),
                _ => unreachable!("the DeepSeek regression uses four-wire alternates"),
            };
            let upstream = TestUpstream::spawn(ScriptedReply::JsonByPath {
                status: StatusCode::OK,
                default_body: fixture.non_stream.upstream_response.clone(),
                path_bodies: BTreeMap::from([(alternate_path, alternate_response)]),
            })
            .await;
            let router = RouterFixture::new_deepseek(context, &fixture, &upstream.base_url).await;
            let alternate_endpoint = match alternate_profile {
                UpstreamProfileType::Openai
                | UpstreamProfileType::Responses
                | UpstreamProfileType::Anthropic => {
                    format!("{}/v1", upstream.base_url)
                }
                _ => unreachable!("the DeepSeek regression uses four-wire alternates"),
            };
            let alternate_source = router
                .app_state
                .admin()
                .provider
                .create_source(
                    router.provider_id,
                    UpstreamSourceCreateInput {
                        profile_type: alternate_profile.clone(),
                        reported_cost_profile: ReportedCostProfile::None,
                        base_url: Some(alternate_endpoint),
                        use_proxy: false,
                        chat_completions_enabled: None,
                        chat_completions_path_override: None,
                        embeddings_enabled: None,
                        embeddings_path_override: None,
                        rerank_enabled: None,
                        rerank_path_override: None,
                        is_enabled: true,
                        is_default: false,
                    },
                )
                .await
                .expect("DeepSeek alternate Source should publish through Admin");

            let exact_or_default = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(exact_or_default.status(), StatusCode::OK, "{name}");
            axum::body::to_bytes(exact_or_default.into_body(), usize::MAX)
                .await
                .expect("exact/default response should be consumed");
            let first_requests = upstream.requests().await;
            assert_eq!(
                first_requests.len(),
                1,
                "{name}: first selection must call once"
            );
            let first_log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(first_log.source_id, Some(router.source_id));
            let expected_first_reason = match fixture.protocol {
                DownstreamProtocol::Openai | DownstreamProtocol::Gemini => "protocol_match",
                DownstreamProtocol::Responses | DownstreamProtocol::Anthropic => {
                    "provider_default_transform"
                }
            };
            assert_eq!(
                first_log.source_selection_reason.as_deref(),
                Some(expected_first_reason),
                "{name}: the first selection must persist its shared selector reason"
            );

            router
                .update_source_operation(UpdateUpstreamSourceData {
                    base_url: None,
                    use_proxy: None,
                    is_enabled: Some(false),
                    is_default: Some(false),
                    updated_at: chrono::Utc::now().timestamp_millis(),
                    ..UpdateUpstreamSourceData::test_defaults()
                })
                .await;
            router
                .app_state
                .admin()
                .provider
                .update_source(
                    router.provider_id,
                    alternate_source.id,
                    UpstreamSourceUpdateInput {
                        expected_revision: router
                            .current_source_revision(alternate_source.id)
                            .await,
                        reported_cost_profile: None,
                        base_url: None,
                        use_proxy: None,
                        chat_completions_enabled: None,
                        chat_completions_path_override: None,
                        embeddings_enabled: None,
                        embeddings_path_override: None,
                        rerank_enabled: None,
                        rerank_path_override: None,
                        is_enabled: Some(true),
                    },
                )
                .await
                .expect("the alternate Source should become default through Admin");
            router
                .set_provider_default_source(alternate_source.id)
                .await;

            let default_transform = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(default_transform.status(), StatusCode::OK, "{name}");
            axum::body::to_bytes(default_transform.into_body(), usize::MAX)
                .await
                .expect("default transform response should be consumed");
            let requests = upstream.requests().await;
            assert_eq!(
                requests.len(),
                2,
                "{name}: default selection must call once"
            );
            match alternate_profile {
                UpstreamProfileType::Openai => {
                    assert_eq!(requests[1].path, "/v1/chat/completions", "{name}");
                }
                UpstreamProfileType::Responses => {
                    assert_eq!(requests[1].path, "/v1/responses", "{name}");
                }
                UpstreamProfileType::Anthropic => {
                    assert_eq!(requests[1].path, "/v1/messages", "{name}");
                }
                _ => unreachable!(),
            }
            let second_log = router
                .wait_for_record_for_source(alternate_source.id, RequestRecordStatus::Success)
                .await;
            assert_eq!(second_log.source_id, Some(alternate_source.id));
            assert_eq!(
                second_log.source_profile_type,
                Some(alternate_profile),
                "{name}: RequestRecord must retain the selected Source profile"
            );
            assert_eq!(
                second_log.source_selection_reason.as_deref(),
                Some("provider_default_transform"),
                "{name}: RequestRecord must persist the provider default selection reason"
            );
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
            let expected_reason = match fixture.protocol {
                DownstreamProtocol::Openai | DownstreamProtocol::Gemini => "protocol_match",
                DownstreamProtocol::Responses | DownstreamProtocol::Anthropic => {
                    "provider_default_transform"
                }
            };
            assert_eq!(
                log.source_selection_reason.as_deref(),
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
                    (1, "ACL_ALLOWED"),
                    (2, "SOURCE_SELECTED"),
                    (3, "GOVERNANCE_ADMITTED"),
                    (4, "PROVIDER_KEY_SELECTED"),
                    (5, "BILLING_DECISION"),
                ],
                DownstreamProtocol::Responses => vec![
                    (1, "ACL_ALLOWED"),
                    (2, "SOURCE_SELECTED"),
                    (3, "TRANSFORM_SEGMENT_SUMMARIZED"),
                    (4, "GOVERNANCE_ADMITTED"),
                    (5, "PROVIDER_KEY_SELECTED"),
                    (6, "BILLING_DECISION"),
                    (7, "TRANSFORM_SEGMENT_SUMMARIZED"),
                ],
                DownstreamProtocol::Anthropic => vec![
                    (1, "ACL_ALLOWED"),
                    (2, "SOURCE_SELECTED"),
                    (3, "TRANSFORM_SEGMENT_SUMMARIZED"),
                    (4, "GOVERNANCE_ADMITTED"),
                    (5, "PROVIDER_KEY_SELECTED"),
                    (6, "BILLING_DECISION"),
                    (7, "TRANSFORM_ISSUE_GROUPED"),
                    (8, "TRANSFORM_ISSUE_GROUPED"),
                    (9, "TRANSFORM_SEGMENT_SUMMARIZED"),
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
                if expected_reason == "protocol_match" {
                    0
                } else {
                    2
                },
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
            assert_eq!(diagnostics.acls.len(), 1, "{name}");
            assert!(diagnostics.acls[0].allowed, "{name}");
            assert_eq!(diagnostics.sources.len(), 1, "{name}");
            assert!(diagnostics.sources[0].selected, "{name}");
            assert_eq!(
                diagnostics.sources[0].downstream_protocol, fixture.protocol,
                "{name}"
            );
            assert_eq!(diagnostics.sources[0].source_id, Some(router.source_id));
            assert_eq!(diagnostics.sources[0].total_count, 1, "{name}");
            assert_eq!(diagnostics.sources[0].eligible_count, 1, "{name}");
            assert_eq!(
                diagnostics.sources[0].protocol_match_count,
                if expected_reason == "protocol_match" {
                    1
                } else {
                    0
                },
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
fn direct_execution_exact_default_and_zero_source_have_stable_call_counts() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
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

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("exact Source response should be consumed");
        assert_eq!(upstream.requests().await.len(), 1);
        router.wait_for_record(RequestRecordStatus::Success).await;
        router.wait_for_api_key_lease_release().await;

        router
            .update_source_operation(UpdateUpstreamSourceData {
                base_url: None,
                use_proxy: None,
                is_enabled: Some(false),
                is_default: Some(false),
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            })
            .await;
        let default_source = router
            .app_state
            .admin()
            .provider
            .create_source(
                router.provider_id,
                UpstreamSourceCreateInput {
                    profile_type: UpstreamProfileType::Responses,
                    reported_cost_profile: ReportedCostProfile::None,
                    base_url: Some(format!("{}/v1", upstream.base_url)),
                    use_proxy: false,
                    chat_completions_enabled: None,
                    chat_completions_path_override: None,
                    embeddings_enabled: None,
                    embeddings_path_override: None,
                    rerank_enabled: None,
                    rerank_path_override: None,
                    is_enabled: true,
                    is_default: false,
                },
            )
            .await
            .expect("default fallback Source should publish through Admin");
        router.set_provider_default_source(default_source.id).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("default Source response should be consumed");
        let requests = upstream.requests().await;
        assert_eq!(
            requests.len(),
            2,
            "default fallback should still issue exactly one request"
        );
        assert_eq!(requests[1].path, "/v1/responses");
        assert_eq!(
            requests[1]
                .headers
                .get("authorization")
                .and_then(|value| value.to_str().ok()),
            Some(format!("Bearer {PROVIDER_SECRET}").as_str())
        );
        router.wait_for_api_key_lease_release().await;

        for (source_id, description) in [
            (router.source_id, "exact Source"),
            (default_source.id, "default Source"),
        ] {
            let preview = router
                .app_state
                .admin()
                .provider
                .preview_source_impact(router.provider_id, source_id, SourceImpactAction::Delete)
                .await
                .unwrap_or_else(|error| panic!("{description} deletion should preview: {error}"));
            let contract_version = preview
                .public_name_impact
                .as_ref()
                .expect("Source deletion preview must include public-name impact")
                .contract_version();
            let state_fingerprint = preview
                .state_fingerprint
                .expect("Source deletion preview must include a fingerprint");
            router
                .app_state
                .admin()
                .provider
                .apply_source_deletion(
                    router.provider_id,
                    source_id,
                    contract_version,
                    state_fingerprint,
                )
                .await
                .unwrap_or_else(|error| panic!("{description} should be deleted: {error}"));
        }

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("zero-source response should be consumed");
        let body: Value = serde_json::from_slice(&body).expect("zero-source error should be JSON");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("provider_configuration_error")
        );
        assert_eq!(upstream.requests().await.len(), 2);
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_explicit_scope_is_closed_and_fail_closed() {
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
        let alternate_source = router
            .app_state
            .admin()
            .provider
            .create_source(
                router.provider_id,
                UpstreamSourceCreateInput {
                    profile_type: UpstreamProfileType::Responses,
                    reported_cost_profile: ReportedCostProfile::None,
                    base_url: Some(format!("{}/v1", upstream.base_url)),
                    use_proxy: false,
                    chat_completions_enabled: None,
                    chat_completions_path_override: None,
                    embeddings_enabled: None,
                    embeddings_path_override: None,
                    rerank_enabled: None,
                    rerank_path_override: None,
                    is_enabled: true,
                    is_default: false,
                },
            )
            .await
            .expect("alternate Source should publish through Admin");

        let assert_configuration_failure = |response: Response<Body>| async {
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let request_id = canonical_request_id(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("configuration failure body should be readable");
            let body: Value =
                serde_json::from_slice(&body).expect("configuration failure should be JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("provider_configuration_error")
            );
            request_id
        };

        let source_config = ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
            source_id: alternate_source.id,
            is_default: false,
        }]);
        let source_config_preview = router
            .app_state
            .admin()
            .model
            .preview_model_source_config_replacement(router.model_id, source_config.clone())
            .await
            .expect("singleton explicit Source should preview through Admin");
        router
            .app_state
            .admin()
            .model
            .apply_model_source_config_replacement(
                router.model_id,
                source_config,
                source_config_preview.public_name_impact.contract_version(),
                source_config_preview.state_fingerprint,
            )
            .await
            .expect("singleton explicit Source should apply through Admin");
        let request_id = assert_configuration_failure(
            router
                .send(&fixture, false, &fixture.request.downstream)
                .await,
        )
        .await;
        router.app_state.flush_request_records().await;
        RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
            .await
            .expect("singleton explicit Source failure should persist by canonical request ID");
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("explicit Source failure diagnostics should persist");
        assert_eq!(
            diagnostics
                .events
                .iter()
                .map(|event| (event.sequence, event.kind.as_str()))
                .collect::<Vec<_>>(),
            vec![(1, "ACL_ALLOWED"), (2, "SOURCE_SELECTION_FAILED")]
        );
        assert_eq!(diagnostics.acls.len(), 1);
        assert!(diagnostics.acls[0].allowed);
        assert_eq!(diagnostics.acls[0].decision_origin, "DEFAULT");
        assert_eq!(diagnostics.acls[0].effect, "ALLOW");
        assert_eq!(diagnostics.sources.len(), 1);
        assert!(!diagnostics.sources[0].selected);
        assert_eq!(diagnostics.sources[0].selection_mode, "EXPLICIT");
        assert_eq!(
            diagnostics.sources[0].selection_failure.as_deref(),
            Some("MODEL_DEFAULT_MISSING")
        );
        assert_eq!(diagnostics.sources[0].source_id, None);
        assert_eq!(diagnostics.sources[0].total_count, 1);
        assert_eq!(diagnostics.sources[0].eligible_count, 1);
        assert_eq!(diagnostics.sources[0].protocol_match_count, 0);

        let empty_config = ModelSourceConfig::explicit(Vec::new());
        let empty_preview = router
            .app_state
            .admin()
            .model
            .preview_model_source_config_replacement(router.model_id, empty_config.clone())
            .await
            .expect("explicit empty Source Config should preview through Admin");
        router
            .app_state
            .admin()
            .model
            .apply_model_source_config_replacement(
                router.model_id,
                empty_config,
                empty_preview.public_name_impact.contract_version(),
                empty_preview.state_fingerprint,
            )
            .await
            .expect("explicit empty Source Config should publish through Admin");
        let request_id = assert_configuration_failure(
            router
                .send(&fixture, false, &fixture.request.downstream)
                .await,
        )
        .await;
        router.app_state.flush_request_records().await;
        RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
            .await
            .expect("empty explicit Source failure should persist by canonical request ID");

        let source_config = ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
            source_id: alternate_source.id,
            is_default: true,
        }]);
        let source_config_preview = router
            .app_state
            .admin()
            .model
            .preview_model_source_config_replacement(router.model_id, source_config.clone())
            .await
            .expect("explicit default Source should preview through Admin");
        router
            .app_state
            .admin()
            .model
            .apply_model_source_config_replacement(
                router.model_id,
                source_config,
                source_config_preview.public_name_impact.contract_version(),
                source_config_preview.state_fingerprint,
            )
            .await
            .expect("explicit default Source should apply through Admin");
        let source_revision = router.current_source_revision(alternate_source.id).await;
        router
            .app_state
            .admin()
            .provider
            .update_source(
                router.provider_id,
                alternate_source.id,
                UpstreamSourceUpdateInput {
                    expected_revision: source_revision,
                    reported_cost_profile: None,
                    base_url: None,
                    use_proxy: None,
                    chat_completions_enabled: None,
                    chat_completions_path_override: None,
                    embeddings_enabled: None,
                    embeddings_path_override: None,
                    rerank_enabled: None,
                    rerank_path_override: None,
                    is_enabled: Some(false),
                },
            )
            .await
            .expect("explicit default Source should disable through Admin");
        let request_id = assert_configuration_failure(
            router
                .send(&fixture, false, &fixture.request.downstream)
                .await,
        )
        .await;
        router.app_state.flush_request_records().await;
        RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
            .await
            .expect("disabled explicit Source failure should persist by canonical request ID");

        let source_delete = router
            .app_state
            .admin()
            .provider
            .preview_source_impact(
                router.provider_id,
                alternate_source.id,
                SourceImpactAction::Delete,
            )
            .await
            .expect("alternate Source deletion should preview");
        router
            .app_state
            .admin()
            .provider
            .apply_source_deletion(
                router.provider_id,
                alternate_source.id,
                source_delete
                    .public_name_impact
                    .as_ref()
                    .expect("Source deletion preview must include public-name impact")
                    .contract_version(),
                source_delete
                    .state_fingerprint
                    .expect("Source deletion preview must include a fingerprint"),
            )
            .await
            .expect("alternate Source should delete through Admin");
        let request_id = assert_configuration_failure(
            router
                .send(&fixture, false, &fixture.request.downstream)
                .await,
        )
        .await;
        router.app_state.flush_request_records().await;
        RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
            .await
            .expect("deleted explicit Source failure should persist by canonical request ID");

        assert!(
            upstream.requests().await.is_empty(),
            "explicit scope failures must never penetrate the Provider default or retry"
        );
        upstream.shutdown().await;
    });
}

#[test]
fn unconsumed_transform_terminal_times_out_after_snapshot_without_double_finish() {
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
            .replace_default_source_profile(&upstream.base_url, UpstreamProfileType::Gemini)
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
            .wait_for_record_for_source(source_id, RequestRecordStatus::Error)
            .await;
        assert_eq!(log.request_id, request_id);
        assert_eq!(log.error_code.as_deref(), Some("upstream_timeout_error"));
        assert_eq!(log.terminal_stage, ExecutionStage::DownstreamSend);
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("unconsumed transform terminal diagnostics should query");
        let stream_summary = diagnostics
            .transform_segments
            .iter()
            .find(|segment| segment.segment == "STREAM_RESPONSE")
            .expect("transform rejection snapshot must precede terminal delivery");
        assert_eq!(stream_summary.highest_outcome, "EXPLICIT_REJECT");
        let stream_issues = diagnostics
            .transform_issues
            .iter()
            .filter(|issue| issue.segment == "STREAM_RESPONSE")
            .collect::<Vec<_>>();
        assert_eq!(stream_issues.len(), 1);
        assert_eq!(
            stream_issues[0].failure_origin.as_deref(),
            Some("TARGET_CAPABILITY")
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
            produced_events[0].data["error"]["code"],
            "unsupported_capability_error"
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
                log.source_id,
                Some(router.source_id),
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
fn direct_execution_source_endpoint_is_normalized_at_terminal_write_before_request() {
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
        let legacy_endpoint = format!(
            "  {}/v1///  ",
            upstream.base_url.replacen("http://", "HTTP://", 1)
        );
        router
            .update_source_operation(UpdateUpstreamSourceData {
                base_url: Some(legacy_endpoint.clone()),
                use_proxy: None,
                is_enabled: None,
                is_default: None,
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            })
            .await;

        let normalized_endpoint = format!("{}/v1", upstream.base_url);
        assert_eq!(
            cyder_database::provider::ProviderRepository::get_by_id(
                &router.app_state.database(),
                router.provider_id
            )
            .await
            .expect("provider should remain persisted")
            .upstream_sources[0]
                .base_url,
            normalized_endpoint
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
