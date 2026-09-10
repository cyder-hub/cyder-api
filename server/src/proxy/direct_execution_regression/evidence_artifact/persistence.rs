use super::*;

#[test]
fn authenticated_malformed_request_persists_one_parse_error_record() {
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
        let mut malformed_fixture = fixture.clone();
        malformed_fixture
            .downstream_path
            .push_str("?token=parse-secret&view=full");

        let response = router
            .send_malformed_generation_body(&malformed_fixture)
            .await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("parse error response body should read");
        let body: Value =
            serde_json::from_slice(&body).expect("parse error response should be JSON");
        wait_for_artifact_success(&router.app_state, 2).await;
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("invalid_request_error")
        );
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("authenticated parse failure should persist a RequestRecord");
        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(record.terminal_stage, ExecutionStage::Parse);
        assert_eq!(record.visibility, ResponseVisibility::NotVisible);
        assert_eq!(record.operation, RequestOperation::Generation);
        assert_eq!(record.stream_mode, RequestStreamMode::Unknown);
        assert_eq!(record.downstream_route_id, "OPENAI_CHAT_COMPLETIONS");
        assert_eq!(record.error_code.as_deref(), Some("invalid_request_error"));
        assert_eq!(record.error_http_status, Some(400));
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(record.downstream_http_status, Some(400));
        assert!(record.timeout_phase.is_none());
        assert!(record.retry_after_seconds.is_none());
        let error_summary = record
            .error_summary
            .as_deref()
            .expect("parse error should persist a client-safe summary");
        assert!(!error_summary.contains("{not-json"));
        assert!(!error_summary.chars().any(char::is_control));
        assert_eq!(record.error_summary_truncated, Some(false));
        assert_eq!(
            record.error_summary_original_bytes,
            Some(error_summary.len() as i64)
        );
        assert!(record.provider_id.is_none());
        assert!(record.upstream_request_target.is_none());
        assert!(record.upstream_request_sent_after_ms.is_none());
        assert!(record.upstream_response_headers_after_ms.is_none());
        assert!(record.upstream_first_body_chunk_after_ms.is_none());
        assert!(record.first_response_body_after_ms.is_none());
        assert!(record.first_token_after_ms.is_none());
        assert!(upstream.requests().await.is_empty());
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("parse failure Artifact metadata should query");
        assert_eq!(artifacts.len(), 2);
        assert_eq!(
            artifacts[0].initial_manifest.artifact_kind(),
            cyder_domain::request_evidence::ArtifactKindV4::DownstreamRequest
        );
        assert_eq!(
            artifacts[1].initial_manifest.artifact_kind(),
            cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
        );
        upstream.shutdown().await;
    });
}

#[test]
fn authentication_failure_does_not_create_request_record() {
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
        let uri = fixture
            .downstream_path
            .replace("$REQUESTED_MODEL", &router.requested_model());

        let response = router
            .send_raw_method(
                Method::POST,
                uri,
                Some(render_value(
                    &fixture.request.downstream,
                    &router.requested_model(),
                )),
                None,
            )
            .await;

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let request_id = response
            .headers()
            .get(&X_REQUEST_ID)
            .and_then(|value| value.to_str().ok())
            .expect("authentication error should include the canonical request id")
            .to_string();
        uuid::Uuid::parse_str(&request_id).expect("canonical request id should be a UUID");
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("authentication error response should read");
        router.app_state.flush_request_records().await;
        assert!(
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id,)
                .await
                .is_err(),
            "authentication failures are outside the RequestRecord boundary"
        );
        assert!(upstream.requests().await.is_empty());
        let artifact = router.app_state.artifact_writer().runtime_snapshot();
        assert_eq!(artifact.success_total, 0);
        assert_eq!(artifact.failure_total, 0);
        assert_eq!(artifact.queue_depth, 0);
        upstream.shutdown().await;
    });
}

#[test]
fn cost_analysis_projection_failure_never_changes_proxy_status_body_or_request_record() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let original = serde_json::to_vec(&fixture.non_stream.upstream_response).unwrap();
        let upstream = TestUpstream::spawn(ScriptedReply::Raw {
            status: StatusCode::OK,
            content_type: Some("application/json".to_string()),
            content_encoding: None,
            body: original.clone(),
        })
        .await;
        let failure_database = context.clone();
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        failure_database
            .execute_sqlite_batch(
                "DROP TABLE cost_analysis_measure_projection;
                 DROP TABLE cost_analysis_request_projection;",
            )
            .await
            .expect("Cost Analysis projection tables should drop for failure injection");

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("proxy body must remain readable when Cost Analysis fails");
        assert_eq!(body.as_ref(), original.as_slice());
        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert!(record.error_code.is_none());
        assert_eq!(record.upstream_http_status, Some(200));
        assert_eq!(upstream.requests().await.len(), 1);
        assert_eq!(
            router
                .app_state
                .evidence_writer()
                .snapshot()
                .notification_failed,
            1,
            "projection failure is a post-commit notification failure only"
        );
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn same_wire_non_stream_missing_usage_persists_degraded_observation() {
    const PRIVATE_TEXT: &str = "missing-usage-private-response-text";
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn_json(
            StatusCode::OK,
            json!({
                "id":"chatcmpl_missing_usage",
                "object":"chat.completion",
                "created":1,
                "model":"openai-model",
                "choices":[{
                    "index":0,
                    "message":{"role":"assistant","content":PRIVATE_TEXT},
                    "finish_reason":"stop"
                }]
            }),
        )
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("missing-usage response should read");
        assert!(String::from_utf8_lossy(&body).contains(PRIVATE_TEXT));
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &log.request_id,
        )
        .await
        .expect("missing-usage diagnostics should query");
        assert!(
            diagnostics
                .transform_segments
                .iter()
                .all(|segment| segment.segment != "NON_STREAM_RESPONSE"),
            "same-wire missing Usage belongs to the UsageFact observer"
        );
        assert!(
            diagnostics
                .events
                .iter()
                .any(|event| { event.kind.as_str() == "USAGE_OBSERVATION_DEGRADED" })
        );
        assert!(diagnostics.usage.iter().any(|usage| {
            usage.reason == cyder_domain::usage::UsageIssueReason::ExpectedFieldMissing.as_str()
        }));
        assert!(!format!("{:?}{:?}", diagnostics.events, diagnostics.usage).contains(PRIVATE_TEXT));
        assert_eq!(upstream.requests().await.len(), 1);
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn cross_wire_non_stream_minor_loss_is_persisted_without_payload() {
    const PRIVATE_SIGNATURE: &str = "non-stream-private-thinking-signature";
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI downstream to Anthropic target fixture");
    run_case(
        "non-stream-response-minor-loss",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({
                    "id":"msg_non_stream_loss",
                    "type":"message",
                    "role":"assistant",
                    "content":[
                        {"type":"thinking","thinking":"reasoning","signature":PRIVATE_SIGNATURE},
                        {"type":"text","text":"public answer"}
                    ],
                    "model":"anthropic-model",
                    "stop_reason":"end_turn",
                    "stop_sequence":null,
                    "usage":{"input_tokens":11,"output_tokens":7}
                }),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("minor-loss response should read");
            assert!(!String::from_utf8_lossy(&body).contains(PRIVATE_SIGNATURE));
            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &log.request_id,
            )
            .await
            .expect("minor-loss response diagnostics should query");
            let response_summary = diagnostics
                .transform_segments
                .iter()
                .find(|segment| segment.segment == "NON_STREAM_RESPONSE")
                .expect("minor loss should persist a response summary");
            assert_eq!(response_summary.highest_outcome, "OBSERVATION_DEGRADED");
            let issues = diagnostics
                .transform_issues
                .iter()
                .filter(|issue| issue.segment == "NON_STREAM_RESPONSE")
                .collect::<Vec<_>>();
            assert!(!issues.is_empty());
            assert!(issues.iter().all(|issue| issue.failure_origin.is_none()));
            assert!(
                issues
                    .iter()
                    .any(|issue| issue.semantic_unit == "REASONING_CONTENT"
                        && issue.outcome == "CONTROLLED_LOSS_MINOR")
            );
            assert!(issues.iter().any(|issue| issue.semantic_unit == "USAGE"
                && issue.outcome == "OBSERVATION_DEGRADED"
                && issue.action == "DROP"
                && issue.reason_code == "UPSTREAM_USAGE_MISSING"));
            assert!(
                !format!(
                    "{:?}{:?}",
                    diagnostics.transform_segments, diagnostics.transform_issues
                )
                .contains(PRIVATE_SIGNATURE)
            );
            assert_eq!(upstream.requests().await.len(), 1);
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn cross_wire_non_stream_target_reject_is_persisted_after_one_upstream_call() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI downstream to Gemini target fixture");
    run_case(
        "non-stream-response-target-reject",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({
                    "responseId":"gemini_media_reject",
                    "candidates":[{
                        "index":0,
                        "content":{"role":"model","parts":[{
                            "inlineData":{"mimeType":"audio/wav","data":"AA=="}
                        }]},
                        "finishReason":"STOP"
                    }],
                    "usageMetadata":{
                        "promptTokenCount":1,
                        "candidatesTokenCount":2,
                        "totalTokenCount":3
                    }
                }),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let request_id = assert_downstream_request_identity(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("target rejection response should read");
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("target rejection RequestRecord should persist");
            assert_eq!(record.terminal_stage, ExecutionStage::Capability);
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("target rejection diagnostics should query");
            let response_summary = diagnostics
                .transform_segments
                .iter()
                .find(|segment| segment.segment == "NON_STREAM_RESPONSE")
                .expect("target rejection should persist a response summary");
            assert_eq!(response_summary.highest_outcome, "EXPLICIT_REJECT");
            let issues = diagnostics
                .transform_issues
                .iter()
                .filter(|issue| issue.segment == "NON_STREAM_RESPONSE")
                .collect::<Vec<_>>();
            assert_eq!(issues.len(), 1);
            assert_eq!(issues[0].outcome, "EXPLICIT_REJECT");
            assert_eq!(issues[0].action, "REJECT");
            assert_eq!(
                issues[0].failure_origin.as_deref(),
                Some("TARGET_CAPABILITY")
            );
            assert_eq!(upstream.requests().await.len(), 1);
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn request_transform_explicit_reject_persists_before_zero_upstream_calls() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Responses)
        .expect("Responses same-wire fixture");
    run_case(
        "request-transform-explicit-reject",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();
            let mut request = fixture.request.downstream.clone();
            request["store"] = json!(true);

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let request_id = assert_downstream_request_identity(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("request Transform rejection response should read");
            assert!(upstream.requests().await.is_empty());
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("request Transform rejection should persist RequestRecord");
            assert_eq!(record.terminal_stage, ExecutionStage::Parse);
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("request Transform rejection diagnostics should query");
            let request_summary = diagnostics
                .transform_segments
                .iter()
                .find(|segment| segment.segment == "REQUEST")
                .expect("explicit reject should persist a Request summary");
            assert_eq!(request_summary.highest_outcome, "EXPLICIT_REJECT");
            let request_issues = diagnostics
                .transform_issues
                .iter()
                .filter(|issue| issue.segment == "REQUEST")
                .collect::<Vec<_>>();
            assert_eq!(request_issues.len(), 1);
            assert_eq!(request_issues[0].outcome, "EXPLICIT_REJECT");
            assert_eq!(request_issues[0].action, "REJECT");
            assert_eq!(
                request_issues[0].failure_origin.as_deref(),
                Some("DOWNSTREAM_INPUT")
            );
            assert!(diagnostics.transform_segments.iter().all(|segment| {
                segment.segment != "NON_STREAM_RESPONSE" && segment.segment != "STREAM_RESPONSE"
            }));
            assert!(diagnostics.transform_issues.iter().all(|issue| {
                issue.segment != "NON_STREAM_RESPONSE" && issue.segment != "STREAM_RESPONSE"
            }));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn request_patch_four_layers_record_actual_application_and_override_order() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        const SOURCE_HEADER_VALUE: &str = "source-layer-private-value";
        const MODEL_HEADER_VALUE: &str = "model-layer-private-value";
        const SUFFIX_QUERY_VALUE: &str = "suffix-private-value";
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let one_rule = |model_id, suffix: Option<&str>, placement, target: &str, value| {
            RequestPatchVariantInput {
                source_id: router.source_id,
                model_id,
                suffix: suffix.map(str::to_string),
                enabled: true,
                expose_in_models: false,
                rules: vec![RequestPatchRuleInput {
                    placement,
                    target: target.to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(value)),
                    description: Some("four-layer diagnostic private description".to_string()),
                }],
            }
        };
        let source_base = router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                router.source_id,
                one_rule(
                    None,
                    None,
                    RequestPatchPlacement::Header,
                    "x-r43-layer",
                    json!(SOURCE_HEADER_VALUE),
                ),
            )
            .await
            .expect("Source base Variant should create");
        let model_base = router
            .app_state
            .admin()
            .request_patch
            .create_model_source_variant(
                router.model_id,
                router.source_id,
                one_rule(
                    Some(router.model_id),
                    None,
                    RequestPatchPlacement::Header,
                    "X-R43-Layer",
                    json!(MODEL_HEADER_VALUE),
                ),
            )
            .await
            .expect("Model base Variant should create");
        let source_suffix = router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                router.source_id,
                one_rule(
                    None,
                    Some("four"),
                    RequestPatchPlacement::Query,
                    "r43",
                    json!(SUFFIX_QUERY_VALUE),
                ),
            )
            .await
            .expect("Source suffix Variant should create");
        let model_suffix = router
            .app_state
            .admin()
            .request_patch
            .create_model_source_variant(
                router.model_id,
                router.source_id,
                one_rule(
                    Some(router.model_id),
                    Some("four"),
                    RequestPatchPlacement::Body,
                    "/temperature",
                    json!(0.25),
                ),
            )
            .await
            .expect("Model suffix Variant should create");

        let requested_model = format!("{}-four", router.requested_model());
        let uri = fixture
            .downstream_path
            .replace("$REQUESTED_MODEL", &requested_model);
        let response = router
            .send_raw_post(
                uri,
                render_value(&fixture.request.downstream, &requested_model),
                fixture.downstream_auth,
            )
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = canonical_request_id(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("four-layer Patch response should be readable");
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1);
        assert_eq!(
            captured[0]
                .headers
                .get("x-r43-layer")
                .and_then(|value| value.to_str().ok()),
            Some(MODEL_HEADER_VALUE)
        );
        assert!(
            captured[0]
                .query
                .as_deref()
                .is_some_and(|query| query.contains("r43=suffix-private-value"))
        );
        let upstream_body: Value = serde_json::from_slice(&captured[0].body)
            .expect("four-layer upstream request should be JSON");
        assert_eq!(upstream_body["temperature"], json!(0.25));

        router.app_state.flush_request_records().await;
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("four-layer Patch diagnostics should persist");
        assert_eq!(diagnostics.patch_evaluations.len(), 1);
        let evaluation = &diagnostics.patch_evaluations[0];
        assert!(evaluation.executable);
        assert_eq!(evaluation.relevant_layer_count, 4);
        assert_eq!(evaluation.applied_count, 3);
        assert_eq!(evaluation.overridden_count, 1);
        assert_eq!(evaluation.conflict_count, 0);
        assert!(evaluation.failure_kind.is_none());
        assert_eq!(diagnostics.patch_layers.len(), 4);
        for (variant_id, origin, expected_status) in [
            (source_base.variant.id, "SOURCE_BASE", "OVERRIDDEN"),
            (model_base.variant.id, "MODEL_BASE", "EFFECTIVE"),
            (source_suffix.variant.id, "SOURCE_SUFFIX", "EFFECTIVE"),
            (model_suffix.variant.id, "MODEL_SUFFIX", "EFFECTIVE"),
        ] {
            let layer = diagnostics
                .patch_layers
                .iter()
                .find(|layer| layer.variant_id == variant_id)
                .expect("each relevant layer should persist");
            assert_eq!(layer.origin, origin);
            assert_eq!(layer.status, expected_status);
            assert_eq!(layer.rule_count, 1);
            assert!(layer.enabled);
            assert!(!layer.tombstone);
        }
        assert_eq!(diagnostics.patch_rules.len(), 4);
        for (version_id, rule_ordinal, origin, order) in [
            (
                model_base.rules[0].version_id,
                model_base.rules[0].ordinal,
                "MODEL_BASE",
                1,
            ),
            (
                source_suffix.rules[0].version_id,
                source_suffix.rules[0].ordinal,
                "SOURCE_SUFFIX",
                2,
            ),
            (
                model_suffix.rules[0].version_id,
                model_suffix.rules[0].ordinal,
                "MODEL_SUFFIX",
                3,
            ),
        ] {
            let rule = diagnostics
                .patch_rules
                .iter()
                .find(|rule| rule.version_id == version_id && rule.rule_ordinal == rule_ordinal)
                .expect("each applied Rule should persist");
            assert_eq!(rule.disposition, "APPLIED");
            assert_eq!(rule.origin, origin);
            assert_eq!(rule.application_order, Some(order));
            assert!(rule.effective_version_id.is_none());
            assert!(rule.effective_rule_ordinal.is_none());
        }
        let overridden = diagnostics
            .patch_rules
            .iter()
            .find(|rule| {
                rule.version_id == source_base.rules[0].version_id
                    && rule.rule_ordinal == source_base.rules[0].ordinal
            })
            .expect("overridden Source base Rule should persist");
        assert_eq!(overridden.disposition, "OVERRIDDEN");
        assert_eq!(overridden.origin, "SOURCE_BASE");
        assert!(overridden.application_order.is_none());
        assert_eq!(
            overridden.effective_version_id,
            Some(model_base.rules[0].version_id)
        );
        assert_eq!(
            overridden.effective_rule_ordinal,
            Some(model_base.rules[0].ordinal)
        );
        assert!(diagnostics.patch_conflicts.is_empty());
        assert!(diagnostics.truncations.is_empty());
        for private in [
            SOURCE_HEADER_VALUE,
            MODEL_HEADER_VALUE,
            SUFFIX_QUERY_VALUE,
            "four-layer diagnostic private description",
        ] {
            assert!(
                diagnostics
                    .events
                    .iter()
                    .all(|event| !event.summary.contains(private))
            );
            assert!(
                diagnostics
                    .patch_rules
                    .iter()
                    .all(|rule| !rule.target.contains(private))
            );
        }
        upstream.shutdown().await;
    });
}

#[test]
fn credential_query_patch_reaches_upstream_but_request_record_redacts_it() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        const PATCH_QUERY_SECRET: &str = "patch-query-secret-marker";
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let patch_variant = router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                router.source_id,
                RequestPatchVariantInput {
                    source_id: router.source_id,
                    model_id: None,
                    suffix: Some("tool-use-v2".to_string()),
                    enabled: true,
                    expose_in_models: false,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Query,
                        target: "token".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!(PATCH_QUERY_SECRET))),
                        description: Some("transient query regression".to_string()),
                    }],
                },
            )
            .await
            .expect("query patch should create");

        let requested_model = format!("{}-tool-use-v2", router.requested_model());
        let uri = fixture
            .downstream_path
            .replace("$REQUESTED_MODEL", &requested_model);
        let response = router
            .send_raw_post(
                uri,
                render_value(&fixture.request.downstream, &requested_model),
                fixture.downstream_auth,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = canonical_request_id(&response);
        let _ = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("successful response body");
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1);
        assert!(
            captured[0]
                .query
                .as_deref()
                .is_some_and(|query| query.contains(PATCH_QUERY_SECRET)),
            "fixture must prove the raw query patch reached the selected upstream"
        );
        assert_eq!(
            captured[0]
                .headers
                .get("authorization")
                .and_then(|value| value.to_str().ok()),
            Some("Bearer provider-baseline-secret"),
            "provider credential must remain platform-owned"
        );

        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("flushed RequestRecord should exist");
        assert_eq!(record.resolved_patch_suffix.as_deref(), Some("tool-use-v2"));
        assert_eq!(
            record.base_requested_model_name.as_deref(),
            Some(router.requested_model().as_str())
        );
        let upstream_target = record
            .upstream_request_target
            .as_deref()
            .expect("materialized upstream request target should persist");
        assert!(!upstream_target.contains(PATCH_QUERY_SECRET));
        assert!(upstream_target.contains("token=%5BREDACTED%5D"));
        assert!(!upstream_target.contains(PROVIDER_SECRET));
        assert!(!upstream_target.contains(&router.downstream_key));
        assert_eq!(record.provider_key_prefix.as_deref(), Some("prov"));
        assert_eq!(record.provider_key_last4.as_deref(), Some("cret"));
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("query Patch diagnostics should persist");
        assert_eq!(diagnostics.patch_evaluations.len(), 1);
        let evaluation = &diagnostics.patch_evaluations[0];
        assert_eq!(evaluation.source_id, router.source_id);
        assert_eq!(evaluation.model_id, Some(router.model_id));
        assert_eq!(evaluation.suffix.as_deref(), Some("tool-use-v2"));
        assert!(evaluation.executable);
        assert_eq!(evaluation.relevant_layer_count, 1);
        assert_eq!(evaluation.applied_count, 1);
        assert_eq!(evaluation.overridden_count, 0);
        assert_eq!(evaluation.conflict_count, 0);
        assert!(evaluation.failure_kind.is_none());
        assert_eq!(diagnostics.patch_layers.len(), 1);
        assert_eq!(
            diagnostics.patch_layers[0].variant_id,
            patch_variant.variant.id
        );
        assert_eq!(diagnostics.patch_layers[0].origin, "SOURCE_SUFFIX");
        assert_eq!(diagnostics.patch_layers[0].status, "EFFECTIVE");
        assert_eq!(diagnostics.patch_layers[0].rule_count, 1);
        assert!(diagnostics.patch_layers[0].enabled);
        assert!(!diagnostics.patch_layers[0].tombstone);
        assert_eq!(diagnostics.patch_rules.len(), 1);
        let rule = &diagnostics.patch_rules[0];
        assert_eq!(rule.disposition, "APPLIED");
        assert_eq!(rule.variant_id, patch_variant.variant.id);
        assert_eq!(rule.version_id, patch_variant.rules[0].version_id);
        assert_eq!(rule.rule_ordinal, patch_variant.rules[0].ordinal);
        assert_eq!(rule.origin, "SOURCE_SUFFIX");
        assert_eq!(rule.placement, RequestPatchPlacement::Query);
        assert_eq!(rule.target, "token");
        assert_eq!(rule.action, RequestPatchOperation::Set);
        assert_eq!(rule.application_order, Some(1));
        assert!(rule.effective_version_id.is_none());
        assert!(rule.effective_rule_ordinal.is_none());
        assert!(diagnostics.patch_conflicts.is_empty());
        assert!(diagnostics.truncations.is_empty());
        assert!(
            diagnostics
                .events
                .iter()
                .all(|event| !event.summary.contains(PATCH_QUERY_SECRET))
        );
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_regression_non_stream_request_response_usage_and_log_golden() {
    for (name, fixture) in generation_evidence_fixtures() {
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
            assert_eq!(
                response.status().as_u16(),
                fixture.non_stream.downstream_status,
                "{name}: downstream status"
            );
            assert!(
                response
                    .headers()
                    .get(CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(
                        |value| value.starts_with(&fixture.non_stream.downstream_content_type)
                    ),
                "{name}: downstream content type"
            );
            let request_id = assert_downstream_request_identity(&response);
            assert!(
                response.headers().get("retry-after").is_none(),
                "{name}: provider Retry-After must not pass through"
            );
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let actual: Value = serde_json::from_slice(&body).unwrap_or_else(|error| {
                panic!(
                    "{name}: downstream JSON: {error}; body={}",
                    String::from_utf8_lossy(&body)
                )
            });
            assert_eq!(
                normalized(actual),
                normalized(fixture.non_stream.downstream_response.clone()),
                "{name}: downstream response"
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
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("non-stream golden should persist one RequestRecord");
            assert_eq!(
                record.request_id, request_id,
                "{name}: response and persisted canonical request id"
            );
            assert_eq!(record.status, RequestRecordStatus::Success);
            assert_eq!(record.stream_mode, RequestStreamMode::NonStreaming);
            assert_request_record_common(&router, &fixture, &record);
            assert_request_record_timing_order(&record);
            assert_eq!(record.upstream_http_status, Some(200));
            assert_initial_cost_evidence(
                &router.app_state,
                &record,
                RatingStatus::NotBillable,
                ReportedCostProfile::None,
                ReportedCostState::Absent,
                name,
            )
            .await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn persisted_record_sink_receives_the_canonical_request_id() {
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
        let sink = Arc::new(RecordingPersistedSink::default());
        let persisted_sink: Arc<dyn RequestRecordPersistedSink> = sink.clone();
        router
            .app_state
            .test_persisted_sink()
            .install_observer(persisted_sink);

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("successful response body should be consumed before persistence assertion");
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("RequestRecord should be queryable by its canonical request id");
        assert_eq!(
            record.requested_model_name.as_deref(),
            Some(router.requested_model().as_str())
        );
        assert_eq!(
            record.base_requested_model_name,
            record.requested_model_name
        );
        assert_eq!(record.provider_id, Some(router.provider_id));
        assert_eq!(
            record.provider_key.as_deref(),
            Some(router.provider_key.as_str())
        );
        assert_eq!(
            record.provider_name.as_deref(),
            Some(router.provider_name.as_str())
        );
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(
            record.model_name.as_deref(),
            Some(router.model_name.as_str())
        );
        assert_eq!(record.real_model_name.as_deref(), Some(UPSTREAM_MODEL));
        assert_eq!(record.model_kind, Some(ModelKind::Chat));
        assert_eq!(record.source_id, Some(router.source_id));
        assert_eq!(record.source_profile_type, Some(fixture.profile_type));
        assert_eq!(
            record.source_selection_reason.as_deref(),
            Some("protocol_match")
        );
        assert_eq!(record.provider_key_id, Some(router.provider_key_id));
        assert_eq!(record.provider_key_prefix.as_deref(), Some("prov"));
        assert_eq!(record.provider_key_last4.as_deref(), Some("cret"));
        assert_eq!(record.upstream_http_status, Some(200));
        assert!(
            record
                .upstream_request_target
                .as_deref()
                .is_some_and(|url| url.ends_with("/v1/chat/completions"))
        );
        let sent = record
            .upstream_request_sent_after_ms
            .expect("successful request should record upstream send timing");
        let headers = record
            .upstream_response_headers_after_ms
            .expect("successful request should record upstream response headers timing");
        let upstream_body = record
            .upstream_first_body_chunk_after_ms
            .expect("successful request should record first upstream body timing");
        let downstream_body = record
            .first_response_body_after_ms
            .expect("successful request should record first downstream body timing");
        assert!(sent <= headers);
        assert!(headers <= upstream_body);
        assert!(sent <= downstream_body);
        assert!(upstream_body <= record.total_duration_ms);
        assert!(downstream_body <= record.total_duration_ms);
        assert!(record.first_token_after_ms.is_none());
        assert!(record.error_code.is_none());

        cyder_database::provider::ProviderRepository::delete(
            &router.app_state.database(),
            router.provider_id,
        )
        .await
        .expect("provider fixture should delete after RequestRecord persistence");
        let after_provider_delete =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("RequestRecord snapshots must survive provider configuration deletion");
        assert_eq!(after_provider_delete.provider_key, record.provider_key);
        assert_eq!(after_provider_delete.provider_name, record.provider_name);
        assert_eq!(after_provider_delete.model_name, record.model_name);
        assert_eq!(
            after_provider_delete.upstream_request_target,
            record.upstream_request_target
        );
        assert_eq!(
            after_provider_delete.provider_key_prefix,
            record.provider_key_prefix
        );
        assert_eq!(
            after_provider_delete.provider_key_last4,
            record.provider_key_last4
        );
        let contexts = sink.contexts.lock().await;

        assert_eq!(
            contexts.as_slice(),
            &[RequestRecordPersistedContext {
                request_record_id: record.internal_record_id(),
                request_id,
                api_key_id: record.api_key_id,
                completed_at: record.completed_at,
                credit_account: None,
                final_error_stage: None,
                response_visibility: ResponseVisibility::HeadersCommitted,
            }]
        );
        upstream.shutdown().await;
    });
}

#[test]
fn gemini_materialized_image_response_persists_exact_output_count() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .expect("native Gemini target fixture");
    run_case(
        "gemini-materialized-image-output-count",
        move |context| async move {
            let mut upstream_body = fixture.non_stream.upstream_response.clone();
            upstream_body
                .pointer_mut("/candidates/0/content/parts")
                .and_then(Value::as_array_mut)
                .expect("Gemini fixture candidate parts")
                .push(json!({
                    "inlineData": {
                        "mimeType": "image/png",
                        "data": "aW1hZ2U="
                    }
                }));
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_body).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), StatusCode::OK);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Gemini image response should drain");

            let record = router.wait_for_record(RequestRecordStatus::Success).await;
            let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                record.internal_record_id(),
            )
            .await
            .expect("Gemini image UsageFact should load")
            .expect("a dispatched image generation must retain one UsageFact");
            assert_eq!(
                fact.meters().get(UsageMeter::ImageOutputCount),
                UsageValue::known(1, UsageEvidenceSource::DerivedExact).unwrap(),
            );
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.shutdown().await;
        },
    );
}

#[test]
fn unknown_extractor_and_invalid_gemini_action_paths_do_not_create_request_records() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("task-5-no-record-boundary", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let cases = [
            (
                Method::GET,
                "/openai/v1/not-a-route".to_string(),
                None,
                Some(DownstreamAuth::Bearer),
                StatusCode::NOT_FOUND,
            ),
            (
                Method::GET,
                "/openai/v1/models?invalid=%00".to_string(),
                None,
                Some(DownstreamAuth::Bearer),
                StatusCode::BAD_REQUEST,
            ),
            (
                Method::POST,
                format!(
                    "/gemini/v1beta/models/{}:unsupported?key={}",
                    router.requested_model(),
                    router.downstream_key
                ),
                Some(json!({})),
                Some(DownstreamAuth::Bearer),
                StatusCode::BAD_REQUEST,
            ),
        ];

        for (method, path, body, auth, expected_status) in cases {
            let response = router.send_raw_method(method, path, body, auth).await;
            assert_eq!(response.status(), expected_status);
            let request_id = canonical_request_id(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("boundary rejection response should be readable");
            router.app_state.flush_request_records().await;
            assert!(
                RequestRecordRepository::get_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .is_err(),
                "pre-authentication route and extractor failures must not persist RequestRecord"
            );
        }
        assert!(upstream.requests().await.is_empty());
        upstream.shutdown().await;
    });
}

#[test]
fn upstream_stream_body_limit_rejects_the_crossing_record_as_one_unit() {
    const LIMIT: usize = 1_048_576;
    const CROSSING_PREFIX_BYTES: usize = 5;
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let mut raw = events_to_sse_bytes(&[fixture.cancellation.first_upstream_event.clone()]);
        append_comment_records_to_total_len(&mut raw, LIMIT - CROSSING_PREFIX_BYTES);
        let expected_artifact = raw.clone();
        raw.extend_from_slice(b"data: [DONE]\n\n");
        let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
            content_encoding: None,
            chunks: vec![raw],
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
        let mut body = response.into_body().into_data_stream();
        while timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("body-limit response should terminate")
            .is_some()
        {}
        let record = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(record.terminal_stage, ExecutionStage::UpstreamResponse);
        assert_eq!(
            record.error_code.as_deref(),
            Some("upstream_response_error")
        );
        assert_stream_failure_retains_usage_fact(&router, &record, "upstream stream body limit")
            .await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::BodyLimitExceeded),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ExecutionInterrupted),
        )
        .await;
        assert_eq!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::UpstreamResponse,
            )
            .await,
            Bytes::from(expected_artifact)
        );
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_model_default_selection_reason_is_persisted_after_flush() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: responses_target_golden().non_stream_response,
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let model_default_source = router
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
            .expect("model default Source should be created through Admin");
        let source_config = ModelSourceConfig::explicit(vec![ModelSourceBindingInput {
            source_id: model_default_source.id,
            is_default: true,
        }]);
        let source_config_preview = router
            .app_state
            .admin()
            .model
            .preview_model_source_config_replacement(router.model_id, source_config.clone())
            .await
            .expect("model Source Config should preview through Admin");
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
            .expect("model Source Config should apply through Admin");

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("model default response should be consumed");
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/v1/responses");
        let log = router
            .wait_for_record_for_source(model_default_source.id, RequestRecordStatus::Success)
            .await;
        assert_eq!(
            log.source_selection_reason.as_deref(),
            Some("model_default_transform")
        );
        upstream.shutdown().await;
    });
}

#[test]
fn unprofiled_openai_compatible_stream_ignores_usage_cost_and_persists_token_usage() {
    assert_openai_compatible_terminal_choice_usage(
        "deepseek-openai-compatible-terminal-choice-usage",
        json!({
        "id": "7941a849-bf91-425f-b10e-027ea766bd93",
        "object": "chat.completion.chunk",
        "created": 1787535997,
        "model": "deepseek-v4-flash",
        "system_fingerprint": "a26a7955944dc5c60445bff77fac9c8e",
        "choices": [{
            "index": 0,
            "delta": {"content": "", "reasoning_content": null},
            "logprobs": null,
            "finish_reason": "stop"
        }],
        "usage": {
            "prompt_tokens": 91,
            "completion_tokens": 98,
            "total_tokens": 189,
            "cost": 999.99,
            "cost_details": {"upstream_inference_cost": 999.99},
            "prompt_tokens_details": {"cached_tokens": 0},
            "completion_tokens_details": {"reasoning_tokens": 88},
            "prompt_cache_hit_tokens": 0,
            "prompt_cache_miss_tokens": 91
        }
        }),
        ReportedCostProfile::None,
        ReportedCostState::Absent,
        91,
        98,
        88,
    );
}

#[test]
fn openrouter_openai_compatible_stream_persists_usage_from_terminal_choice_frame() {
    assert_openai_compatible_terminal_choice_usage(
        "openrouter-openai-compatible-terminal-choice-usage",
        json!({
            "id": "gen-1787536475-PqV1xGgFppNEqAF0HNTR",
            "object": "chat.completion.chunk",
            "created": 1787536475,
            "model": "openai/gpt-5.6-luna",
            "provider": "OpenAI",
            "service_tier": "default",
            "choices": [{
                "index": 0,
                "delta": {"content": "", "role": "assistant"},
                "finish_reason": "stop",
                "native_finish_reason": "completed"
            }],
            "usage": {
                "prompt_tokens": 18,
                "completion_tokens": 13,
                "total_tokens": 31,
                "cost": 0.0000192,
                "is_byok": false,
                "prompt_tokens_details": {
                    "cached_tokens": 0,
                    "cache_write_tokens": 0,
                    "audio_tokens": 0,
                    "video_tokens": 0
                },
                "cost_details": {
                    "upstream_inference_cost": 0.0000192,
                    "upstream_inference_prompt_cost": 0.0000036,
                    "upstream_inference_completions_cost": 0.0000156
                },
                "completion_tokens_details": {
                    "reasoning_tokens": 0,
                    "image_tokens": 0,
                    "audio_tokens": 0
                }
            }
        }),
        ReportedCostProfile::OpenrouterUsageCostUsd,
        ReportedCostState::Reported,
        18,
        13,
        0,
    );
}

#[test]
fn direct_execution_client_identity_http_persists_normalized_forwarded_ip() {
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
        let resolver = Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig {
            trusted_proxy_cidrs: vec!["10.0.0.0/8".parse().expect("test CIDR should parse")],
            max_forwarded_hops: 8,
        }));

        let response = router
            .send_with_client_identity(
                &fixture,
                false,
                &fixture.request.downstream,
                SocketAddr::from(([10, 0, 0, 9], 3000)),
                Some("for=\"[::ffff:198.51.100.42]:8443\""),
                resolver,
                None,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("successful response body should be consumed before log assertion");
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(log.client_ip.as_deref(), Some("198.51.100.42"));
        upstream.shutdown().await;
    });
}
