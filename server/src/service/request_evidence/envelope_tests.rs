use {
    cyder_database::request_record::{models_list_record_fixture, success_record_fixture},
    cyder_domain::enums::{
        ActualResponseMode, ExecutionStage, RequestOperation, ResponseVisibility, UpstreamProtocol,
    },
    cyder_domain::{
        cost::rating::{
            RatingContextSnapshot, RatingEngineInput, RatingRequestOutcome, ReportedCostEvidence,
            rate_cost_fact, rate_model_free_cost_fact,
        },
        request_evidence::*,
        usage::{
            UsageDetail, UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter,
            UsageObservation, UsageProducerProfile,
        },
    },
};

const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

fn envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
    envelope_with_events(record, Vec::new())
}

fn envelope_v12(record: RequestRecord) -> EvidenceEnvelopeV12 {
    EvidenceEnvelopeV12::try_new(
        RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
        record,
        Vec::new(),
        Vec::new(),
    )
    .expect("fixture should produce a valid V12 envelope")
}

fn envelope_with_events(
    record: RequestRecord,
    diagnostic_events: Vec<DiagnosticEventV3>,
) -> EvidenceEnvelopeV11 {
    EvidenceEnvelopeV11::try_new(
        RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
        record,
        diagnostic_events,
        Vec::new(),
    )
    .expect("fixture should produce a valid envelope")
}

fn envelope_with_artifacts(
    record: RequestRecord,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
) -> EvidenceEnvelopeV11 {
    EvidenceEnvelopeV11::try_new(
        RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
        record,
        Vec::new(),
        artifact_initial_manifests,
    )
    .expect("Artifact fixture should produce a valid envelope")
}

fn complete_openai_usage_fact(
    uncached_input: i64,
    uncached_source: UsageEvidenceSource,
    finality: UsageFinality,
    include_reasoning_detail: bool,
) -> UsageFact {
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    for (meter, quantity, source) in [
        (
            UsageMeter::TokenUncachedInput,
            uncached_input,
            uncached_source,
        ),
        (
            UsageMeter::TokenCacheRead,
            3,
            UsageEvidenceSource::ProviderReported,
        ),
        (
            UsageMeter::TokenOutput,
            5,
            UsageEvidenceSource::ProviderReported,
        ),
        (
            UsageMeter::ImageInputCount,
            0,
            UsageEvidenceSource::DerivedExact,
        ),
        (
            UsageMeter::ImageOutputCount,
            0,
            UsageEvidenceSource::DerivedExact,
        ),
    ] {
        observation
            .observe_meter(meter, quantity, source)
            .expect("complete UsageFact fixture meter should be valid");
    }
    if include_reasoning_detail {
        observation
            .observe_detail(
                UsageDetail::ReasoningOutputTokens,
                2,
                UsageEvidenceSource::ProviderReported,
            )
            .expect("complete UsageFact fixture detail should be valid");
    }
    UsageFact::freeze(observation, finality)
        .expect("complete UsageFact fixture should freeze")
        .fact
}

fn complete_manifest(
    request_id: &str,
    artifact_kind: ArtifactKindV4,
    captured_at: i64,
) -> ArtifactInitialManifestV4 {
    complete_manifest_with_backend(
        request_id,
        artifact_kind,
        captured_at,
        cyder_domain::request_evidence::ArtifactStorageBackendV4::Local,
    )
}

fn complete_manifest_with_backend(
    request_id: &str,
    artifact_kind: ArtifactKindV4,
    captured_at: i64,
    storage_backend: cyder_domain::request_evidence::ArtifactStorageBackendV4,
) -> ArtifactInitialManifestV4 {
    let request_id = RequestRecordId::parse(request_id).expect("request id should parse");
    ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
        object_key: ArtifactObjectKeyV1::for_request(&request_id, artifact_kind),
        request_id,
        artifact_kind,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: 11,
        stored_size_bytes: 31,
        content_sha256: "a".repeat(64),
        object_sha256: "b".repeat(64),
        storage_backend,
        captured_at,
    })
    .expect("complete Artifact fixture should be valid")
}

fn failed_manifest(
    request_id: &str,
    artifact_kind: ArtifactKindV4,
    captured_at: i64,
) -> ArtifactInitialManifestV4 {
    ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
        request_id: RequestRecordId::parse(request_id).expect("request id should parse"),
        artifact_kind,
        failure_code: ArtifactFailureCodeV4::BodyReadFailed,
        content_type: ArtifactContentTypeV4::Unknown,
        content_encoding: ArtifactContentEncodingV4::Other,
        original_size_bytes: None,
        captured_at,
    })
    .expect("failed Artifact fixture should be valid")
}

fn partial_manifest(
    request_id: &str,
    artifact_kind: ArtifactKindV4,
    partial_reason: ArtifactPartialReasonV4,
    captured_at: i64,
) -> ArtifactInitialManifestV4 {
    let request_id = RequestRecordId::parse(request_id).expect("request id should parse");
    ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
        object_key: ArtifactObjectKeyV1::for_request(&request_id, artifact_kind),
        request_id,
        artifact_kind,
        partial_reason,
        content_type: ArtifactContentTypeV4::Text,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: 7,
        stored_size_bytes: 27,
        content_sha256: "c".repeat(64),
        object_sha256: "d".repeat(64),
        storage_backend: cyder_domain::request_evidence::ArtifactStorageBackendV4::Local,
        captured_at,
    })
    .expect("partial Artifact fixture should be valid")
}

fn diagnostic_events(governance_first: bool, eligible_count: u32) -> Vec<DiagnosticEventV3> {
    let mut collector = DiagnosticCollectorV3::new(
        RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
    );
    let governance = DiagnosticDetailV3::GovernanceAdmitted;
    let provider_key = DiagnosticDetailV3::ProviderKeySelected(ProviderKeySelectedDetailV1 {
        strategy: ProviderKeySelectionStrategyV1::Queue,
        eligible_count,
        provider_key_id: 17,
    });
    let ordered = if governance_first {
        [governance, provider_key]
    } else {
        [provider_key, governance]
    };
    for (offset, detail) in ordered.into_iter().enumerate() {
        collector
            .try_record(ExecutionStage::Governance, offset as i64, detail)
            .expect("diagnostic fixture should be valid");
    }
    collector.into_events()
}

fn transform_events(failure_origin: Option<TransformFailureOrigin>) -> Vec<DiagnosticEventV3> {
    let mut collector = DiagnosticCollectorV3::new(
        RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
    );
    collector
        .record_transform_segment(
            ExecutionStage::Transform,
            9,
            TransformSegmentV3::Request,
            vec![
                DiagnosticDetailV3::TransformIssueGrouped(TransformIssueDetailV3 {
                    segment: TransformSegmentV3::Request,
                    phase: TransformPhase::RequestDecode,
                    semantic_unit: TransformSemanticUnit::RequestEnvelope,
                    outcome: TransformOutcomeKind::ExplicitReject,
                    action: TransformAction::Reject,
                    reason_code: TransformReasonCode::InvalidProtocolShape,
                    occurrence_count: 1,
                    first_internal_sequence: 1,
                    failure_origin,
                }),
                DiagnosticDetailV3::TransformSegmentSummarized(TransformSegmentSummaryDetailV3 {
                    segment: TransformSegmentV3::Request,
                    total_fact_count: 1,
                    internal_retained_count: 1,
                    internal_dropped_count: 0,
                    issue_group_retained_count: 1,
                    omitted_fatal_issue_fact_count: 0,
                    omitted_reject_issue_fact_count: 0,
                    omitted_major_loss_issue_fact_count: 0,
                    omitted_observation_degraded_issue_fact_count: 0,
                    omitted_minor_loss_issue_fact_count: 0,
                    passthrough_count: 0,
                    lossless_count: 0,
                    controlled_loss_minor_count: 0,
                    controlled_loss_major_count: 0,
                    explicit_reject_count: 1,
                    fatal_error_count: 0,
                    observation_degraded_count: 0,
                    highest_outcome: TransformOutcomeKind::ExplicitReject,
                }),
            ],
        )
        .expect("Transform digest fixture should be valid");
    collector.into_events()
}

#[test]
fn canonical_v11_zero_artifact_golden_bytes_and_digest_are_stable() {
    let envelope = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_000));
    let bytes = envelope.canonical_bytes();

    assert_eq!(
        std::str::from_utf8(&bytes).expect("canonical JSON should be UTF-8"),
        r#"{"schema_version":11,"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","request_record":{"identity":{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","client_request_id":null,"api_key":{"id":101,"name":"deleted-later-api-key","key_prefix":"cyde","key_last4":"last"},"client_ip":"127.0.0.1"},"request":{"operation":"MODELS_LIST","downstream_protocol":"OPENAI","stream_mode":"NON_STREAMING","downstream_method":"GET","downstream_request_url":{"value":"/ai/openai/v1/models","truncated":false,"original_bytes":20},"requested_model_name":null,"base_requested_model_name":null,"resolved_patch_suffix":null},"target":null,"upstream":null,"outcome":{"status":"SUCCESS","stage":"downstream_send","visibility":"headers_committed","upstream_outcome":"NOT_DISPATCHED","actual_response_mode":"NON_STREAMING","downstream_http_status":200,"error":null},"timing":{"received_at":1700000000000,"completed_at":1700000000025,"total_duration_ms":25,"upstream_request_sent_after_ms":null,"upstream_response_headers_after_ms":null,"upstream_first_body_chunk_after_ms":null,"first_response_body_after_ms":null,"first_token_after_ms":null,"max_upstream_response_idle_ms":null}},"usage_fact":null,"rating_context":null,"cost_fact":null,"credit_settlement":null,"credit_transaction":null,"credit_balance_projection":null,"reported_cost_evidence":null,"diagnostic_events":[],"artifact_initial_manifests":[]}"#
    );
    assert_eq!(
        envelope.content_sha256(),
        "f3898c328b3eed9bc0bb9e0b1cd8507cea97d3401b0104335233788b8dc43eb2"
    );
    assert_eq!(envelope.schema_version(), 11);
    assert!(envelope.diagnostic_events().is_empty());
    assert_eq!(envelope.canonical_size_bytes(), bytes.len());
}

#[test]
fn canonical_v12_direct_and_logical_snapshots_have_distinct_fixed_hashes() {
    let direct = envelope_v12(models_list_record_fixture(REQUEST_ID, 1_700_000_000_000));
    let direct_canonical = String::from_utf8(direct.canonical_bytes()).unwrap();
    assert_eq!(direct.schema_version(), 12);
    assert!(direct_canonical.starts_with(
        r#"{"schema_version":12,"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5""#
    ));
    assert!(direct_canonical.contains(r#""logical_model":null,"target":null"#));
    assert_eq!(
        direct.content_sha256(),
        "8581ecc50fd70045a11672ca37da29c1091a6d583356a0e18ae2647898031b34"
    );

    let mut logical_record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
    logical_record.logical_model = Some(LogicalModelSnapshot {
        id: 601,
        version_id: 6_011,
        name: "public-model".to_string(),
        revision: 7,
    });
    assert_eq!(
        EvidenceEnvelopeV11::try_new(
            logical_record.request_id.clone(),
            logical_record.clone(),
            Vec::new(),
            Vec::new(),
        ),
        Err(EvidenceEnvelopeValidationError::LogicalModelSnapshotUnsupportedByV11)
    );

    let logical = envelope_v12(logical_record);
    let logical_canonical = String::from_utf8(logical.canonical_bytes()).unwrap();
    let snapshot = r#""logical_model":{"id":601,"name":"public-model","revision":7}"#;
    assert!(logical_canonical.contains(snapshot));
    assert!(
        logical_canonical.find(snapshot).unwrap() < logical_canonical.find("\"target\":").unwrap()
    );
    assert_eq!(
        logical.content_sha256(),
        "777ddc4a0dfd55bd28ed362ada8a6560c2a1d154645030da713b4f2b30f266f2"
    );
    assert_ne!(direct.content_sha256(), logical.content_sha256());
    assert_eq!(ARTIFACT_SCHEMA_VERSION_V4, 4);
    assert_eq!(DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3, 3);
    assert_eq!(BILLING_CONTEXT_SCHEMA_VERSION, 1);
    assert_eq!(logical.usage_fact().unwrap().schema_version(), 1);
    assert_eq!(
        logical.initial_cost_fact().unwrap().schema_version(),
        cyder_domain::cost::rating::COST_FACT_SCHEMA_VERSION
    );

    let mut invalid = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    invalid.logical_model = Some(LogicalModelSnapshot {
        id: 0,
        version_id: 0,
        name: "bad/name".to_string(),
        revision: -1,
    });
    assert_eq!(
        EvidenceEnvelopeV12::try_new(invalid.request_id.clone(), invalid, Vec::new(), Vec::new()),
        Err(EvidenceEnvelopeValidationError::LogicalModelSnapshotInvalid)
    );
}

#[test]
fn canonical_v11_usage_fact_presence_quantity_source_and_status_are_digest_sensitive() {
    let record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let request_id = record.request_id.clone();
    let build = |fact| {
        EvidenceEnvelopeV11::try_new_with_usage_fact(
            request_id.clone(),
            record.clone(),
            Some(fact),
            Vec::new(),
            Vec::new(),
        )
        .expect("typed UsageFact should match the OpenAI generation record")
    };

    let baseline = build(complete_openai_usage_fact(
        7,
        UsageEvidenceSource::ProviderReported,
        UsageFinality::Final,
        true,
    ));
    let quantity_changed = build(complete_openai_usage_fact(
        8,
        UsageEvidenceSource::ProviderReported,
        UsageFinality::Final,
        true,
    ));
    let source_changed = build(complete_openai_usage_fact(
        7,
        UsageEvidenceSource::DerivedExact,
        UsageFinality::Final,
        true,
    ));
    let finality_changed = build(complete_openai_usage_fact(
        7,
        UsageEvidenceSource::ProviderReported,
        UsageFinality::NonFinal,
        true,
    ));
    let completeness_changed = build(complete_openai_usage_fact(
        7,
        UsageEvidenceSource::ProviderReported,
        UsageFinality::Final,
        false,
    ));

    assert!(baseline.usage_fact().is_some());
    assert_ne!(baseline.content_sha256(), quantity_changed.content_sha256());
    assert_ne!(baseline.content_sha256(), source_changed.content_sha256());
    assert_ne!(baseline.content_sha256(), finality_changed.content_sha256());
    assert_ne!(
        baseline.content_sha256(),
        completeness_changed.content_sha256()
    );

    assert_eq!(
        EvidenceEnvelopeV11::try_new_with_usage_fact(
            request_id.clone(),
            record,
            None,
            Vec::new(),
            Vec::new(),
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::UsageFactInvalid,
    );
    let models = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    assert_eq!(
        EvidenceEnvelopeV11::try_new_with_usage_fact(
            models.request_id.clone(),
            models,
            baseline.usage_fact().cloned(),
            Vec::new(),
            Vec::new(),
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::UsageFactInvalid,
    );
}

#[test]
fn canonical_v11_model_free_fact_is_explicit_and_has_no_rating_context() {
    let record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let usage = complete_openai_usage_fact(
        7,
        UsageEvidenceSource::ProviderReported,
        UsageFinality::Final,
        true,
    );
    let (_, _, reported) =
        test_cost_evidence_for_record(&record, Some(&usage)).expect("reported fixture");
    let fact = rate_model_free_cost_fact(&usage, rating_request_outcome(&record))
        .expect("FREE CostFact should build");
    let envelope = EvidenceEnvelopeV11::try_new_with_cost_evidence(
        record.request_id.clone(),
        record,
        Some(usage),
        None,
        Some(fact),
        reported,
        Vec::new(),
        Vec::new(),
    )
    .expect("FREE V11 envelope should validate");
    let canonical = String::from_utf8(envelope.canonical_bytes()).unwrap();
    assert!(canonical.contains("\"billing_mode\":\"FREE\""));
    assert!(canonical.contains("\"non_billable_reason\":\"MODEL_FREE\""));
    assert!(canonical.contains("\"status\":\"NOT_BILLABLE\""));
    assert!(canonical.contains("\"rating_context\":null"));
}

#[test]
fn v11_cost_evidence_invariants_and_canonical_order_are_enforced() {
    let record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let usage = complete_openai_usage_fact(
        7,
        UsageEvidenceSource::ProviderReported,
        UsageFinality::Final,
        true,
    );
    let (context, cost, reported) =
        test_cost_evidence_for_record(&record, Some(&usage)).expect("V11 cost fixtures");
    let build = |context, cost, reported| {
        EvidenceEnvelopeV11::try_new_with_cost_evidence(
            record.request_id.clone(),
            record.clone(),
            Some(usage.clone()),
            context,
            cost,
            reported,
            Vec::new(),
            Vec::new(),
        )
    };
    let valid = build(context.clone(), cost.clone(), reported.clone()).unwrap();
    let canonical = String::from_utf8(valid.canonical_bytes()).unwrap();
    let context_position = canonical.find("\"rating_context\":{").unwrap();
    let cost_position = canonical.find("\"cost_fact\":{").unwrap();
    let lines_position = canonical.find("\"lines\":").unwrap();
    let issues_position = canonical.find("\"issues\":").unwrap();
    let reported_position = canonical.find("\"reported_cost_evidence\":{").unwrap();
    assert!(context_position < cost_position);
    assert!(cost_position < lines_position && lines_position < issues_position);
    assert!(issues_position < reported_position);
    assert_eq!(valid.rating_context(), context.as_ref());
    assert_eq!(valid.initial_cost_fact(), cost.as_ref());
    assert_eq!(valid.reported_cost_evidence(), reported.as_ref());

    assert_eq!(
        build(None, cost.clone(), reported.clone()).unwrap_err(),
        EvidenceEnvelopeValidationError::RatingContextInvalid,
    );
    assert_eq!(
        build(context.clone(), None, reported.clone()).unwrap_err(),
        EvidenceEnvelopeValidationError::InitialCostFactInvalid,
    );
    let without_reported = build(context.clone(), cost.clone(), None).unwrap();
    assert!(without_reported.reported_cost_evidence().is_none());
    assert_ne!(without_reported.content_sha256(), valid.content_sha256());

    let mismatched_usage = complete_openai_usage_fact(
        8,
        UsageEvidenceSource::ProviderReported,
        UsageFinality::Final,
        true,
    );
    let mismatched_cost = rate_cost_fact(RatingEngineInput {
        request_outcome: RatingRequestOutcome::Succeeded,
        usage: &mismatched_usage,
        context: context.as_ref(),
    })
    .unwrap();
    assert_eq!(
        build(context.clone(), Some(mismatched_cost), reported.clone()).unwrap_err(),
        EvidenceEnvelopeValidationError::InitialCostFactInvalid,
    );

    let changed_reported = ReportedCostEvidence::try_new(
        cyder_domain::enums::ReportedCostProfile::None,
        cyder_domain::cost::rating::ReportedCostState::Absent,
        None,
        None,
        None,
        None,
        None,
        record.timing.completed_at.saturating_sub(1),
    )
    .unwrap();
    let changed = build(context, cost, Some(changed_reported)).unwrap();
    assert_ne!(valid.content_sha256(), changed.content_sha256());
    assert_ne!(valid.canonical_size_bytes(), 0);
    assert_eq!(valid.canonical_size_bytes(), valid.canonical_bytes().len());
}

#[test]
fn v11_not_billable_and_not_dispatched_shapes_are_explicit() {
    let mut count_tokens = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
    count_tokens.operation = RequestOperation::CountTokens;
    count_tokens
        .target
        .as_mut()
        .unwrap()
        .source
        .as_mut()
        .unwrap()
        .upstream_protocol = UpstreamProtocol::Gemini;
    let usage = UsageFact::freeze(
        cyder_domain::usage::UsageObservation::dispatched(UsageProducerProfile::GeminiCountTokens),
        UsageFinality::Final,
    )
    .unwrap()
    .fact;
    let (context, cost, reported) =
        test_cost_evidence_for_record(&count_tokens, Some(&usage)).unwrap();
    assert!(context.is_none());
    assert_eq!(
        cost.as_ref().unwrap().status(),
        cyder_domain::cost::rating::RatingStatus::NotBillable
    );
    let valid = EvidenceEnvelopeV11::try_new_with_cost_evidence(
        count_tokens.request_id.clone(),
        count_tokens.clone(),
        Some(usage.clone()),
        None,
        cost.clone(),
        reported.clone(),
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    assert!(valid.rating_context().is_none());

    let target = count_tokens.target.as_ref().unwrap();
    let source = target.source.as_ref().unwrap();
    let illegal_context = RatingContextSnapshot::try_new(
        count_tokens.timing.received_at,
        target.provider.id,
        target.model.id,
        source.id,
        None,
        None,
        None,
        cyder_domain::cost::rating::RatingContextState::MissingBinding,
    )
    .unwrap();
    assert_eq!(
        EvidenceEnvelopeV11::try_new_with_cost_evidence(
            count_tokens.request_id.clone(),
            count_tokens,
            Some(usage),
            Some(illegal_context),
            cost,
            reported,
            Vec::new(),
            Vec::new(),
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::RatingContextInvalid,
    );

    let models = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let stray_reported = ReportedCostEvidence::try_new(
        cyder_domain::enums::ReportedCostProfile::None,
        cyder_domain::cost::rating::ReportedCostState::Absent,
        None,
        None,
        None,
        None,
        None,
        models.timing.completed_at,
    )
    .unwrap();
    assert_eq!(
        EvidenceEnvelopeV11::try_new_with_cost_evidence(
            models.request_id.clone(),
            models,
            None,
            None,
            None,
            Some(stray_reported),
            Vec::new(),
            Vec::new(),
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::InitialCostFactInvalid,
    );
}

fn expected_canonical_with_artifacts(artifact_json: &str) -> String {
    let zero = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_000));
    let canonical = String::from_utf8(zero.canonical_bytes()).expect("canonical JSON is UTF-8");
    let prefix = canonical
        .strip_suffix("\"artifact_initial_manifests\":[]}")
        .expect("zero-Artifact canonical fixture has the fixed terminal field");
    format!("{prefix}\"artifact_initial_manifests\":{artifact_json}}}")
}

#[test]
fn canonical_v11_one_complete_artifact_golden_bytes_and_digest_are_stable() {
    let manifest = complete_manifest(
        REQUEST_ID,
        ArtifactKindV4::DownstreamRequest,
        1_700_000_000_030,
    );
    let envelope = envelope_with_artifacts(
        models_list_record_fixture(REQUEST_ID, 1_700_000_000_000),
        vec![manifest],
    );
    let expected_artifacts = concat!(
        r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"DOWNSTREAM_REQUEST","capture_outcome":"COMPLETE","partial_reason":null,"failure_code":null,"body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":"GZIP_V1","content_type":"JSON","content_encoding":"IDENTITY","original_size_bytes":11,"stored_size_bytes":31,"content_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","object_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","storage_backend":"LOCAL","object_key":"objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/downstream-request.body.gz","captured_at":1700000000030}]"#,
    );

    assert_eq!(
        String::from_utf8(envelope.canonical_bytes()).unwrap(),
        expected_canonical_with_artifacts(expected_artifacts),
    );
    assert_eq!(
        envelope.content_sha256(),
        "c218ef2870348a0657afe1e26aba05bea31e3969ab094bba5f2ff883b49cf31c"
    );
    assert_eq!(envelope.artifact_initial_manifests().len(), 1);
}

#[test]
fn canonical_v11_digest_is_storage_backend_sensitive() {
    let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let local = envelope_with_artifacts(
        record.clone(),
        vec![complete_manifest_with_backend(
            REQUEST_ID,
            ArtifactKindV4::DownstreamRequest,
            1_700_000_000_030,
            cyder_domain::request_evidence::ArtifactStorageBackendV4::Local,
        )],
    );
    let s3 = envelope_with_artifacts(
        record,
        vec![complete_manifest_with_backend(
            REQUEST_ID,
            ArtifactKindV4::DownstreamRequest,
            1_700_000_000_030,
            cyder_domain::request_evidence::ArtifactStorageBackendV4::S3,
        )],
    );

    assert_ne!(local.content_sha256(), s3.content_sha256());
    assert!(
        String::from_utf8(s3.canonical_bytes())
            .unwrap()
            .contains("\"storage_backend\":\"S3\"")
    );
}

#[test]
fn canonical_v11_two_mixed_artifact_golden_bytes_and_digest_are_stable() {
    let downstream = failed_manifest(
        REQUEST_ID,
        ArtifactKindV4::DownstreamRequest,
        1_700_000_000_030,
    );
    let upstream = complete_manifest(
        REQUEST_ID,
        ArtifactKindV4::UpstreamRequest,
        1_700_000_000_040,
    );
    let envelope = envelope_with_artifacts(
        models_list_record_fixture(REQUEST_ID, 1_700_000_000_000),
        vec![downstream, upstream],
    );
    let expected_artifacts = concat!(
        r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"DOWNSTREAM_REQUEST","capture_outcome":"FAILED","partial_reason":null,"failure_code":"BODY_READ_FAILED","body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":null,"content_type":"UNKNOWN","content_encoding":"OTHER","original_size_bytes":null,"stored_size_bytes":null,"content_sha256":null,"object_sha256":null,"storage_backend":null,"object_key":null,"captured_at":1700000000030},{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"UPSTREAM_REQUEST","capture_outcome":"COMPLETE","partial_reason":null,"failure_code":null,"body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":"GZIP_V1","content_type":"JSON","content_encoding":"IDENTITY","original_size_bytes":11,"stored_size_bytes":31,"content_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","object_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","storage_backend":"LOCAL","object_key":"objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.body.gz","captured_at":1700000000040}]"#,
    );

    let canonical = String::from_utf8(envelope.canonical_bytes()).unwrap();
    assert_eq!(
        canonical,
        expected_canonical_with_artifacts(expected_artifacts),
    );
    assert_eq!(
        envelope.content_sha256(),
        "ab64aa8d2c411a0523d8634232050386126477d43c7988e84856e0d674f44244"
    );
    for current_state_field in [
        "object_state",
        "object_state_updated_at",
        "last_verified_at",
    ] {
        assert!(!canonical.contains(current_state_field));
    }
}

#[test]
fn canonical_v11_full_diagnostic_and_artifact_golden_is_stable() {
    let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let envelope = EvidenceEnvelopeV11::try_new(
        record.request_id.clone(),
        record,
        diagnostic_events(true, 3),
        vec![
            failed_manifest(
                REQUEST_ID,
                ArtifactKindV4::DownstreamRequest,
                1_700_000_000_030,
            ),
            complete_manifest(
                REQUEST_ID,
                ArtifactKindV4::UpstreamRequest,
                1_700_000_000_040,
            ),
        ],
    )
    .expect("full Diagnostic/Artifact Envelope V11 should be valid");
    let expected_diagnostics = concat!(
        r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","sequence":1,"scope":"API_KEY_GOVERNANCE","stage":"governance","kind":"GOVERNANCE_ADMITTED","event_schema_version":3,"occurred_after_ms":0,"summary":{"value":"API Key governance admitted the request.","truncated":false,"original_bytes":40},"detail":{"detail_kind":"GOVERNANCE_ADMITTED"}},{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","sequence":2,"scope":"PROVIDER_KEY","stage":"governance","kind":"PROVIDER_KEY_SELECTED","event_schema_version":3,"occurred_after_ms":1,"summary":{"value":"Selected Provider Key 17 using QUEUE from 3 eligible keys.","truncated":false,"original_bytes":58},"detail":{"detail_kind":"PROVIDER_KEY_SELECTED","detail":{"strategy":"QUEUE","eligible_count":3,"provider_key_id":17}}}]"#,
    );
    let expected_artifacts = concat!(
        r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"DOWNSTREAM_REQUEST","capture_outcome":"FAILED","partial_reason":null,"failure_code":"BODY_READ_FAILED","body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":null,"content_type":"UNKNOWN","content_encoding":"OTHER","original_size_bytes":null,"stored_size_bytes":null,"content_sha256":null,"object_sha256":null,"storage_backend":null,"object_key":null,"captured_at":1700000000030},{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"UPSTREAM_REQUEST","capture_outcome":"COMPLETE","partial_reason":null,"failure_code":null,"body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":"GZIP_V1","content_type":"JSON","content_encoding":"IDENTITY","original_size_bytes":11,"stored_size_bytes":31,"content_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","object_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","storage_backend":"LOCAL","object_key":"objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.body.gz","captured_at":1700000000040}]"#,
    );
    let expected = expected_canonical_with_artifacts(expected_artifacts).replacen(
        "\"diagnostic_events\":[]",
        &format!("\"diagnostic_events\":{expected_diagnostics}"),
        1,
    );

    assert_eq!(
        String::from_utf8(envelope.canonical_bytes()).unwrap(),
        expected
    );
    assert_eq!(
        envelope.content_sha256(),
        "918a06b6d2f925d9e5906b2a58799ef8d8284313d11f95c57d7e0337e4f5eb01"
    );
    assert_eq!(envelope.diagnostic_events().len(), 2);
    assert_eq!(envelope.artifact_initial_manifests().len(), 2);
}

#[test]
fn canonical_v11_partial_reason_is_stable_and_participates_in_the_digest() {
    let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let timeout = envelope_with_artifacts(
        record.clone(),
        vec![partial_manifest(
            REQUEST_ID,
            ArtifactKindV4::UpstreamResponse,
            ArtifactPartialReasonV4::Timeout,
            1_700_000_000_050,
        )],
    );
    let expected_artifacts = concat!(
        r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"UPSTREAM_RESPONSE","capture_outcome":"PARTIAL","partial_reason":"TIMEOUT","failure_code":null,"body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":"GZIP_V1","content_type":"TEXT","content_encoding":"IDENTITY","original_size_bytes":7,"stored_size_bytes":27,"content_sha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","object_sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","storage_backend":"LOCAL","object_key":"objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-response.body.gz","captured_at":1700000000050}]"#,
    );
    assert_eq!(
        String::from_utf8(timeout.canonical_bytes()).unwrap(),
        expected_canonical_with_artifacts(expected_artifacts),
    );

    let cancelled = envelope_with_artifacts(
        record,
        vec![partial_manifest(
            REQUEST_ID,
            ArtifactKindV4::UpstreamResponse,
            ArtifactPartialReasonV4::ClientCancelled,
            1_700_000_000_050,
        )],
    );
    assert_ne!(timeout.content_sha256(), cancelled.content_sha256());
    assert_eq!(
        timeout.content_sha256(),
        "ef20e596586a5cdac118a3d989fc0c0082aa39ec68a8be7d092d13c212b38c32"
    );
}

#[test]
fn canonical_v11_four_artifact_golden_digest_order_and_count_are_stable() {
    let manifests = [
        ArtifactKindV4::DownstreamRequest,
        ArtifactKindV4::UpstreamRequest,
        ArtifactKindV4::UpstreamResponse,
        ArtifactKindV4::DownstreamResponse,
    ]
    .into_iter()
    .enumerate()
    .map(|(index, kind)| complete_manifest(REQUEST_ID, kind, 1_700_000_000_030 + index as i64))
    .collect::<Vec<_>>();
    let envelope = envelope_with_artifacts(
        models_list_record_fixture(REQUEST_ID, 1_700_000_000_000),
        manifests,
    );
    let canonical = String::from_utf8(envelope.canonical_bytes()).unwrap();

    assert_eq!(envelope.schema_version(), 11);
    assert_eq!(envelope.artifact_initial_manifests().len(), 4);
    let positions = [
        "\"artifact_kind\":\"DOWNSTREAM_REQUEST\"",
        "\"artifact_kind\":\"UPSTREAM_REQUEST\"",
        "\"artifact_kind\":\"UPSTREAM_RESPONSE\"",
        "\"artifact_kind\":\"DOWNSTREAM_RESPONSE\"",
    ]
    .map(|token| {
        canonical
            .find(token)
            .expect("canonical kind must be present")
    });
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(
        envelope.content_sha256(),
        "92f12a34029da0a822a4f940a4e566ed49ae660773245982ca035d48dc3bcdcd",
    );
}

#[test]
fn artifact_count_identity_order_and_duplicate_are_rejected() {
    let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
    let downstream = complete_manifest(
        REQUEST_ID,
        ArtifactKindV4::DownstreamRequest,
        1_700_000_000_030,
    );
    let upstream = failed_manifest(
        REQUEST_ID,
        ArtifactKindV4::UpstreamRequest,
        1_700_000_000_040,
    );

    assert_eq!(
        EvidenceEnvelopeV11::try_new(
            request_id.clone(),
            record.clone(),
            Vec::new(),
            vec![downstream.clone(), downstream.clone()],
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::ArtifactInitialManifestKindDuplicate,
    );
    assert_eq!(
        EvidenceEnvelopeV11::try_new(
            request_id.clone(),
            record.clone(),
            Vec::new(),
            vec![upstream.clone(), downstream.clone()],
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::ArtifactInitialManifestOrderInvalid,
    );
    assert_eq!(
        EvidenceEnvelopeV11::try_new(
            request_id.clone(),
            record.clone(),
            Vec::new(),
            vec![
                downstream.clone(),
                upstream.clone(),
                complete_manifest(
                    REQUEST_ID,
                    ArtifactKindV4::UpstreamResponse,
                    1_700_000_000_050,
                ),
                complete_manifest(
                    REQUEST_ID,
                    ArtifactKindV4::DownstreamResponse,
                    1_700_000_000_060,
                ),
                downstream,
            ],
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::ArtifactInitialManifestCountTooLarge,
    );

    let wrong_request = failed_manifest(
        "6f1cc9e5-12f7-45eb-a020-71a0b742fef6",
        ArtifactKindV4::DownstreamRequest,
        1_700_000_000_030,
    );
    assert_eq!(
        EvidenceEnvelopeV11::try_new(request_id, record, Vec::new(), vec![wrong_request])
            .unwrap_err(),
        EvidenceEnvelopeValidationError::ArtifactInitialManifestRequestIdMismatch,
    );
}

#[test]
fn invalid_actual_response_facts_are_rejected_before_canonicalization() {
    let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
    for (mode, status) in [
        (ActualResponseMode::NotFormed, Some(200)),
        (ActualResponseMode::NonStreaming, None),
        (ActualResponseMode::Streaming, Some(600)),
    ] {
        let mut record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        record.actual_response_mode = mode;
        record.downstream_http_status = status;
        assert_eq!(
            EvidenceEnvelopeV11::try_new(request_id.clone(), record, Vec::new(), Vec::new(),)
                .unwrap_err(),
            EvidenceEnvelopeValidationError::ActualResponseFactsInvalid,
        );
    }
}

#[test]
fn diagnostic_detail_and_sequence_changes_participate_in_the_digest() {
    let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let original = envelope_with_events(record.clone(), diagnostic_events(true, 3));
    let changed_detail = envelope_with_events(record.clone(), diagnostic_events(true, 4));
    let changed_sequence = envelope_with_events(record, diagnostic_events(false, 3));

    assert_ne!(original.content_sha256(), changed_detail.content_sha256());
    assert_ne!(original.content_sha256(), changed_sequence.content_sha256());
    assert_eq!(original.diagnostic_events().len(), 2);
    let canonical = String::from_utf8(original.canonical_bytes()).unwrap();
    for database_generated_field in ["request_record_id", "event_id", "persisted_at"] {
        assert!(
            !canonical.contains(database_generated_field),
            "database-generated field leaked into canonical V11: {database_generated_field}"
        );
    }
}

#[test]
fn transform_typed_field_not_present_in_summary_participates_in_the_digest() {
    let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let without_origin = envelope_with_events(record.clone(), transform_events(None));
    let with_origin = envelope_with_events(
        record,
        transform_events(Some(TransformFailureOrigin::DownstreamInput)),
    );

    assert_eq!(
        without_origin.diagnostic_events()[0].summary(),
        with_origin.diagnostic_events()[0].summary(),
    );
    assert_ne!(
        without_origin.content_sha256(),
        with_origin.content_sha256(),
        "failure_origin must participate in the canonical V11 digest",
    );
}

#[test]
fn maximum_event_and_text_bounds_use_the_single_pass_size_and_digest_writer() {
    let target = "x".repeat(MAX_DIAGNOSTIC_TEXT_BYTES_V1 + 1);
    let events = DiagnosticCollectorV3::full_contract_for_test(
        RequestRecordId::parse(REQUEST_ID).unwrap(),
        &target,
    )
    .into_events();
    assert_eq!(events.len(), MAX_DIAGNOSTIC_EVENTS_V3 - 2);
    assert_eq!(
        events.last().unwrap().kind(),
        DiagnosticEventKindV3::CollectionTruncated
    );

    let envelope = envelope_with_events(
        success_record_fixture(REQUEST_ID, 1_700_000_000_000),
        events,
    );
    assert!(
        envelope.canonical_size_bytes() > 32 * MAX_DIAGNOSTIC_TEXT_BYTES_V1,
        "the bounded full-contract fixture should still exercise a large canonical payload",
    );
    assert_eq!(envelope.content_sha256().len(), 64);
    assert!(
        envelope.canonical_size_bytes() < 268_435_456,
        "the bounded full V11 fixture must fit the default writer byte budget",
    );

    let source = include_str!("../../../../crates/domain/src/request_evidence/envelope.rs");
    let constructor = source
        .split("pub fn try_new(")
        .nth(1)
        .expect("V11 constructor should exist")
        .split("pub fn request_id")
        .next()
        .expect("constructor should precede accessors");
    assert!(constructor.contains("serde_json::to_writer"));
    assert!(!constructor.contains("serde_json::to_vec"));
}

#[test]
fn invalid_diagnostic_identity_sequence_version_mapping_and_count_are_rejected() {
    let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
    let valid = diagnostic_events(true, 3);

    let mut wrong_request = valid.clone();
    wrong_request[0].set_request_id_for_test(
        RequestRecordId::parse("6f1cc9e5-12f7-45eb-a020-71a0b742fef6").unwrap(),
    );
    assert_eq!(
        EvidenceEnvelopeV11::try_new(
            request_id.clone(),
            record.clone(),
            wrong_request,
            Vec::new(),
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::DiagnosticEventRequestIdMismatch
    );

    let mut wrong_sequence = valid.clone();
    wrong_sequence[0].set_sequence_for_test(2);
    assert_eq!(
        EvidenceEnvelopeV11::try_new(
            request_id.clone(),
            record.clone(),
            wrong_sequence,
            Vec::new(),
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::DiagnosticEventSequenceInvalid
    );

    let mut wrong_version = valid.clone();
    wrong_version[0].set_schema_version_for_test(1);
    assert_eq!(
        EvidenceEnvelopeV11::try_new(
            request_id.clone(),
            record.clone(),
            wrong_version,
            Vec::new(),
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::UnsupportedDiagnosticEventVersion
    );

    let mut wrong_mapping = valid.clone();
    wrong_mapping[0].set_scope_for_test(DiagnosticScopeV3::Source);
    assert_eq!(
        EvidenceEnvelopeV11::try_new(
            request_id.clone(),
            record.clone(),
            wrong_mapping,
            Vec::new(),
        )
        .unwrap_err(),
        EvidenceEnvelopeValidationError::DiagnosticEventMappingInvalid
    );

    let too_many = vec![valid[0].clone(); MAX_DIAGNOSTIC_EVENTS_V3 + 1];
    assert_eq!(
        EvidenceEnvelopeV11::try_new(request_id, record, too_many, Vec::new()).unwrap_err(),
        EvidenceEnvelopeValidationError::DiagnosticEventCountTooLarge
    );
}

#[test]
fn request_id_mismatch_is_rejected() {
    let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let error = EvidenceEnvelopeV11::try_new(
        RequestRecordId::parse("6f1cc9e5-12f7-45eb-a020-71a0b742fef6").unwrap(),
        record,
        Vec::new(),
        Vec::new(),
    )
    .unwrap_err();
    assert_eq!(error, EvidenceEnvelopeValidationError::RequestIdMismatch);
}

#[test]
fn persisted_fact_changes_the_digest() {
    let original = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_000));
    let changed = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_001));
    assert_ne!(original.content_sha256(), changed.content_sha256());
}

#[test]
fn every_persisted_fact_group_participates_in_the_digest() {
    let original = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let original_digest = envelope(original.clone()).content_sha256().to_string();
    let mutations: Vec<Box<dyn Fn(&mut RequestRecord)>> = vec![
        Box::new(|record| record.api_key.name.push_str("-changed")),
        Box::new(|record| record.downstream_method = "PUT".to_string()),
        Box::new(|record| {
            record
                .target
                .as_mut()
                .unwrap()
                .provider
                .name
                .push_str("-changed")
        }),
        Box::new(|record| record.upstream.as_mut().unwrap().http_status = Some(201)),
        Box::new(|record| record.outcome.visibility = ResponseVisibility::BodyStarted),
        Box::new(|record| record.actual_response_mode = ActualResponseMode::Streaming),
        Box::new(|record| record.downstream_http_status = Some(201)),
        Box::new(|record| record.timing.max_upstream_response_idle_ms = Some(11)),
    ];

    for mutate in mutations {
        let mut changed = original.clone();
        mutate(&mut changed);
        assert_ne!(
            envelope(changed).content_sha256(),
            original_digest,
            "a persisted fact group was omitted from canonical V11"
        );
    }
}
