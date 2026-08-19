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
        DownstreamProtocol, ExecutionStage, ModelKind, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase,
        UpstreamProfileType, UpstreamProtocol,
    },
};

use super::{
    ApiKeySnapshot, CostSummary, ErrorFacts, ModelSnapshot, NormalizedText, ProviderKeySnapshot,
    ProviderSnapshot, RequestRecord, RequestRecordId, RequestTiming, SourceSnapshot,
    TargetSnapshot, TerminalOutcome, UpstreamSnapshot, UrlSnapshot, UsageSummary,
};

pub(crate) const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V1: u32 = 1;
pub(crate) const MAX_RUNTIME_COST_ITEMS: usize = 8;
pub(crate) const MAX_RUNTIME_COST_WARNINGS: usize = 10;
pub(crate) const MAX_RUNTIME_COST_DETAIL_ATTRIBUTES: usize = 3;

/// Immutable, process-local payload admitted by the reliable evidence writer.
///
/// The canonical representation is streamed into a counter and SHA-256. The
/// writer never retains a second full canonical byte buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvidenceEnvelopeV1 {
    request_id: RequestRecordId,
    request_record: RequestRecord,
    canonical_size_bytes: usize,
    content_sha256: String,
    _sealed: (),
}

impl EvidenceEnvelopeV1 {
    pub(crate) fn try_new(
        request_id: RequestRecordId,
        request_record: RequestRecord,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        if request_id != request_record.request_id {
            return Err(EvidenceEnvelopeValidationError::RequestIdMismatch);
        }
        validate_cost_snapshot(
            request_record
                .cost_summary
                .as_ref()
                .map(|cost| &cost.snapshot),
        )?;

        let canonical = CanonicalEnvelopeV1::new(&request_id, &request_record);
        let mut writer = DigestCountingWriter::default();
        serde_json::to_writer(&mut writer, &canonical)
            .map_err(|_| EvidenceEnvelopeValidationError::CanonicalEncodingFailed)?;
        let (canonical_size_bytes, content_sha256) = writer.finish();

        Ok(Self {
            request_id,
            request_record,
            canonical_size_bytes,
            content_sha256,
            _sealed: (),
        })
    }

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V1
    }

    pub(crate) fn request_record(&self) -> &RequestRecord {
        &self.request_record
    }

    pub(crate) const fn canonical_size_bytes(&self) -> usize {
        self.canonical_size_bytes
    }

    pub(crate) fn content_sha256(&self) -> &str {
        &self.content_sha256
    }

    #[cfg(test)]
    fn canonical_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&CanonicalEnvelopeV1::new(
            &self.request_id,
            &self.request_record,
        ))
        .expect("canonical V1 test encoding should succeed")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum EvidenceEnvelopeValidationError {
    #[error("evidence envelope request_id does not match RequestRecord")]
    RequestIdMismatch,
    #[error("evidence envelope cost snapshot schema version is unsupported")]
    UnsupportedCostSnapshotVersion,
    #[error("evidence envelope cost collection `{field}` exceeds its runtime bound")]
    CostCollectionTooLarge { field: &'static str },
    #[error("evidence envelope canonical encoding failed")]
    CanonicalEncodingFailed,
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
struct CanonicalEnvelopeV1<'a> {
    schema_version: u32,
    request_id: &'a str,
    request_record: CanonicalRequestRecordV1<'a>,
}

impl<'a> CanonicalEnvelopeV1<'a> {
    fn new(request_id: &'a RequestRecordId, record: &'a RequestRecord) -> Self {
        Self {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V1,
            request_id: request_id.as_str(),
            request_record: CanonicalRequestRecordV1::from(record),
        }
    }
}

#[derive(Serialize)]
struct CanonicalRequestRecordV1<'a> {
    identity: CanonicalIdentityV1<'a>,
    request: CanonicalRequestV1<'a>,
    target: Option<CanonicalTargetV1<'a>>,
    upstream: Option<CanonicalUpstreamV1<'a>>,
    outcome: CanonicalOutcomeV1<'a>,
    timing: CanonicalTimingV1,
    usage_summary: Option<CanonicalUsageSummaryV1>,
    cost_summary: Option<CanonicalCostSummaryV1<'a>>,
}

impl<'a> From<&'a RequestRecord> for CanonicalRequestRecordV1<'a> {
    fn from(record: &'a RequestRecord) -> Self {
        Self {
            identity: CanonicalIdentityV1 {
                request_id: record.request_id.as_str(),
                client_request_id: record.client_request_id.as_deref(),
                api_key: CanonicalApiKeyV1::from(&record.api_key),
                client_ip: record.client_ip.as_deref(),
            },
            request: CanonicalRequestV1 {
                operation: record.operation,
                downstream_protocol: record.downstream_protocol,
                stream_mode: record.stream_mode,
                downstream_method: &record.downstream_method,
                downstream_request_url: record
                    .downstream_request_url
                    .as_ref()
                    .map(CanonicalUrlV1::from),
                requested_model_name: record.requested_model_name.as_deref(),
                base_requested_model_name: record.base_requested_model_name.as_deref(),
                resolved_patch_suffix: record.resolved_patch_suffix.as_deref(),
            },
            target: record.target.as_ref().map(CanonicalTargetV1::from),
            upstream: record.upstream.as_ref().map(CanonicalUpstreamV1::from),
            outcome: CanonicalOutcomeV1::from(&record.outcome),
            timing: CanonicalTimingV1::from(&record.timing),
            usage_summary: record
                .usage_summary
                .as_ref()
                .map(CanonicalUsageSummaryV1::from),
            cost_summary: record
                .cost_summary
                .as_ref()
                .map(CanonicalCostSummaryV1::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalIdentityV1<'a> {
    request_id: &'a str,
    client_request_id: Option<&'a str>,
    api_key: CanonicalApiKeyV1<'a>,
    client_ip: Option<&'a str>,
}

#[derive(Serialize)]
struct CanonicalApiKeyV1<'a> {
    id: i64,
    name: &'a str,
    key_prefix: &'a str,
    key_last4: &'a str,
}

impl<'a> From<&'a ApiKeySnapshot> for CanonicalApiKeyV1<'a> {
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
struct CanonicalRequestV1<'a> {
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    stream_mode: RequestStreamMode,
    downstream_method: &'a str,
    downstream_request_url: Option<CanonicalUrlV1<'a>>,
    requested_model_name: Option<&'a str>,
    base_requested_model_name: Option<&'a str>,
    resolved_patch_suffix: Option<&'a str>,
}

#[derive(Serialize)]
struct CanonicalUrlV1<'a> {
    value: &'a str,
    truncated: bool,
    original_bytes: usize,
}

impl<'a> From<&'a UrlSnapshot> for CanonicalUrlV1<'a> {
    fn from(value: &'a UrlSnapshot) -> Self {
        Self {
            value: value.value(),
            truncated: value.truncated(),
            original_bytes: value.original_bytes(),
        }
    }
}

#[derive(Serialize)]
struct CanonicalTargetV1<'a> {
    provider: CanonicalProviderV1<'a>,
    model: CanonicalModelV1<'a>,
    source: Option<CanonicalSourceV1<'a>>,
}

impl<'a> From<&'a TargetSnapshot> for CanonicalTargetV1<'a> {
    fn from(value: &'a TargetSnapshot) -> Self {
        Self {
            provider: CanonicalProviderV1::from(&value.provider),
            model: CanonicalModelV1::from(&value.model),
            source: value.source.as_ref().map(CanonicalSourceV1::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalProviderV1<'a> {
    id: i64,
    provider_key: &'a str,
    name: &'a str,
}

impl<'a> From<&'a ProviderSnapshot> for CanonicalProviderV1<'a> {
    fn from(value: &'a ProviderSnapshot) -> Self {
        Self {
            id: value.id,
            provider_key: &value.provider_key,
            name: &value.name,
        }
    }
}

#[derive(Serialize)]
struct CanonicalModelV1<'a> {
    id: i64,
    name: &'a str,
    real_model_name: &'a str,
    model_kind: ModelKind,
}

impl<'a> From<&'a ModelSnapshot> for CanonicalModelV1<'a> {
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
struct CanonicalSourceV1<'a> {
    id: i64,
    profile_type: UpstreamProfileType,
    base_url: Option<CanonicalUrlV1<'a>>,
    upstream_protocol: UpstreamProtocol,
    selection_reason: &'static str,
    provider_key: Option<CanonicalProviderKeyV1<'a>>,
}

impl<'a> From<&'a SourceSnapshot> for CanonicalSourceV1<'a> {
    fn from(value: &'a SourceSnapshot) -> Self {
        Self {
            id: value.id,
            profile_type: value.profile_type,
            base_url: value.base_url.as_ref().map(CanonicalUrlV1::from),
            upstream_protocol: value.upstream_protocol,
            selection_reason: value.selection_reason.as_key(),
            provider_key: value
                .provider_key
                .as_ref()
                .map(CanonicalProviderKeyV1::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalProviderKeyV1<'a> {
    id: i64,
    key_prefix: &'a str,
    key_last4: &'a str,
}

impl<'a> From<&'a ProviderKeySnapshot> for CanonicalProviderKeyV1<'a> {
    fn from(value: &'a ProviderKeySnapshot) -> Self {
        Self {
            id: value.id,
            key_prefix: &value.key_prefix,
            key_last4: &value.key_last4,
        }
    }
}

#[derive(Serialize)]
struct CanonicalUpstreamV1<'a> {
    method: Option<&'a str>,
    request_url: Option<CanonicalUrlV1<'a>>,
    http_status: Option<u16>,
}

impl<'a> From<&'a UpstreamSnapshot> for CanonicalUpstreamV1<'a> {
    fn from(value: &'a UpstreamSnapshot) -> Self {
        Self {
            method: value.method.as_deref(),
            request_url: value.request_url.as_ref().map(CanonicalUrlV1::from),
            http_status: value.http_status,
        }
    }
}

#[derive(Serialize)]
struct CanonicalOutcomeV1<'a> {
    status: RequestRecordStatus,
    stage: ExecutionStage,
    visibility: ResponseVisibility,
    error: Option<CanonicalErrorV1<'a>>,
}

impl<'a> From<&'a TerminalOutcome> for CanonicalOutcomeV1<'a> {
    fn from(value: &'a TerminalOutcome) -> Self {
        Self {
            status: value.status,
            stage: value.stage,
            visibility: value.visibility,
            error: value.error.as_ref().map(CanonicalErrorV1::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalErrorV1<'a> {
    code: ProxyErrorCode,
    http_status: u16,
    timeout_phase: Option<TimeoutPhase>,
    retry_after_seconds: Option<u64>,
    summary: CanonicalNormalizedTextV1<'a>,
}

impl<'a> From<&'a ErrorFacts> for CanonicalErrorV1<'a> {
    fn from(value: &'a ErrorFacts) -> Self {
        Self {
            code: value.code,
            http_status: value.http_status,
            timeout_phase: value.timeout_phase,
            retry_after_seconds: value.retry_after_seconds,
            summary: CanonicalNormalizedTextV1::from(&value.summary),
        }
    }
}

#[derive(Serialize)]
struct CanonicalNormalizedTextV1<'a> {
    value: &'a str,
    truncated: bool,
    original_bytes: usize,
}

impl<'a> From<&'a NormalizedText> for CanonicalNormalizedTextV1<'a> {
    fn from(value: &'a NormalizedText) -> Self {
        Self {
            value: value.value(),
            truncated: value.truncated(),
            original_bytes: value.original_bytes(),
        }
    }
}

#[derive(Serialize)]
struct CanonicalTimingV1 {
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

impl From<&RequestTiming> for CanonicalTimingV1 {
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
struct CanonicalUsageSummaryV1 {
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

impl From<&UsageSummary> for CanonicalUsageSummaryV1 {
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
struct CanonicalCostSummaryV1<'a> {
    estimated_cost_nanos: i64,
    estimated_cost_currency: &'a str,
    cost_catalog_id: i64,
    cost_catalog_version_id: i64,
    snapshot: CanonicalCostSnapshotV1<'a>,
}

impl<'a> From<&'a CostSummary> for CanonicalCostSummaryV1<'a> {
    fn from(value: &'a CostSummary) -> Self {
        Self {
            estimated_cost_nanos: value.estimated_cost_nanos,
            estimated_cost_currency: &value.estimated_cost_currency,
            cost_catalog_id: value.cost_catalog_id,
            cost_catalog_version_id: value.cost_catalog_version_id,
            snapshot: CanonicalCostSnapshotV1::from(&value.snapshot),
        }
    }
}

#[derive(Serialize)]
struct CanonicalCostSnapshotV1<'a> {
    schema_version: u32,
    cost_catalog_id: i64,
    cost_catalog_version_id: i64,
    total_cost_nanos: i64,
    currency: &'a str,
    detail_lines: CanonicalCostDetailLinesV1<'a>,
    unmatched_items: &'a [String],
    warnings: &'a [String],
}

impl<'a> From<&'a CostSnapshot> for CanonicalCostSnapshotV1<'a> {
    fn from(value: &'a CostSnapshot) -> Self {
        Self {
            schema_version: value.schema_version,
            cost_catalog_id: value.cost_catalog_id,
            cost_catalog_version_id: value.cost_catalog_version_id,
            total_cost_nanos: value.total_cost_nanos,
            currency: &value.currency,
            detail_lines: CanonicalCostDetailLinesV1(&value.detail_lines),
            unmatched_items: &value.unmatched_items,
            warnings: &value.warnings,
        }
    }
}

struct CanonicalCostDetailLinesV1<'a>(&'a [CostDetailLine]);

impl Serialize for CanonicalCostDetailLinesV1<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for line in self.0 {
            sequence.serialize_element(&CanonicalCostDetailLineV1::from(line))?;
        }
        sequence.end()
    }
}

#[derive(Serialize)]
struct CanonicalCostDetailLineV1<'a> {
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

impl<'a> From<&'a CostDetailLine> for CanonicalCostDetailLineV1<'a> {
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
    };

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    fn envelope(record: RequestRecord) -> EvidenceEnvelopeV1 {
        EvidenceEnvelopeV1::try_new(
            RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
            record,
        )
        .expect("fixture should produce a valid envelope")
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
    fn canonical_v1_golden_bytes_and_digest_are_stable() {
        let envelope = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_000));
        let bytes = envelope.canonical_bytes();

        assert_eq!(
            std::str::from_utf8(&bytes).expect("canonical JSON should be UTF-8"),
            r#"{"schema_version":1,"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","request_record":{"identity":{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","client_request_id":null,"api_key":{"id":101,"name":"deleted-later-api-key","key_prefix":"cyde","key_last4":"last"},"client_ip":"127.0.0.1"},"request":{"operation":"MODELS_LIST","downstream_protocol":"OPENAI","stream_mode":"NON_STREAMING","downstream_method":"GET","downstream_request_url":{"value":"/ai/openai/v1/models","truncated":false,"original_bytes":20},"requested_model_name":null,"base_requested_model_name":null,"resolved_patch_suffix":null},"target":null,"upstream":null,"outcome":{"status":"SUCCESS","stage":"downstream_send","visibility":"headers_committed","error":null},"timing":{"received_at":1700000000000,"completed_at":1700000000025,"total_duration_ms":25,"upstream_request_sent_after_ms":null,"upstream_response_headers_after_ms":null,"upstream_first_body_chunk_after_ms":null,"first_response_body_after_ms":null,"first_token_after_ms":null,"max_upstream_response_idle_ms":null},"usage_summary":null,"cost_summary":null}}"#
        );
        assert_eq!(
            envelope.content_sha256(),
            "b5f6d7abf3bf74926b6e7e50ff5fcb13b1a661f0554413375df15573c3eef91c"
        );
        assert_eq!(envelope.canonical_size_bytes(), bytes.len());
    }

    #[test]
    fn request_id_mismatch_is_rejected() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let error = EvidenceEnvelopeV1::try_new(
            RequestRecordId::parse("6f1cc9e5-12f7-45eb-a020-71a0b742fef6").unwrap(),
            record,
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
                "a persisted fact group was omitted from canonical V1"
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
            EvidenceEnvelopeV1::try_new(RequestRecordId::parse(REQUEST_ID).unwrap(), record)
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
            EvidenceEnvelopeV1::try_new(RequestRecordId::parse(REQUEST_ID).unwrap(), wrong_version)
                .unwrap_err(),
            EvidenceEnvelopeValidationError::UnsupportedCostSnapshotVersion
        );

        let mut too_many_items = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let snapshot = &mut too_many_items.cost_summary.as_mut().unwrap().snapshot;
        snapshot.detail_lines = vec![cost_line(BTreeMap::new())];
        snapshot.unmatched_items = vec!["invoke.request_calls".to_string(); MAX_RUNTIME_COST_ITEMS];
        assert_eq!(
            EvidenceEnvelopeV1::try_new(
                RequestRecordId::parse(REQUEST_ID).unwrap(),
                too_many_items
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
            EvidenceEnvelopeV1::try_new(
                RequestRecordId::parse(REQUEST_ID).unwrap(),
                too_many_attributes
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::CostCollectionTooLarge {
                field: "cost_snapshot.detail_lines.attributes"
            }
        );
    }
}
