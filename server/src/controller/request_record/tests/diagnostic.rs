use super::*;

#[tokio::test]
async fn http_diagnostics_distinguishes_invalid_missing_and_empty_records() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-diagnostics-empty.sqlite")
            .await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "af1cc9e5-12f7-45eb-a020-71a0b742fefa";
    RequestRecordRepository::insert(
        &app_state.database(),
        &success_record_fixture(request_id, 1_700_000_001_000),
    )
    .await
    .expect("zero-diagnostic fixture should insert");

    let response = send(
        &app_state,
        &format!("/request-records/{request_id}/diagnostics"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["data"]["diagnostics_schema_version"], 4);
    assert_eq!(body["data"]["request_id"], request_id);
    assert_eq!(body["data"]["event_count"], 0);
    assert_eq!(body["data"]["has_truncation"], false);
    assert_eq!(body["data"]["events"], json!([]));
    assert_eq!(
        body["data"]["transform_context"],
        json!({
            "downstream_protocol": "OPENAI",
            "upstream_protocol": "OPENAI",
            "request_segment": {
                "segment": "REQUEST",
                "status": "NOT_REQUIRED"
            },
            "response_segment": {
                "segment": "NON_STREAM_RESPONSE",
                "status": "NOT_REQUIRED"
            }
        })
    );

    let unfrozen_request_id = "af1cc9e5-12f7-45eb-a020-71a0b742fef9";
    RequestRecordRepository::insert(
        &app_state.database(),
        &parse_error_record_fixture(unfrozen_request_id, 1_700_000_001_001),
    )
    .await
    .expect("unfrozen diagnostic fixture should insert");
    let unfrozen = json_body(
        send(
            &app_state,
            &format!("/request-records/{unfrozen_request_id}/diagnostics"),
        )
        .await,
    )
    .await;
    assert_eq!(
        unfrozen["data"]["transform_context"],
        json!({
            "downstream_protocol": "OPENAI",
            "upstream_protocol": null,
            "request_segment": {
                "segment": "REQUEST",
                "status": "NOT_REACHED"
            },
            "response_segment": {
                "segment": "NON_STREAM_RESPONSE",
                "status": "NOT_REACHED"
            }
        })
    );

    assert_eq!(
        send(&app_state, "/request-records/not-a-uuid/diagnostics")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            &app_state,
            "/request-records/AF1CC9E5-12F7-45EB-A020-71A0B742FEFA/diagnostics",
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            &app_state,
            "/request-records/bf1cc9e5-12f7-45eb-a020-71a0b742fefb/diagnostics",
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &app_state,
            &format!("/request-records/{request_id}/diagnostics?limit=1"),
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
}
#[tokio::test]
async fn http_diagnostics_returns_bounded_ordered_non_patch_typed_union() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-diagnostics-full.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "cf1cc9e5-12f7-45eb-a020-71a0b742fefc";
    let record = success_record_fixture(request_id, 1_700_000_001_100);
    let diagnostics = DiagnosticCollectorV5::full_non_patch_contract_for_record_for_test(
        &record,
        &"诊断目标.".repeat(256),
    )
    .into_events();
    assert!((32..=MAX_DIAGNOSTIC_EVENTS_V5).contains(&diagnostics.len()));
    let diagnostic_count = diagnostics.len();
    let envelope = current_envelope(record, diagnostics, Vec::new(), None);
    RequestRecordRepository::persist_envelope(&app_state.database(), &envelope)
        .await
        .expect("diagnostic controller fixture should persist");

    let response = send(
        &app_state,
        &format!("/request-records/{request_id}/diagnostics"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    let data = &body["data"];
    assert_eq!(data["diagnostics_schema_version"], 4);
    assert_eq!(data["event_count"].as_u64(), Some(diagnostic_count as u64));
    assert_eq!(data["has_truncation"], true);
    let events = data["events"]
        .as_array()
        .expect("events should be an array");
    assert_eq!(events.len(), diagnostic_count);
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event["sequence"], index + 1);
        assert_eq!(event["event_schema_version"], 5);
        assert!(event["detail"].is_object());
        assert!(event.get("event_id").is_none());
        assert!(event.get("detail_kind").is_none());
    }

    let kinds = events
        .iter()
        .map(|event| event["kind"].as_str().expect("kind should be text"))
        .collect::<std::collections::BTreeSet<_>>();
    for kind in [
        "ACL_ALLOWED",
        "CHANNEL_API_SELECTED",
        "GOVERNANCE_ADMITTED",
        "PROVIDER_KEY_SELECTED",
        "USAGE_OBSERVATION_DEGRADED",
        "TRANSFORM_SEGMENT_SUMMARIZED",
        "TRANSFORM_ISSUE_GROUPED",
        "COLLECTION_TRUNCATED",
    ] {
        assert!(kinds.contains(kind), "missing typed event kind {kind}");
    }
    let transform_summaries = events
        .iter()
        .filter(|event| event["kind"] == "TRANSFORM_SEGMENT_SUMMARIZED")
        .collect::<Vec<_>>();
    assert_eq!(transform_summaries.len(), 2);
    assert_eq!(
        transform_summaries
            .iter()
            .map(|event| event["detail"]["segment"].as_str().unwrap())
            .collect::<std::collections::BTreeSet<_>>(),
        ["REQUEST", "NON_STREAM_RESPONSE"].into_iter().collect()
    );
    for event in transform_summaries {
        assert_eq!(event["scope"], "TRANSFORM");
        assert!(event["detail"]["total_fact_count"].as_u64().unwrap() > 0);
        assert!(event["detail"]["internal_retained_count"].as_u64().unwrap() <= 32);
        assert!(
            event["detail"]["issue_group_retained_count"]
                .as_u64()
                .unwrap()
                <= 33
        );
        assert!(event["detail"]["highest_outcome"].is_string());
    }
    let transform_issue = events
        .iter()
        .find(|event| event["kind"] == "TRANSFORM_ISSUE_GROUPED")
        .expect("grouped Transform Issue should be present");
    for field in [
        "segment",
        "phase",
        "semantic_unit",
        "outcome",
        "action",
        "reason_code",
        "occurrence_count",
        "first_internal_sequence",
        "failure_origin",
    ] {
        assert!(
            transform_issue["detail"].get(field).is_some(),
            "Transform Issue must expose typed field {field}"
        );
    }
    let usage_events = events
        .iter()
        .filter(|event| event["kind"] == "USAGE_OBSERVATION_DEGRADED")
        .collect::<Vec<_>>();
    assert_eq!(usage_events.len(), 6);
    for event in usage_events {
        assert_eq!(event["scope"], "USAGE");
        assert!(event["detail"]["reason"].is_string());
        assert_eq!(
            event["detail"]["affected_fields"]
                .as_array()
                .expect("affected Usage fields should be an array")
                .len(),
            1,
        );
        assert!(event["detail"].get("quantity").is_none());
        assert!(event["detail"].get("raw_value").is_none());
    }
    let truncation = events.last().expect("truncation should be last");
    assert_eq!(truncation["kind"], "COLLECTION_TRUNCATED");
    assert_eq!(truncation["detail"]["limit"], 128);
    assert!(truncation["detail"]["omitted"].as_u64().unwrap() > 0);
    assert_eq!(
        data["transform_context"],
        json!({
            "downstream_protocol": "OPENAI",
            "upstream_protocol": "OPENAI",
            "request_segment": {
                "segment": "REQUEST",
                "status": "OBSERVED"
            },
            "response_segment": {
                "segment": "NON_STREAM_RESPONSE",
                "status": "OBSERVED"
            }
        })
    );

    let serialized = serde_json::to_string(data).expect("diagnostics should serialize");
    for forbidden in [
        "\"event_id\"",
        "\"record_id\"",
        "\"secret\"",
        "\"value\"",
        "\"description\"",
        "\"raw_error\"",
        "\"context\"",
        "safe_summary",
        "sha256",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "diagnostics exposed forbidden field {forbidden}"
        );
    }
}
#[test]
fn diagnostics_api_v4_and_event_v5_are_independent_constants() {
    assert_eq!(DIAGNOSTICS_API_SCHEMA_VERSION_V4, 4);
    assert_eq!(DIAGNOSTIC_EVENT_SCHEMA_VERSION_V5, 5);
    let source = include_str!("../../../service/admin/request_record/diagnostic.rs");
    assert!(source.contains("diagnostics_schema_version: DIAGNOSTICS_API_SCHEMA_VERSION_V4"));
    let forbidden_reuse = [
        "diagnostics_schema_version: ",
        "DIAGNOSTIC_EVENT_SCHEMA_VERSION_V5",
    ]
    .concat();
    assert!(!source.contains(&forbidden_reuse));
}
#[test]
fn transform_context_status_matrix_is_conservative_and_does_not_compare_stage_ordinals() {
    let record = |downstream_protocol,
                  actual_response_mode,
                  upstream_protocol,
                  upstream_http_status,
                  terminal_stage| RequestDiagnosticRecordContext {
        downstream_protocol,
        actual_response_mode,
        upstream_protocol,
        upstream_http_status,
        terminal_stage,
    };
    let no_evidence = TransformSegmentEvidence::default();
    let summary = TransformSegmentEvidence {
        highest_outcome: Some(TransformOutcomeKind::Lossless),
        has_issue: false,
    };
    let issue = TransformSegmentEvidence {
        highest_outcome: Some(TransformOutcomeKind::ExplicitReject),
        has_issue: true,
    };

    let early = record(
        DownstreamProtocol::Openai,
        ActualResponseMode::NotFormed,
        None,
        None,
        ExecutionStage::Parse,
    );
    assert_eq!(
        request_transform_status(&early, no_evidence),
        TransformSegmentStatusResponse::NotReached
    );
    assert_eq!(
        request_transform_status(&early, issue),
        TransformSegmentStatusResponse::Observed
    );
    let unknown = TransformContextResponse::try_new(&early, &[])
        .expect("unfrozen stream mode should have an explicit empty response context");
    assert_eq!(unknown.response_segment.segment, None);
    assert_eq!(
        unknown.response_segment.status,
        TransformSegmentStatusResponse::NotReached
    );

    let same_wire = record(
        DownstreamProtocol::Openai,
        ActualResponseMode::NonStreaming,
        Some(UpstreamProtocol::Openai),
        Some(200),
        ExecutionStage::DownstreamSend,
    );
    assert_eq!(
        request_transform_status(&same_wire, no_evidence),
        TransformSegmentStatusResponse::NotRequired
    );
    assert_eq!(
        response_transform_status(&same_wire, no_evidence),
        TransformSegmentStatusResponse::NotRequired
    );
    assert_eq!(
        request_transform_status(&same_wire, summary),
        TransformSegmentStatusResponse::Observed
    );

    let cross_wire = record(
        DownstreamProtocol::Openai,
        ActualResponseMode::Streaming,
        Some(UpstreamProtocol::Anthropic),
        Some(200),
        ExecutionStage::DownstreamSend,
    );
    assert_eq!(
        request_transform_status(&cross_wire, no_evidence),
        TransformSegmentStatusResponse::EvidenceIncomplete
    );
    assert_eq!(
        response_transform_status(&cross_wire, no_evidence),
        TransformSegmentStatusResponse::EvidenceIncomplete
    );
    let cross_context = TransformContextResponse::try_new(&cross_wire, &[])
        .expect("cross-wire context should remain queryable when evidence is missing");
    assert_eq!(
        cross_context.response_segment.segment,
        Some(TransformSegmentV3::StreamResponse)
    );
    let ambiguous_cross_response = record(
        DownstreamProtocol::Openai,
        ActualResponseMode::NonStreaming,
        Some(UpstreamProtocol::Anthropic),
        Some(200),
        ExecutionStage::UpstreamResponse,
    );
    assert_eq!(
        response_transform_status(&ambiguous_cross_response, no_evidence),
        TransformSegmentStatusResponse::EvidenceIncomplete
    );

    let patch_terminal = record(
        DownstreamProtocol::Openai,
        ActualResponseMode::NotFormed,
        Some(UpstreamProtocol::Openai),
        None,
        ExecutionStage::Patch,
    );
    assert_eq!(
        request_transform_status(&patch_terminal, no_evidence),
        TransformSegmentStatusResponse::NotRequired
    );
    assert_eq!(
        response_transform_status(&patch_terminal, no_evidence),
        TransformSegmentStatusResponse::NotReached
    );

    for (upstream_http_status, terminal_stage) in [
        (None, ExecutionStage::Connect),
        (Some(503), ExecutionStage::UpstreamResponse),
        (Some(200), ExecutionStage::Connect),
    ] {
        let not_reached = record(
            DownstreamProtocol::Openai,
            ActualResponseMode::NonStreaming,
            Some(UpstreamProtocol::Anthropic),
            upstream_http_status,
            terminal_stage,
        );
        assert_eq!(
            response_transform_status(&not_reached, no_evidence),
            TransformSegmentStatusResponse::NotReached
        );
    }

    let request_terminal_gap = record(
        DownstreamProtocol::Openai,
        ActualResponseMode::NonStreaming,
        Some(UpstreamProtocol::Openai),
        None,
        ExecutionStage::Transform,
    );
    assert_eq!(
        request_transform_status(&request_terminal_gap, summary),
        TransformSegmentStatusResponse::EvidenceIncomplete
    );
    assert_eq!(
        request_transform_status(&request_terminal_gap, issue),
        TransformSegmentStatusResponse::Observed
    );
    let response_terminal_gap = record(
        DownstreamProtocol::Openai,
        ActualResponseMode::NonStreaming,
        Some(UpstreamProtocol::Openai),
        Some(200),
        ExecutionStage::Transform,
    );
    assert_eq!(
        response_transform_status(&response_terminal_gap, summary),
        TransformSegmentStatusResponse::EvidenceIncomplete
    );
    assert_eq!(
        response_transform_status(&response_terminal_gap, issue),
        TransformSegmentStatusResponse::Observed
    );
}

#[test]
fn shared_transform_classification_parity_fixtures_match_request_context() {
    use cyder_domain::transform_diagnostics::test_support::{
        TRANSFORM_CLASSIFICATION_PARITY_FIXTURES, TransformParityEvidence,
    };

    let evidence = |value: TransformParityEvidence| TransformSegmentEvidence {
        highest_outcome: value.highest_outcome,
        has_issue: value.has_issue,
    };
    let mut fixture_ids = std::collections::BTreeSet::new();
    for fixture in TRANSFORM_CLASSIFICATION_PARITY_FIXTURES {
        assert!(
            fixture_ids.insert(fixture.id),
            "duplicate fixture id: {}",
            fixture.id
        );
        let record = RequestDiagnosticRecordContext {
            downstream_protocol: fixture.downstream_protocol,
            actual_response_mode: fixture.actual_response_mode,
            upstream_protocol: fixture.upstream_protocol,
            upstream_http_status: fixture.upstream_http_status,
            terminal_stage: fixture.terminal_stage,
        };
        let presence = TransformEventPresence {
            request: evidence(fixture.request),
            non_stream_response: evidence(fixture.non_stream_response),
            stream_response: evidence(fixture.stream_response),
        };

        assert_eq!(
            request_transform_classification(&record, presence.request).status,
            fixture.expected_request_status,
            "request status fixture {}",
            fixture.id
        );
        let response = response_transform_context(&record, presence)
            .unwrap_or_else(|error| panic!("response fixture {} failed: {error:?}", fixture.id));
        assert_eq!(
            response.segment, fixture.expected_response_segment,
            "response segment fixture {}",
            fixture.id
        );
        assert_eq!(
            serde_json::to_value(response.status).expect("status should serialize"),
            json!(fixture.expected_response_status.as_str()),
            "response status fixture {}",
            fixture.id
        );
        assert_eq!(
            transform_request_classification(&record, presence)
                .unwrap_or_else(|error| panic!("request fixture {} failed: {error:?}", fixture.id))
                .outcome,
            fixture.expected_request_outcome,
            "request outcome fixture {}",
            fixture.id
        );
    }
    assert_eq!(fixture_ids.len(), 15);
}

#[test]
fn transform_response_segment_is_selected_only_from_actual_mode_and_event_evidence() {
    let record = |actual_response_mode| RequestDiagnosticRecordContext {
        downstream_protocol: DownstreamProtocol::Openai,
        actual_response_mode,
        upstream_protocol: Some(UpstreamProtocol::Anthropic),
        upstream_http_status: Some(200),
        terminal_stage: ExecutionStage::DownstreamSend,
    };
    let observed = TransformSegmentEvidence {
        highest_outcome: Some(TransformOutcomeKind::Lossless),
        has_issue: false,
    };
    let none = TransformSegmentEvidence::default();
    let presence = |non_stream_response, stream_response| TransformEventPresence {
        request: none,
        non_stream_response,
        stream_response,
    };

    let non_stream = response_transform_context(
        &record(ActualResponseMode::NonStreaming),
        presence(observed, none),
    )
    .expect("actual finite response should select finite Transform evidence");
    assert_eq!(
        non_stream.segment,
        Some(TransformSegmentV3::NonStreamResponse)
    );
    assert_eq!(non_stream.status, TransformSegmentStatusResponse::Observed);

    let stream = response_transform_context(
        &record(ActualResponseMode::Streaming),
        presence(none, observed),
    )
    .expect("actual SSE should select stream Transform evidence");
    assert_eq!(stream.segment, Some(TransformSegmentV3::StreamResponse));
    assert_eq!(stream.status, TransformSegmentStatusResponse::Observed);

    let not_formed =
        response_transform_context(&record(ActualResponseMode::NotFormed), presence(none, none))
            .expect("no formed response and no event should be not reached");
    assert_eq!(not_formed.segment, None);
    assert_eq!(
        not_formed.status,
        TransformSegmentStatusResponse::NotReached
    );
    for (non_stream_evidence, stream_evidence, expected_segment) in [
        (observed, none, Some(TransformSegmentV3::NonStreamResponse)),
        (none, observed, Some(TransformSegmentV3::StreamResponse)),
    ] {
        let inferred = response_transform_context(
            &record(ActualResponseMode::NotFormed),
            presence(non_stream_evidence, stream_evidence),
        )
        .expect("one response event class should be the only safe inference");
        assert_eq!(inferred.segment, expected_segment);
        assert_eq!(inferred.status, TransformSegmentStatusResponse::Observed);
    }

    assert!(
        response_transform_context(
            &record(ActualResponseMode::NotFormed),
            presence(observed, observed),
        )
        .is_err(),
        "two response event classes are inconsistent"
    );
    assert!(
        response_transform_context(
            &record(ActualResponseMode::NonStreaming),
            presence(none, observed),
        )
        .is_err(),
        "finite actual mode cannot carry stream response evidence"
    );
    assert!(
        response_transform_context(
            &record(ActualResponseMode::Streaming),
            presence(observed, none),
        )
        .is_err(),
        "stream actual mode cannot carry finite response evidence"
    );
}
#[tokio::test]
async fn http_diagnostics_ignores_stream_request_intent_for_finite_actual_response() {
    let database = TestDatabase::new_sqlite_default(
        "request-record-controller-diagnostics-actual-mode.sqlite",
    )
    .await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "ce1cc9e5-12f7-45eb-a020-71a0b742fefc";
    let mut input = success_record_fixture(request_id, 1_700_000_001_050).into_input_for_test();
    input.stream_mode = RequestStreamMode::Streaming;
    let record = cyder_domain::request_evidence::RequestRecord::try_new(input)
        .expect("stream-intent diagnostic record should be valid");
    assert_eq!(
        record.actual_response_mode(),
        ActualResponseMode::NonStreaming
    );
    let diagnostics =
        DiagnosticCollectorV5::full_non_patch_contract_for_record_for_test(&record, "safe-target")
            .into_events();
    let envelope = current_envelope(record, diagnostics, Vec::new(), None);
    RequestRecordRepository::persist_envelope(&app_state.database(), &envelope)
        .await
        .expect("actual-mode diagnostics fixture should persist");

    let response = send(
        &app_state,
        &format!("/request-records/{request_id}/diagnostics"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(
        body["data"]["transform_context"]["response_segment"],
        json!({
            "segment": "NON_STREAM_RESPONSE",
            "status": "OBSERVED"
        })
    );
}
#[tokio::test]
async fn terminal_diagnostic_timeline_rejects_post_commit_mutation() {
    let database = TestDatabase::new_sqlite_default(
        "request-record-controller-diagnostics-inconsistent.sqlite",
    )
    .await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "df1cc9e5-12f7-45eb-a020-71a0b742fefd";
    let record = success_record_fixture(request_id, 1_700_000_001_200);
    let diagnostics =
        DiagnosticCollectorV5::full_non_patch_contract_for_record_for_test(&record, "safe-target")
            .into_events();
    let envelope = current_envelope(record, diagnostics, Vec::new(), None);
    RequestRecordRepository::persist_envelope(&app_state.database(), &envelope)
        .await
        .expect("inconsistent fixture should persist");
    let record_id = RequestRecordRepository::get_by_request_id(&app_state.database(), request_id)
        .await
        .unwrap()
        .record_id();
    let mutation = database
        .execute_sqlite_batch(format!(
            "UPDATE request_diagnostic SET timeline_payload = '{{}}' WHERE request_record_id = {record_id};"
        ))
        .await;
    assert!(mutation.is_err(), "Diagnostic Timeline must be immutable");

    let response = send(
        &app_state,
        &format!("/request-records/{request_id}/diagnostics"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}
#[test]
fn diagnostic_detail_json_shapes_are_exhaustive_typed_and_value_free() {
    use {
        cyder_domain::enums::{RequestPatchOperation, RequestPatchPlacement},
        cyder_domain::request_evidence::*,
        cyder_domain::request_patch::RequestPatchApplicability,
    };

    let text = || DiagnosticTextV1::new("safe.target");
    let record = success_record_fixture("1f1cc9e5-12f7-45eb-a020-71a0b742fef1", 1_700_000_001_300);
    let identity = record
        .target()
        .and_then(|target| target.channel_api.as_ref())
        .expect("diagnostic shape fixture has a selected API")
        .identity();
    let cases: Vec<(DiagnosticDetailV5, &[&str])> = vec![
        (
            DiagnosticDetailV5::ChannelApiSelected(ChannelApiSelectedDetailV3 {
                generation_selection: None,
                identity,
                downstream_protocol: DownstreamProtocol::Openai,
                reason: ChannelApiSelectionReason::ProtocolMatch,
                total_count: 2,
                eligible_count: 1,
                protocol_match_count: 1,
            }),
            &[
                "generation_selection",
                "identity",
                "downstream_protocol",
                "reason",
                "total_count",
                "eligible_count",
                "protocol_match_count",
            ],
        ),
        (
            DiagnosticDetailV5::ChannelApiPlanningFailed(ChannelApiPlanningFailedDetailV3 {
                generation_planning_failure: None,
                provider_id: identity.provider_id(),
                channel_type: identity.api().channel_type,
                operation: RequestOperation::Generation,
                downstream_protocol: DownstreamProtocol::Gemini,
                failure: ChannelApiPlanningFailureV2::NoLegalApi,
                total_count: 2,
                eligible_count: 1,
                protocol_match_count: 0,
            }),
            &[
                "generation_planning_failure",
                "provider_id",
                "channel_type",
                "operation",
                "downstream_protocol",
                "failure",
                "total_count",
                "eligible_count",
                "protocol_match_count",
            ],
        ),
        (
            DiagnosticDetailV5::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow)),
            &["origin", "effect", "rule_id", "rule_scope"],
        ),
        (
            DiagnosticDetailV5::AclDenied(AclDecisionDetailV1::rule(
                1,
                AclRuleScopeV1::Model,
                AclEffectV1::Deny,
            )),
            &["origin", "effect", "rule_id", "rule_scope"],
        ),
        (DiagnosticDetailV5::GovernanceAdmitted, &[]),
        (
            DiagnosticDetailV5::GovernanceRejected(GovernanceRejectedDetailV1 {
                dimension: GovernanceDimensionV1::Rpm,
                limit: 10,
                observed: 11,
                retry_after_ms: Some(1_000),
            }),
            &["dimension", "limit", "observed", "retry_after_ms"],
        ),
        (
            DiagnosticDetailV5::GovernanceFailed(GovernanceFailedDetailV1 {
                failure: GovernanceFailureKindV1::RuntimeStateUnavailable,
            }),
            &["failure"],
        ),
        (
            DiagnosticDetailV5::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                strategy: ProviderKeySelectionStrategyV1::Queue,
                eligible_count: 1,
                provider_key_id: 2,
            }),
            &["strategy", "eligible_count", "provider_key_id"],
        ),
        (
            DiagnosticDetailV5::ProviderKeySelectionFailed(ProviderKeySelectionFailedDetailV1 {
                strategy: ProviderKeySelectionStrategyV1::Random,
                eligible_count: 0,
                failure: ProviderKeySelectionFailureV1::NoEnabledKey,
            }),
            &["strategy", "eligible_count", "failure"],
        ),
        (
            DiagnosticDetailV5::PatchEvaluated(PatchEvaluatedDetailV2 {
                provider_id: identity.provider_id(),
                request_contract: identity.request_contract(),
                applicability: RequestPatchApplicability::Applicable,
                model_id: Some(2),
                suffix: Some(text()),
                executable: false,
                relevant_layer_count: 2,
                applied_count: 0,
                overridden_count: 1,
                conflict_count: 1,
                failure: Some(PatchEvaluationFailureKindV2::Conflict),
            }),
            &[
                "provider_id",
                "request_contract",
                "applicability",
                "model_id",
                "suffix",
                "suffix_truncated",
                "suffix_original_bytes",
                "executable",
                "relevant_layer_count",
                "applied_count",
                "overridden_count",
                "conflict_count",
                "failure",
            ],
        ),
        (
            DiagnosticDetailV5::PatchLayer(PatchLayerDetailV2 {
                applicability: RequestPatchApplicability::Applicable,
                variant_id: 1,
                version_id: 11,
                origin: PatchVariantOriginV2::ModelSuffix,
                status: PatchLayerStatusV1::Masked,
                rule_count: 0,
                enabled: false,
                tombstone: true,
            }),
            &[
                "applicability",
                "variant_id",
                "version_id",
                "origin",
                "status",
                "rule_count",
                "enabled",
                "tombstone",
            ],
        ),
        (
            DiagnosticDetailV5::PatchRuleApplied(PatchRuleAppliedDetailV2 {
                variant_id: 1,
                version_id: 11,
                rule_ordinal: 2,
                origin: PatchVariantOriginV2::ProviderBase,
                placement: RequestPatchPlacement::Body,
                target: text(),
                action: RequestPatchOperation::Set,
                application_order: 1,
            }),
            &[
                "variant_id",
                "version_id",
                "rule_ordinal",
                "origin",
                "placement",
                "target",
                "target_truncated",
                "target_original_bytes",
                "action",
                "application_order",
            ],
        ),
        (
            DiagnosticDetailV5::PatchRuleOverridden(PatchRuleOverriddenDetailV2 {
                variant_id: 1,
                version_id: 11,
                rule_ordinal: 2,
                origin: PatchVariantOriginV2::ModelBase,
                placement: RequestPatchPlacement::Query,
                target: text(),
                action: RequestPatchOperation::Remove,
                effective_variant_id: 3,
                effective_version_id: 31,
                effective_rule_ordinal: 4,
            }),
            &[
                "variant_id",
                "version_id",
                "rule_ordinal",
                "origin",
                "placement",
                "target",
                "target_truncated",
                "target_original_bytes",
                "action",
                "effective_variant_id",
                "effective_version_id",
                "effective_rule_ordinal",
            ],
        ),
        (
            DiagnosticDetailV5::PatchConflict(PatchConflictDetailV2 {
                lower_variant_id: 1,
                lower_version_id: 11,
                lower_rule_ordinal: 2,
                lower_origin: PatchVariantOriginV2::ProviderBase,
                higher_variant_id: 3,
                higher_version_id: 31,
                higher_rule_ordinal: 4,
                higher_origin: PatchVariantOriginV2::ModelBase,
                placement: RequestPatchPlacement::Body,
                lower_target: text(),
                higher_target: text(),
                target_relation: PatchTargetRelationV1::Equal,
            }),
            &[
                "lower_variant_id",
                "lower_version_id",
                "lower_rule_ordinal",
                "lower_origin",
                "higher_variant_id",
                "higher_version_id",
                "higher_rule_ordinal",
                "higher_origin",
                "placement",
                "lower_target",
                "lower_target_truncated",
                "lower_target_original_bytes",
                "higher_target",
                "higher_target_truncated",
                "higher_target_original_bytes",
                "target_relation",
            ],
        ),
        (
            DiagnosticDetailV5::TransformSegmentSummarized(TransformSegmentSummaryDetailV3 {
                segment: TransformSegmentV3::Request,
                total_fact_count: 35,
                internal_retained_count: 32,
                internal_dropped_count: 3,
                issue_group_retained_count: 1,
                omitted_fatal_issue_fact_count: 0,
                omitted_reject_issue_fact_count: 0,
                omitted_major_loss_issue_fact_count: 0,
                omitted_observation_degraded_issue_fact_count: 0,
                omitted_minor_loss_issue_fact_count: 2,
                passthrough_count: 32,
                lossless_count: 0,
                controlled_loss_minor_count: 3,
                controlled_loss_major_count: 0,
                explicit_reject_count: 0,
                fatal_error_count: 0,
                observation_degraded_count: 0,
                highest_outcome: TransformOutcomeKind::ControlledLossMinor,
            }),
            &[
                "segment",
                "total_fact_count",
                "internal_retained_count",
                "internal_dropped_count",
                "issue_group_retained_count",
                "omitted_fatal_issue_fact_count",
                "omitted_reject_issue_fact_count",
                "omitted_major_loss_issue_fact_count",
                "omitted_observation_degraded_issue_fact_count",
                "omitted_minor_loss_issue_fact_count",
                "passthrough_count",
                "lossless_count",
                "controlled_loss_minor_count",
                "controlled_loss_major_count",
                "explicit_reject_count",
                "fatal_error_count",
                "observation_degraded_count",
                "highest_outcome",
            ],
        ),
        (
            DiagnosticDetailV5::TransformIssueGrouped(TransformIssueDetailV3 {
                segment: TransformSegmentV3::NonStreamResponse,
                phase: TransformPhase::ResponseDecode,
                semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                outcome: TransformOutcomeKind::FatalError,
                action: TransformAction::Terminate,
                reason_code: TransformReasonCode::SourceDecodeFailed,
                occurrence_count: 1,
                first_internal_sequence: 34,
                failure_origin: Some(TransformFailureOrigin::UpstreamPayload),
            }),
            &[
                "segment",
                "phase",
                "semantic_unit",
                "outcome",
                "action",
                "reason_code",
                "occurrence_count",
                "first_internal_sequence",
                "failure_origin",
            ],
        ),
        (
            DiagnosticDetailV5::CollectionTruncated(CollectionTruncatedDetailV1 {
                limit: 128,
                observed: 129,
                recorded: 127,
                omitted: 2,
                omitted_applied: 1,
                omitted_overridden: 1,
                omitted_conflict: 0,
            }),
            &[
                "limit",
                "observed",
                "recorded",
                "omitted",
                "omitted_applied",
                "omitted_overridden",
                "omitted_conflict",
            ],
        ),
    ];
    assert_eq!(cases.len(), 17);

    for (detail, expected_fields) in cases {
        let kind = detail.kind().as_str();
        let value = serde_json::to_value(RequestDiagnosticDetailResponse(detail))
            .expect("typed diagnostic detail should serialize");
        let fields = value
            .as_object()
            .expect("typed detail should be an object")
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            fields,
            expected_fields
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>(),
            "unexpected JSON shape for {kind}"
        );
        assert!(value.get("value").is_none(), "{kind} exposed Patch value");
        assert!(value.get("description").is_none());
        assert!(value.get("context").is_none());
        for forbidden in [
            "payload",
            "safe_summary",
            "sha256",
            "raw_error",
            "body",
            "header",
            "sse",
        ] {
            assert!(
                value
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|field| !field.contains(forbidden)),
                "{kind} exposed forbidden field family {forbidden}"
            );
        }
    }
}
