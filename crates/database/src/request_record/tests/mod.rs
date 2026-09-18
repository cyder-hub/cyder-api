use super::*;
use super::{
    error::{EvidenceTransactionError, classify_diesel_error, classify_transaction_error},
    persist::PersistEnvelopeFailpoint,
    query::{CursorCodecError, KeysetCursor, decode_cursor, encode_cursor, filters_fingerprint},
};
use crate::{TestDatabase, error::PersistenceError, runtime::DatabaseBackendKind};
use cyder_domain::{
    enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, RequestRecordStatus,
        UpstreamProtocol,
    },
    request_evidence::{
        ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
        ArtifactInitialManifestV4, ArtifactKindV4, ArtifactObjectKeyV1, ArtifactObjectStateV4,
        ArtifactStorageBackendV4, CompleteArtifactManifestInputV4, DiagnosticCollectorV5,
        EvidenceEnvelopeV16, EvidenceEnvelopeV16Input, FailedArtifactManifestInputV4,
        LogicalModelSnapshot, MAX_DIAGNOSTIC_EVENTS_V5, RequestRecord, RequestRecordId,
    },
    usage::{
        UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
        UsageProducerProfile,
    },
};

fn success_record(request_id: &str, received_at: i64) -> RequestRecord {
    success_record_fixture(request_id, received_at)
}

fn envelope_input(record: RequestRecord) -> EvidenceEnvelopeV16Input {
    let base = super::fixtures::terminal_envelope_fixture(record)
        .expect("valid current fixture admission");
    EvidenceEnvelopeV16Input {
        request_record: base.request_record().clone(),
        usage_fact: base.usage_fact().cloned(),
        billing_context: base.billing_context().cloned(),
        rating_context: base.rating_context().cloned(),
        initial_cost_fact: base.initial_cost_fact().cloned(),
        usd_initial_capture: base.usd_initial_capture().cloned(),
        terminal_credit: None,
        diagnostic_events: base.diagnostic_events().to_vec(),
        artifact_initial_manifests: base.artifact_initial_manifests().to_vec(),
    }
}

fn envelope(record: RequestRecord) -> EvidenceEnvelopeV16 {
    EvidenceEnvelopeV16::try_new(envelope_input(record))
        .expect("current V15 fixture should validate")
}

fn envelope_with_usage_and_artifacts(
    record: RequestRecord,
    usage: UsageFact,
    diagnostics: Vec<cyder_domain::request_evidence::DiagnosticEventV5>,
    artifacts: Vec<ArtifactInitialManifestV4>,
) -> EvidenceEnvelopeV16 {
    let mut input = envelope_input(record);
    input.usage_fact = Some(usage);
    input.initial_cost_fact = cyder_domain::request_evidence::build_initial_cost_fact(
        &input.request_record,
        input.usage_fact.as_ref(),
        input.billing_context.as_ref(),
        input.rating_context.as_ref(),
    )
    .unwrap();
    input.diagnostic_events = diagnostics;
    input.artifact_initial_manifests = artifacts;
    EvidenceEnvelopeV16::try_new(input).expect("current observed-usage fixture should validate")
}

fn usage_fact() -> UsageFact {
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    observation
        .observe_meter(
            UsageMeter::TokenUncachedInput,
            7,
            UsageEvidenceSource::ProviderReported,
        )
        .unwrap();
    UsageFact::freeze(observation, UsageFinality::Final)
        .unwrap()
        .fact
}

fn artifact_manifests(request_id: &RequestRecordId) -> Vec<ArtifactInitialManifestV4> {
    vec![
        ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
            request_id: request_id.clone(),
            artifact_kind: ArtifactKindV4::DownstreamRequest,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 11,
            stored_size_bytes: 31,
            content_sha256: "a".repeat(64),
            object_sha256: "b".repeat(64),
            storage_backend: ArtifactStorageBackendV4::Local,
            object_key: ArtifactObjectKeyV1::for_request(
                request_id,
                ArtifactKindV4::DownstreamRequest,
            ),
            captured_at: 1_700_000_000_030,
        })
        .unwrap(),
        ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: request_id.clone(),
            artifact_kind: ArtifactKindV4::UpstreamRequest,
            failure_code: ArtifactFailureCodeV4::BodyReadFailed,
            content_type: ArtifactContentTypeV4::Unknown,
            content_encoding: ArtifactContentEncodingV4::Other,
            original_size_bytes: None,
            captured_at: 1_700_000_000_040,
        })
        .unwrap(),
    ]
}

fn full_diagnostic_envelope(record: RequestRecord) -> EvidenceEnvelopeV16 {
    let diagnostics = DiagnosticCollectorV5::full_non_patch_contract_for_record_for_test(
        &record,
        &"diagnostic-target.".repeat(128),
    )
    .into_events();
    assert!(
        (32..=MAX_DIAGNOSTIC_EVENTS_V5).contains(&diagnostics.len()),
        "non-Patch diagnostic fixture should cover the bounded typed union"
    );
    let artifacts = artifact_manifests(record.request_id());
    let mut input = envelope_input(record);
    input.diagnostic_events = diagnostics;
    input.artifact_initial_manifests = artifacts;
    EvidenceEnvelopeV16::try_new(input).expect("current full diagnostics fixture should validate")
}

mod artifact;
mod contract;
mod credit;
mod diagnostic;
mod persist;
mod query;
