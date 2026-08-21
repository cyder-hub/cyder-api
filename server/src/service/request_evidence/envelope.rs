use std::{collections::BTreeMap, io::Write};

use serde::{Serialize, Serializer, ser::SerializeSeq};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    cost::{
        COST_SNAPSHOT_SCHEMA_VERSION_V1, ChargeKind, CostDetailLine, CostSnapshot, CostUnit,
        MeterKey,
    },
    schema::enum_def::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ModelKind, ProxyErrorCode,
        RequestOperation, RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase,
        UpstreamProfileType, UpstreamProtocol,
    },
    service::artifact::{ArtifactInitialManifestV4, ArtifactKindV4, ArtifactOwnershipGuard},
};

use super::{
    ApiKeySnapshot, CostSummary, DiagnosticEventKindV2, DiagnosticEventV2, ErrorFacts,
    MAX_DIAGNOSTIC_EVENTS_V2, ModelSnapshot, NormalizedText, ProviderKeySnapshot, ProviderSnapshot,
    RequestRecord, RequestRecordId, RequestTiming, SourceSnapshot, TargetSnapshot,
    UpstreamSnapshot, UrlSnapshot, UsageSummary, validate_actual_response,
};

pub(crate) const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V7: u32 = 7;
pub(crate) const MAX_ARTIFACT_INITIAL_MANIFESTS_V4: usize = 4;
pub(crate) const MAX_RUNTIME_COST_ITEMS: usize = 8;
pub(crate) const MAX_RUNTIME_COST_WARNINGS: usize = 10;
pub(crate) const MAX_RUNTIME_COST_DETAIL_ATTRIBUTES: usize = 3;

/// Immutable, process-local payload admitted by the reliable evidence writer.
///
/// The canonical representation is streamed into a counter and SHA-256. The
/// writer never retains a second full canonical byte buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvidenceEnvelopeV7 {
    request_id: RequestRecordId,
    request_record: RequestRecord,
    diagnostic_events: Vec<DiagnosticEventV2>,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    _artifact_ownership: Vec<ArtifactOwnershipGuard>,
    canonical_size_bytes: usize,
    content_sha256: String,
    _sealed: (),
}

impl EvidenceEnvelopeV7 {
    pub(crate) fn try_new(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        diagnostic_events: Vec<DiagnosticEventV2>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        Self::validate_frozen_parts(&request_id, &request_record, &diagnostic_events)?;
        validate_artifact_initial_manifests(&request_id, &artifact_initial_manifests)?;

        let canonical = CanonicalEnvelopeV7::new(
            &request_id,
            &request_record,
            &diagnostic_events,
            &artifact_initial_manifests,
        );
        let mut writer = DigestCountingWriter::default();
        serde_json::to_writer(&mut writer, &canonical)
            .map_err(|_| EvidenceEnvelopeValidationError::CanonicalEncodingFailed)?;
        let (canonical_size_bytes, content_sha256) = writer.finish();

        Ok(Self {
            request_id,
            request_record,
            diagnostic_events,
            artifact_initial_manifests,
            _artifact_ownership: Vec::new(),
            canonical_size_bytes,
            content_sha256,
            _sealed: (),
        })
    }

    pub(crate) fn validate_frozen_parts(
        request_id: &RequestRecordId,
        request_record: &RequestRecord,
        diagnostic_events: &[DiagnosticEventV2],
    ) -> Result<(), EvidenceEnvelopeValidationError> {
        if request_id != &request_record.request_id {
            return Err(EvidenceEnvelopeValidationError::RequestIdMismatch);
        }
        validate_actual_response(
            request_record.actual_response_mode,
            request_record.downstream_http_status,
        )
        .map_err(|_| EvidenceEnvelopeValidationError::ActualResponseFactsInvalid)?;
        validate_cost_snapshot(
            request_record
                .cost_summary
                .as_ref()
                .map(|cost| &cost.snapshot),
        )?;
        validate_diagnostic_events(request_id, diagnostic_events)
    }

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V7
    }

    pub(crate) fn request_record(&self) -> &RequestRecord {
        &self.request_record
    }

    pub(crate) fn diagnostic_events(&self) -> &[DiagnosticEventV2] {
        &self.diagnostic_events
    }

    pub(crate) fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        &self.artifact_initial_manifests
    }

    pub(crate) fn retain_artifact_ownership(
        mut self,
        ownership: Vec<ArtifactOwnershipGuard>,
    ) -> Self {
        debug_assert!(ownership.iter().all(|guard| {
            self.artifact_initial_manifests
                .iter()
                .any(|manifest| guard.matches(manifest.request_id(), manifest.artifact_kind()))
        }));
        self._artifact_ownership = ownership;
        self
    }

    pub(crate) const fn canonical_size_bytes(&self) -> usize {
        self.canonical_size_bytes
    }

    pub(crate) fn content_sha256(&self) -> &str {
        &self.content_sha256
    }

    #[cfg(test)]
    fn canonical_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&CanonicalEnvelopeV7::new(
            &self.request_id,
            &self.request_record,
            &self.diagnostic_events,
            &self.artifact_initial_manifests,
        ))
        .expect("canonical V7 test encoding should succeed")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum EvidenceEnvelopeValidationError {
    #[error("evidence envelope request_id does not match RequestRecord")]
    RequestIdMismatch,
    #[error("evidence envelope RequestRecord actual response facts are invalid")]
    ActualResponseFactsInvalid,
    #[error("evidence envelope cost snapshot schema version is unsupported")]
    UnsupportedCostSnapshotVersion,
    #[error("evidence envelope cost collection `{field}` exceeds its runtime bound")]
    CostCollectionTooLarge { field: &'static str },
    #[error("evidence envelope diagnostic event count exceeds the V7 collection bound")]
    DiagnosticEventCountTooLarge,
    #[error("evidence envelope diagnostic event request_id does not match the envelope")]
    DiagnosticEventRequestIdMismatch,
    #[error("evidence envelope diagnostic event sequence is not contiguous from one")]
    DiagnosticEventSequenceInvalid,
    #[error("evidence envelope diagnostic event schema version is unsupported")]
    UnsupportedDiagnosticEventVersion,
    #[error("evidence envelope diagnostic event kind/scope/detail mapping is invalid")]
    DiagnosticEventMappingInvalid,
    #[error("evidence envelope collection truncation event must be unique and last")]
    DiagnosticTruncationInvalid,
    #[error("evidence envelope artifact initial manifest count exceeds the V4 collection bound")]
    ArtifactInitialManifestCountTooLarge,
    #[error("evidence envelope artifact initial manifest is invalid")]
    ArtifactInitialManifestInvalid,
    #[error("evidence envelope artifact initial manifest request_id does not match the envelope")]
    ArtifactInitialManifestRequestIdMismatch,
    #[error("evidence envelope artifact initial manifest kind is duplicated")]
    ArtifactInitialManifestKindDuplicate,
    #[error("evidence envelope artifact initial manifests are not in canonical kind order")]
    ArtifactInitialManifestOrderInvalid,
    #[error("evidence envelope canonical encoding failed")]
    CanonicalEncodingFailed,
}

fn validate_artifact_initial_manifests(
    request_id: &RequestRecordId,
    manifests: &[ArtifactInitialManifestV4],
) -> Result<(), EvidenceEnvelopeValidationError> {
    if manifests.len() > MAX_ARTIFACT_INITIAL_MANIFESTS_V4 {
        return Err(EvidenceEnvelopeValidationError::ArtifactInitialManifestCountTooLarge);
    }

    let mut previous_kind: Option<ArtifactKindV4> = None;
    for manifest in manifests {
        manifest
            .validate()
            .map_err(|_| EvidenceEnvelopeValidationError::ArtifactInitialManifestInvalid)?;
        if manifest.request_id() != request_id {
            return Err(EvidenceEnvelopeValidationError::ArtifactInitialManifestRequestIdMismatch);
        }
        if let Some(previous_kind) = previous_kind {
            if previous_kind == manifest.artifact_kind() {
                return Err(EvidenceEnvelopeValidationError::ArtifactInitialManifestKindDuplicate);
            }
            if previous_kind.canonical_order() > manifest.artifact_kind().canonical_order() {
                return Err(EvidenceEnvelopeValidationError::ArtifactInitialManifestOrderInvalid);
            }
        }
        previous_kind = Some(manifest.artifact_kind());
    }
    Ok(())
}

fn validate_diagnostic_events(
    request_id: &RequestRecordId,
    events: &[DiagnosticEventV2],
) -> Result<(), EvidenceEnvelopeValidationError> {
    if events.len() > MAX_DIAGNOSTIC_EVENTS_V2 {
        return Err(EvidenceEnvelopeValidationError::DiagnosticEventCountTooLarge);
    }
    let mut truncation_seen = false;
    for (index, event) in events.iter().enumerate() {
        if event.request_id() != request_id {
            return Err(EvidenceEnvelopeValidationError::DiagnosticEventRequestIdMismatch);
        }
        if usize::from(event.sequence()) != index + 1 {
            return Err(EvidenceEnvelopeValidationError::DiagnosticEventSequenceInvalid);
        }
        if event.event_schema_version() != super::DIAGNOSTIC_EVENT_SCHEMA_VERSION_V2 {
            return Err(EvidenceEnvelopeValidationError::UnsupportedDiagnosticEventVersion);
        }
        if event.scope() != event.detail().scope() || event.kind() != event.detail().kind() {
            return Err(EvidenceEnvelopeValidationError::DiagnosticEventMappingInvalid);
        }
        if event.kind() == DiagnosticEventKindV2::CollectionTruncated {
            if truncation_seen || index + 1 != events.len() {
                return Err(EvidenceEnvelopeValidationError::DiagnosticTruncationInvalid);
            }
            truncation_seen = true;
        }
    }
    Ok(())
}

fn validate_cost_snapshot(
    snapshot: Option<&CostSnapshot>,
) -> Result<(), EvidenceEnvelopeValidationError> {
    let Some(snapshot) = snapshot else {
        return Ok(());
    };
    if snapshot.schema_version != COST_SNAPSHOT_SCHEMA_VERSION_V1 {
        return Err(EvidenceEnvelopeValidationError::UnsupportedCostSnapshotVersion);
    }
    if snapshot.detail_lines.len() > MAX_RUNTIME_COST_ITEMS {
        return Err(EvidenceEnvelopeValidationError::CostCollectionTooLarge {
            field: "cost_snapshot.detail_lines",
        });
    }
    if snapshot.unmatched_items.len() > MAX_RUNTIME_COST_ITEMS {
        return Err(EvidenceEnvelopeValidationError::CostCollectionTooLarge {
            field: "cost_snapshot.unmatched_items",
        });
    }
    if snapshot
        .detail_lines
        .len()
        .checked_add(snapshot.unmatched_items.len())
        .is_none_or(|items| items > MAX_RUNTIME_COST_ITEMS)
    {
        return Err(EvidenceEnvelopeValidationError::CostCollectionTooLarge {
            field: "cost_snapshot.items",
        });
    }
    if snapshot.warnings.len() > MAX_RUNTIME_COST_WARNINGS {
        return Err(EvidenceEnvelopeValidationError::CostCollectionTooLarge {
            field: "cost_snapshot.warnings",
        });
    }
    if snapshot
        .detail_lines
        .iter()
        .any(|line| line.attributes.len() > MAX_RUNTIME_COST_DETAIL_ATTRIBUTES)
    {
        return Err(EvidenceEnvelopeValidationError::CostCollectionTooLarge {
            field: "cost_snapshot.detail_lines.attributes",
        });
    }
    Ok(())
}

#[derive(Default)]
struct DigestCountingWriter {
    digest: Sha256,
    bytes: usize,
}

impl DigestCountingWriter {
    fn finish(self) -> (usize, String) {
        (self.bytes, format!("{:x}", self.digest.finalize()))
    }
}

impl Write for DigestCountingWriter {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(buffer.len())
            .ok_or_else(|| std::io::Error::other("canonical evidence size overflow"))?;
        self.digest.update(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Serialize)]
struct CanonicalEnvelopeV7<'a> {
    schema_version: u32,
    request_id: &'a str,
    request_record: CanonicalRequestRecordV7<'a>,
    diagnostic_events: &'a [DiagnosticEventV2],
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}

impl<'a> CanonicalEnvelopeV7<'a> {
    fn new(
        request_id: &'a RequestRecordId,
        record: &'a RequestRecord,
        diagnostic_events: &'a [DiagnosticEventV2],
        artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
    ) -> Self {
        Self {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V7,
            request_id: request_id.as_str(),
            request_record: CanonicalRequestRecordV7::from(record),
            diagnostic_events,
            artifact_initial_manifests,
        }
    }
}

#[derive(Serialize)]
struct CanonicalRequestRecordV7<'a> {
    identity: CanonicalIdentityV7<'a>,
    request: CanonicalRequestV7<'a>,
    target: Option<CanonicalTargetV7<'a>>,
    upstream: Option<CanonicalUpstreamV7<'a>>,
    outcome: CanonicalOutcomeV7<'a>,
    timing: CanonicalTimingV7,
    usage_summary: Option<CanonicalUsageSummaryV7>,
    cost_summary: Option<CanonicalCostSummaryV7<'a>>,
}

impl<'a> From<&'a RequestRecord> for CanonicalRequestRecordV7<'a> {
    fn from(record: &'a RequestRecord) -> Self {
        Self {
            identity: CanonicalIdentityV7 {
                request_id: record.request_id.as_str(),
                client_request_id: record.client_request_id.as_deref(),
                api_key: CanonicalApiKeyV7::from(&record.api_key),
                client_ip: record.client_ip.as_deref(),
            },
            request: CanonicalRequestV7 {
                operation: record.operation,
                downstream_protocol: record.downstream_protocol,
                stream_mode: record.stream_mode,
                downstream_method: &record.downstream_method,
                downstream_request_url: record
                    .downstream_request_url
                    .as_ref()
                    .map(CanonicalUrlV7::from),
                requested_model_name: record.requested_model_name.as_deref(),
                base_requested_model_name: record.base_requested_model_name.as_deref(),
                resolved_patch_suffix: record.resolved_patch_suffix.as_deref(),
            },
            target: record.target.as_ref().map(CanonicalTargetV7::from),
            upstream: record.upstream.as_ref().map(CanonicalUpstreamV7::from),
            outcome: CanonicalOutcomeV7::from(record),
            timing: CanonicalTimingV7::from(&record.timing),
            usage_summary: record
                .usage_summary
                .as_ref()
                .map(CanonicalUsageSummaryV7::from),
            cost_summary: record
                .cost_summary
                .as_ref()
                .map(CanonicalCostSummaryV7::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalIdentityV7<'a> {
    request_id: &'a str,
    client_request_id: Option<&'a str>,
    api_key: CanonicalApiKeyV7<'a>,
    client_ip: Option<&'a str>,
}

#[derive(Serialize)]
struct CanonicalApiKeyV7<'a> {
    id: i64,
    name: &'a str,
    key_prefix: &'a str,
    key_last4: &'a str,
}

impl<'a> From<&'a ApiKeySnapshot> for CanonicalApiKeyV7<'a> {
    fn from(value: &'a ApiKeySnapshot) -> Self {
        Self {
            id: value.id,
            name: &value.name,
            key_prefix: &value.key_prefix,
            key_last4: &value.key_last4,
        }
    }
}

#[derive(Serialize)]
struct CanonicalRequestV7<'a> {
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    stream_mode: RequestStreamMode,
    downstream_method: &'a str,
    downstream_request_url: Option<CanonicalUrlV7<'a>>,
    requested_model_name: Option<&'a str>,
    base_requested_model_name: Option<&'a str>,
    resolved_patch_suffix: Option<&'a str>,
}

#[derive(Serialize)]
struct CanonicalUrlV7<'a> {
    value: &'a str,
    truncated: bool,
    original_bytes: usize,
}

impl<'a> From<&'a UrlSnapshot> for CanonicalUrlV7<'a> {
    fn from(value: &'a UrlSnapshot) -> Self {
        Self {
            value: value.value(),
            truncated: value.truncated(),
            original_bytes: value.original_bytes(),
        }
    }
}

#[derive(Serialize)]
struct CanonicalTargetV7<'a> {
    provider: CanonicalProviderV7<'a>,
    model: CanonicalModelV7<'a>,
    source: Option<CanonicalSourceV7<'a>>,
}

impl<'a> From<&'a TargetSnapshot> for CanonicalTargetV7<'a> {
    fn from(value: &'a TargetSnapshot) -> Self {
        Self {
            provider: CanonicalProviderV7::from(&value.provider),
            model: CanonicalModelV7::from(&value.model),
            source: value.source.as_ref().map(CanonicalSourceV7::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalProviderV7<'a> {
    id: i64,
    provider_key: &'a str,
    name: &'a str,
}

impl<'a> From<&'a ProviderSnapshot> for CanonicalProviderV7<'a> {
    fn from(value: &'a ProviderSnapshot) -> Self {
        Self {
            id: value.id,
            provider_key: &value.provider_key,
            name: &value.name,
        }
    }
}

#[derive(Serialize)]
struct CanonicalModelV7<'a> {
    id: i64,
    name: &'a str,
    real_model_name: &'a str,
    model_kind: ModelKind,
}

impl<'a> From<&'a ModelSnapshot> for CanonicalModelV7<'a> {
    fn from(value: &'a ModelSnapshot) -> Self {
        Self {
            id: value.id,
            name: &value.name,
            real_model_name: &value.real_model_name,
            model_kind: value.model_kind,
        }
    }
}

#[derive(Serialize)]
struct CanonicalSourceV7<'a> {
    id: i64,
    profile_type: UpstreamProfileType,
    base_url: Option<CanonicalUrlV7<'a>>,
    upstream_protocol: UpstreamProtocol,
    selection_reason: &'static str,
    provider_key: Option<CanonicalProviderKeyV7<'a>>,
}

impl<'a> From<&'a SourceSnapshot> for CanonicalSourceV7<'a> {
    fn from(value: &'a SourceSnapshot) -> Self {
        Self {
            id: value.id,
            profile_type: value.profile_type,
            base_url: value.base_url.as_ref().map(CanonicalUrlV7::from),
            upstream_protocol: value.upstream_protocol,
            selection_reason: value.selection_reason.as_key(),
            provider_key: value
                .provider_key
                .as_ref()
                .map(CanonicalProviderKeyV7::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalProviderKeyV7<'a> {
    id: i64,
    key_prefix: &'a str,
    key_last4: &'a str,
}

impl<'a> From<&'a ProviderKeySnapshot> for CanonicalProviderKeyV7<'a> {
    fn from(value: &'a ProviderKeySnapshot) -> Self {
        Self {
            id: value.id,
            key_prefix: &value.key_prefix,
            key_last4: &value.key_last4,
        }
    }
}

#[derive(Serialize)]
struct CanonicalUpstreamV7<'a> {
    method: Option<&'a str>,
    request_url: Option<CanonicalUrlV7<'a>>,
    http_status: Option<u16>,
}

impl<'a> From<&'a UpstreamSnapshot> for CanonicalUpstreamV7<'a> {
    fn from(value: &'a UpstreamSnapshot) -> Self {
        Self {
            method: value.method.as_deref(),
            request_url: value.request_url.as_ref().map(CanonicalUrlV7::from),
            http_status: value.http_status,
        }
    }
}

#[derive(Serialize)]
struct CanonicalOutcomeV7<'a> {
    status: RequestRecordStatus,
    stage: ExecutionStage,
    visibility: ResponseVisibility,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<u16>,
    error: Option<CanonicalErrorV7<'a>>,
}

impl<'a> From<&'a RequestRecord> for CanonicalOutcomeV7<'a> {
    fn from(record: &'a RequestRecord) -> Self {
        Self {
            status: record.outcome.status,
            stage: record.outcome.stage,
            visibility: record.outcome.visibility,
            actual_response_mode: record.actual_response_mode,
            downstream_http_status: record.downstream_http_status,
            error: record.outcome.error.as_ref().map(CanonicalErrorV7::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalErrorV7<'a> {
    code: ProxyErrorCode,
    http_status: u16,
    timeout_phase: Option<TimeoutPhase>,
    retry_after_seconds: Option<u64>,
    summary: CanonicalNormalizedTextV7<'a>,
}

impl<'a> From<&'a ErrorFacts> for CanonicalErrorV7<'a> {
    fn from(value: &'a ErrorFacts) -> Self {
        Self {
            code: value.code,
            http_status: value.http_status,
            timeout_phase: value.timeout_phase,
            retry_after_seconds: value.retry_after_seconds,
            summary: CanonicalNormalizedTextV7::from(&value.summary),
        }
    }
}

#[derive(Serialize)]
struct CanonicalNormalizedTextV7<'a> {
    value: &'a str,
    truncated: bool,
    original_bytes: usize,
}

impl<'a> From<&'a NormalizedText> for CanonicalNormalizedTextV7<'a> {
    fn from(value: &'a NormalizedText) -> Self {
        Self {
            value: value.value(),
            truncated: value.truncated(),
            original_bytes: value.original_bytes(),
        }
    }
}

#[derive(Serialize)]
struct CanonicalTimingV7 {
    received_at: i64,
    completed_at: i64,
    total_duration_ms: i64,
    upstream_request_sent_after_ms: Option<i64>,
    upstream_response_headers_after_ms: Option<i64>,
    upstream_first_body_chunk_after_ms: Option<i64>,
    first_response_body_after_ms: Option<i64>,
    first_token_after_ms: Option<i64>,
    max_upstream_response_idle_ms: Option<i64>,
}

impl From<&RequestTiming> for CanonicalTimingV7 {
    fn from(value: &RequestTiming) -> Self {
        Self {
            received_at: value.received_at,
            completed_at: value.completed_at,
            total_duration_ms: value.total_duration_ms,
            upstream_request_sent_after_ms: value.upstream_request_sent_after_ms,
            upstream_response_headers_after_ms: value.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: value.upstream_first_body_chunk_after_ms,
            first_response_body_after_ms: value.first_response_body_after_ms,
            first_token_after_ms: value.first_token_after_ms,
            max_upstream_response_idle_ms: value.max_upstream_response_idle_ms,
        }
    }
}

#[derive(Serialize)]
struct CanonicalUsageSummaryV7 {
    total_input_tokens: i64,
    total_output_tokens: i64,
    input_text_tokens: i64,
    output_text_tokens: i64,
    input_image_tokens: i64,
    output_image_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    reasoning_tokens: i64,
    total_tokens: i64,
}

impl From<&UsageSummary> for CanonicalUsageSummaryV7 {
    fn from(value: &UsageSummary) -> Self {
        Self {
            total_input_tokens: value.total_input_tokens,
            total_output_tokens: value.total_output_tokens,
            input_text_tokens: value.input_text_tokens,
            output_text_tokens: value.output_text_tokens,
            input_image_tokens: value.input_image_tokens,
            output_image_tokens: value.output_image_tokens,
            cache_read_tokens: value.cache_read_tokens,
            cache_write_tokens: value.cache_write_tokens,
            reasoning_tokens: value.reasoning_tokens,
            total_tokens: value.total_tokens,
        }
    }
}

#[derive(Serialize)]
struct CanonicalCostSummaryV7<'a> {
    estimated_cost_nanos: i64,
    estimated_cost_currency: &'a str,
    cost_catalog_id: i64,
    cost_catalog_version_id: i64,
    snapshot: CanonicalCostSnapshotV7<'a>,
}

impl<'a> From<&'a CostSummary> for CanonicalCostSummaryV7<'a> {
    fn from(value: &'a CostSummary) -> Self {
        Self {
            estimated_cost_nanos: value.estimated_cost_nanos,
            estimated_cost_currency: &value.estimated_cost_currency,
            cost_catalog_id: value.cost_catalog_id,
            cost_catalog_version_id: value.cost_catalog_version_id,
            snapshot: CanonicalCostSnapshotV7::from(&value.snapshot),
        }
    }
}

#[derive(Serialize)]
struct CanonicalCostSnapshotV7<'a> {
    schema_version: u32,
    cost_catalog_id: i64,
    cost_catalog_version_id: i64,
    total_cost_nanos: i64,
    currency: &'a str,
    detail_lines: CanonicalCostDetailLinesV7<'a>,
    unmatched_items: &'a [String],
    warnings: &'a [String],
}

impl<'a> From<&'a CostSnapshot> for CanonicalCostSnapshotV7<'a> {
    fn from(value: &'a CostSnapshot) -> Self {
        Self {
            schema_version: value.schema_version,
            cost_catalog_id: value.cost_catalog_id,
            cost_catalog_version_id: value.cost_catalog_version_id,
            total_cost_nanos: value.total_cost_nanos,
            currency: &value.currency,
            detail_lines: CanonicalCostDetailLinesV7(&value.detail_lines),
            unmatched_items: &value.unmatched_items,
            warnings: &value.warnings,
        }
    }
}

struct CanonicalCostDetailLinesV7<'a>(&'a [CostDetailLine]);

impl Serialize for CanonicalCostDetailLinesV7<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for line in self.0 {
            sequence.serialize_element(&CanonicalCostDetailLineV7::from(line))?;
        }
        sequence.end()
    }
}

#[derive(Serialize)]
struct CanonicalCostDetailLineV7<'a> {
    meter_key: MeterKey,
    quantity: i64,
    unit: CostUnit,
    charge_kind: ChargeKind,
    amount_nanos: i64,
    unit_price_nanos: Option<i64>,
    component_id: Option<i64>,
    catalog_version_id: Option<i64>,
    description: Option<&'a str>,
    attributes: &'a BTreeMap<String, String>,
}

impl<'a> From<&'a CostDetailLine> for CanonicalCostDetailLineV7<'a> {
    fn from(value: &'a CostDetailLine) -> Self {
        Self {
            meter_key: value.meter_key,
            quantity: value.quantity,
            unit: value.unit,
            charge_kind: value.charge_kind,
            amount_nanos: value.amount_nanos,
            unit_price_nanos: value.unit_price_nanos,
            component_id: value.component_id,
            catalog_version_id: value.catalog_version_id,
            description: value.description.as_deref(),
            attributes: &value.attributes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::{ChargeKind, CostDetailLine, CostUnit, MeterKey},
        database::request_record::{models_list_record_fixture, success_record_fixture},
        service::artifact::{
            ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
            ArtifactInitialManifestV4, ArtifactKindV4, ArtifactObjectKeyV1,
            ArtifactPartialReasonV4, CompleteArtifactManifestInputV4,
            FailedArtifactManifestInputV4, PartialArtifactManifestInputV4,
        },
        service::request_evidence::{
            DiagnosticCollectorV2, DiagnosticDetailV2, DiagnosticScopeV2,
            ProviderKeySelectedDetailV1, ProviderKeySelectionStrategyV1, TransformIssueDetailV2,
            TransformSegmentSummaryDetailV2, TransformSegmentV2,
        },
        service::transform::{
            TransformAction, TransformFailureOrigin, TransformOutcomeKind, TransformPhase,
            TransformReasonCode, TransformSemanticUnit,
        },
    };

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    fn envelope(record: RequestRecord) -> EvidenceEnvelopeV7 {
        envelope_with_events(record, Vec::new())
    }

    fn envelope_with_events(
        record: RequestRecord,
        diagnostic_events: Vec<DiagnosticEventV2>,
    ) -> EvidenceEnvelopeV7 {
        EvidenceEnvelopeV7::try_new(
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
    ) -> EvidenceEnvelopeV7 {
        EvidenceEnvelopeV7::try_new(
            RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
            record,
            Vec::new(),
            artifact_initial_manifests,
        )
        .expect("Artifact fixture should produce a valid envelope")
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
            crate::service::artifact::ArtifactStorageBackendV4::Local,
        )
    }

    fn complete_manifest_with_backend(
        request_id: &str,
        artifact_kind: ArtifactKindV4,
        captured_at: i64,
        storage_backend: crate::service::artifact::ArtifactStorageBackendV4,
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
            storage_backend: crate::service::artifact::ArtifactStorageBackendV4::Local,
            captured_at,
        })
        .expect("partial Artifact fixture should be valid")
    }

    fn diagnostic_events(governance_first: bool, eligible_count: u32) -> Vec<DiagnosticEventV2> {
        let mut collector = DiagnosticCollectorV2::new(
            RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
        );
        let governance = DiagnosticDetailV2::GovernanceAdmitted;
        let provider_key = DiagnosticDetailV2::ProviderKeySelected(ProviderKeySelectedDetailV1 {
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

    fn transform_events(failure_origin: Option<TransformFailureOrigin>) -> Vec<DiagnosticEventV2> {
        let mut collector = DiagnosticCollectorV2::new(
            RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
        );
        collector
            .record_transform_segment(
                ExecutionStage::Transform,
                9,
                TransformSegmentV2::Request,
                vec![
                    DiagnosticDetailV2::TransformIssueGrouped(TransformIssueDetailV2 {
                        segment: TransformSegmentV2::Request,
                        phase: TransformPhase::RequestDecode,
                        semantic_unit: TransformSemanticUnit::RequestEnvelope,
                        outcome: TransformOutcomeKind::ExplicitReject,
                        action: TransformAction::Reject,
                        reason_code: TransformReasonCode::InvalidProtocolShape,
                        occurrence_count: 1,
                        first_internal_sequence: 1,
                        failure_origin,
                    }),
                    DiagnosticDetailV2::TransformSegmentSummarized(
                        TransformSegmentSummaryDetailV2 {
                            segment: TransformSegmentV2::Request,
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
                        },
                    ),
                ],
            )
            .expect("Transform digest fixture should be valid");
        collector.into_events()
    }

    fn cost_line(attributes: BTreeMap<String, String>) -> CostDetailLine {
        CostDetailLine {
            meter_key: MeterKey::InvokeRequestCalls,
            quantity: 1,
            unit: CostUnit::Call,
            charge_kind: ChargeKind::Flat,
            amount_nanos: 500,
            unit_price_nanos: None,
            component_id: Some(603),
            catalog_version_id: Some(602),
            description: Some("调用成本".to_string()),
            attributes,
        }
    }

    #[test]
    fn canonical_v7_zero_artifact_golden_bytes_and_digest_are_stable() {
        let envelope = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_000));
        let bytes = envelope.canonical_bytes();

        assert_eq!(
            std::str::from_utf8(&bytes).expect("canonical JSON should be UTF-8"),
            r#"{"schema_version":7,"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","request_record":{"identity":{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","client_request_id":null,"api_key":{"id":101,"name":"deleted-later-api-key","key_prefix":"cyde","key_last4":"last"},"client_ip":"127.0.0.1"},"request":{"operation":"MODELS_LIST","downstream_protocol":"OPENAI","stream_mode":"NON_STREAMING","downstream_method":"GET","downstream_request_url":{"value":"/ai/openai/v1/models","truncated":false,"original_bytes":20},"requested_model_name":null,"base_requested_model_name":null,"resolved_patch_suffix":null},"target":null,"upstream":null,"outcome":{"status":"SUCCESS","stage":"downstream_send","visibility":"headers_committed","actual_response_mode":"NON_STREAMING","downstream_http_status":200,"error":null},"timing":{"received_at":1700000000000,"completed_at":1700000000025,"total_duration_ms":25,"upstream_request_sent_after_ms":null,"upstream_response_headers_after_ms":null,"upstream_first_body_chunk_after_ms":null,"first_response_body_after_ms":null,"first_token_after_ms":null,"max_upstream_response_idle_ms":null},"usage_summary":null,"cost_summary":null},"diagnostic_events":[],"artifact_initial_manifests":[]}"#
        );
        assert_eq!(
            envelope.content_sha256(),
            "04db46941cf35b914611f9912084ba599968353ae1f6ac3c79a7a4ca979f4a14"
        );
        assert_eq!(envelope.schema_version(), 7);
        assert!(envelope.diagnostic_events().is_empty());
        assert_eq!(envelope.canonical_size_bytes(), bytes.len());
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
    fn canonical_v7_one_complete_artifact_golden_bytes_and_digest_are_stable() {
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
            "6f9f688bc8391f193d2fef6fa03ad19c8ace43c92da7bb825709a0eb235dcbc5"
        );
        assert_eq!(envelope.artifact_initial_manifests().len(), 1);
    }

    #[test]
    fn canonical_v7_digest_is_storage_backend_sensitive() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let local = envelope_with_artifacts(
            record.clone(),
            vec![complete_manifest_with_backend(
                REQUEST_ID,
                ArtifactKindV4::DownstreamRequest,
                1_700_000_000_030,
                crate::service::artifact::ArtifactStorageBackendV4::Local,
            )],
        );
        let s3 = envelope_with_artifacts(
            record,
            vec![complete_manifest_with_backend(
                REQUEST_ID,
                ArtifactKindV4::DownstreamRequest,
                1_700_000_000_030,
                crate::service::artifact::ArtifactStorageBackendV4::S3,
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
    fn canonical_v7_two_mixed_artifact_golden_bytes_and_digest_are_stable() {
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
            "3d97c45c9c7ca0f598da715935326d507367e26b80a99e5bf39c5013a657918f"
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
    fn canonical_v7_partial_reason_is_stable_and_participates_in_the_digest() {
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
            "226d1604f429d928e4e078b4817acdf593b8484551469ee816a799514b63f9bd"
        );
    }

    #[test]
    fn canonical_v7_four_artifact_golden_digest_order_and_count_are_stable() {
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

        assert_eq!(envelope.schema_version(), 7);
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
            "0984749e18257d389ea35755d74fc65afe59816c68819d5e77d6be6b4fd996b6",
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
            EvidenceEnvelopeV7::try_new(
                request_id.clone(),
                record.clone(),
                Vec::new(),
                vec![downstream.clone(), downstream.clone()],
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::ArtifactInitialManifestKindDuplicate,
        );
        assert_eq!(
            EvidenceEnvelopeV7::try_new(
                request_id.clone(),
                record.clone(),
                Vec::new(),
                vec![upstream.clone(), downstream.clone()],
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::ArtifactInitialManifestOrderInvalid,
        );
        assert_eq!(
            EvidenceEnvelopeV7::try_new(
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
            EvidenceEnvelopeV7::try_new(request_id, record, Vec::new(), vec![wrong_request])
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
                EvidenceEnvelopeV7::try_new(request_id.clone(), record, Vec::new(), Vec::new(),)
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
                "database-generated field leaked into canonical V6: {database_generated_field}"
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
            "failure_origin must participate in the canonical V6 digest",
        );
    }

    #[test]
    fn maximum_event_and_text_bounds_use_the_single_pass_size_and_digest_writer() {
        let target = "x".repeat(super::super::MAX_DIAGNOSTIC_TEXT_BYTES_V1 + 1);
        let events = DiagnosticCollectorV2::full_contract_for_test(
            RequestRecordId::parse(REQUEST_ID).unwrap(),
            &target,
        )
        .into_events();
        assert_eq!(events.len(), MAX_DIAGNOSTIC_EVENTS_V2);
        assert_eq!(
            events.last().unwrap().kind(),
            DiagnosticEventKindV2::CollectionTruncated
        );

        let envelope = envelope_with_events(
            models_list_record_fixture(REQUEST_ID, 1_700_000_000_000),
            events,
        );
        assert!(envelope.canonical_size_bytes() > MAX_DIAGNOSTIC_EVENTS_V2 * 1_024);
        assert_eq!(envelope.content_sha256().len(), 64);

        let source = include_str!("envelope.rs");
        let constructor = source
            .split("pub(crate) fn try_new(")
            .nth(1)
            .expect("V6 constructor should exist")
            .split("pub(crate) fn request_id")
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
            EvidenceEnvelopeV7::try_new(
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
            EvidenceEnvelopeV7::try_new(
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
            EvidenceEnvelopeV7::try_new(
                request_id.clone(),
                record.clone(),
                wrong_version,
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::UnsupportedDiagnosticEventVersion
        );

        let mut wrong_mapping = valid.clone();
        wrong_mapping[0].set_scope_for_test(DiagnosticScopeV2::Source);
        assert_eq!(
            EvidenceEnvelopeV7::try_new(
                request_id.clone(),
                record.clone(),
                wrong_mapping,
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::DiagnosticEventMappingInvalid
        );

        let too_many = vec![valid[0].clone(); MAX_DIAGNOSTIC_EVENTS_V2 + 1];
        assert_eq!(
            EvidenceEnvelopeV7::try_new(request_id, record, too_many, Vec::new()).unwrap_err(),
            EvidenceEnvelopeValidationError::DiagnosticEventCountTooLarge
        );
    }

    #[test]
    fn request_id_mismatch_is_rejected() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let error = EvidenceEnvelopeV7::try_new(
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
            Box::new(|record| record.usage_summary.as_mut().unwrap().reasoning_tokens += 1),
            Box::new(|record| {
                let cost = record.cost_summary.as_mut().unwrap();
                cost.estimated_cost_currency = "CNY".to_string();
                cost.snapshot.currency = "CNY".to_string();
            }),
        ];

        for mutate in mutations {
            let mut changed = original.clone();
            mutate(&mut changed);
            assert_ne!(
                envelope(changed).content_sha256(),
                original_digest,
                "a persisted fact group was omitted from canonical V6"
            );
        }
    }

    #[test]
    fn btree_map_insertion_order_does_not_change_the_digest() {
        let mut left = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let mut right = left.clone();
        let mut left_attributes = BTreeMap::new();
        left_attributes.insert("tier_up_to".to_string(), "1000".to_string());
        left_attributes.insert("tier_basis".to_string(), "meter_quantity".to_string());
        let mut right_attributes = BTreeMap::new();
        right_attributes.insert("tier_basis".to_string(), "meter_quantity".to_string());
        right_attributes.insert("tier_up_to".to_string(), "1000".to_string());
        left.cost_summary.as_mut().unwrap().snapshot.detail_lines =
            vec![cost_line(left_attributes)];
        right.cost_summary.as_mut().unwrap().snapshot.detail_lines =
            vec![cost_line(right_attributes)];

        assert_eq!(
            envelope(left).content_sha256(),
            envelope(right).content_sha256()
        );
    }

    #[test]
    fn utf8_cost_description_larger_than_256_kib_is_valid() {
        let mut record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let mut line = cost_line(BTreeMap::new());
        line.description = Some("成本😀".repeat(30_000));
        record.cost_summary.as_mut().unwrap().snapshot.detail_lines = vec![line];

        let envelope = envelope(record);
        assert!(envelope.canonical_size_bytes() > 256 * 1024);
        assert_eq!(envelope.content_sha256().len(), 64);
    }

    #[test]
    fn cost_snapshot_collections_fail_closed_above_runtime_bounds() {
        let mut record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        record.cost_summary.as_mut().unwrap().snapshot.warnings =
            vec!["warning".to_string(); MAX_RUNTIME_COST_WARNINGS + 1];
        assert_eq!(
            EvidenceEnvelopeV7::try_new(
                RequestRecordId::parse(REQUEST_ID).unwrap(),
                record,
                Vec::new(),
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::CostCollectionTooLarge {
                field: "cost_snapshot.warnings"
            }
        );
    }

    #[test]
    fn cost_snapshot_version_item_sum_and_attribute_bounds_are_enforced() {
        let mut wrong_version = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        wrong_version
            .cost_summary
            .as_mut()
            .unwrap()
            .snapshot
            .schema_version = 2;
        assert_eq!(
            EvidenceEnvelopeV7::try_new(
                RequestRecordId::parse(REQUEST_ID).unwrap(),
                wrong_version,
                Vec::new(),
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::UnsupportedCostSnapshotVersion
        );

        let mut too_many_items = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let snapshot = &mut too_many_items.cost_summary.as_mut().unwrap().snapshot;
        snapshot.detail_lines = vec![cost_line(BTreeMap::new())];
        snapshot.unmatched_items = vec!["invoke.request_calls".to_string(); MAX_RUNTIME_COST_ITEMS];
        assert_eq!(
            EvidenceEnvelopeV7::try_new(
                RequestRecordId::parse(REQUEST_ID).unwrap(),
                too_many_items,
                Vec::new(),
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::CostCollectionTooLarge {
                field: "cost_snapshot.items"
            }
        );

        let mut too_many_attributes = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let attributes = (0..=MAX_RUNTIME_COST_DETAIL_ATTRIBUTES)
            .map(|index| (format!("key-{index}"), format!("value-{index}")))
            .collect();
        too_many_attributes
            .cost_summary
            .as_mut()
            .unwrap()
            .snapshot
            .detail_lines = vec![cost_line(attributes)];
        assert_eq!(
            EvidenceEnvelopeV7::try_new(
                RequestRecordId::parse(REQUEST_ID).unwrap(),
                too_many_attributes,
                Vec::new(),
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::CostCollectionTooLarge {
                field: "cost_snapshot.detail_lines.attributes"
            }
        );
    }
}
