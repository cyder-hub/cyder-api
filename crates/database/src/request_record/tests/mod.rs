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
        ArtifactStorageBackendV4, CompleteArtifactManifestInputV4, DiagnosticCollectorV3,
        EvidenceEnvelopeV11, EvidenceEnvelopeV12, FailedArtifactManifestInputV4,
        LogicalModelSnapshot, MAX_DIAGNOSTIC_EVENTS_V3, RequestRecord, RequestRecordId,
        VersionedEvidenceEnvelope,
    },
    usage::{
        UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
        UsageProducerProfile,
    },
};

fn success_record(request_id: &str, received_at: i64) -> RequestRecord {
    success_record_fixture(request_id, received_at)
}

fn envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
    EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
        .expect("test RequestRecord should form a valid Envelope")
}

fn envelope_v12(record: RequestRecord) -> EvidenceEnvelopeV12 {
    EvidenceEnvelopeV12::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
        .expect("test RequestRecord should form a valid V12 Envelope")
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

fn full_diagnostic_envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
    let diagnostics = DiagnosticCollectorV3::full_non_patch_contract_for_test(
        record.request_id.clone(),
        &"diagnostic-target.".repeat(128),
    )
    .into_events();
    assert!(
        (32..=MAX_DIAGNOSTIC_EVENTS_V3).contains(&diagnostics.len()),
        "non-Patch diagnostic fixture should cover the bounded typed union"
    );
    let artifacts = artifact_manifests(&record.request_id);
    EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, diagnostics, artifacts)
        .expect("full diagnostic fixture should form a valid Envelope")
}

mod artifact;
mod contract;
mod diagnostic;
mod persist;
mod query;
