use std::collections::{BTreeMap, BTreeSet};

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Nullable};
use serde::Serialize;
use thiserror::Error;

use super::{
    cost_fact::{CostFactRow, decode_aggregate as decode_cost_fact},
    cost_usd::{CostUsdFactRow, PersistedUsdCostFact, decode_fact_row as decode_cost_usd_fact},
    error::PersistenceError,
    request_record::{
        RequestChannelApiHistory, RequestChannelApiSnapshotRow, TerminalRequestRecordDetailRow,
        TerminalRequestRecordRow, decode_channel_snapshot,
    },
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
    usage_fact::{
        UsageFactRow, decode_fact_for_profile as decode_usage_fact, profile_for_snapshot,
    },
};
use {
    crate::db_object_no_default,
    crate::schema::db_enum::{DbNullableUpstreamProtocol, DbRequestOperation},
    cyder_domain::canonical::ContentDigest,
    cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType},
    cyder_domain::cost::{
        analysis::{
            COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1, CostAnalysisFilter,
            CostAnalysisMeasureDetailError, CostAnalysisTimeRange,
            decode_cost_analysis_measure_detail,
        },
        rating::RatingStatus,
    },
    cyder_domain::enums::{
        DownstreamProtocol, ModelKind, RequestOperation, RequestRecordStatus, UpstreamProtocol,
    },
    cyder_domain::usage::{UsageCompleteness, UsageFact, UsageFinality},
};

pub const COST_ANALYSIS_SOURCE_BATCH_MAX: usize = 5_000;
pub const COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT: usize = 7;
pub const COST_ANALYSIS_QUERY_BATCH_MAX: usize = 5_000;
pub const COST_ANALYSIS_REBUILD_GATE: i64 = 75_250_010;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestProjectionSource {
    pub request_record_id: i64,
    pub request_id: String,
    pub api_key_id: i64,
    pub api_key_version_id: i64,
    pub api_key_credential_id: i64,
    pub provider_id: Option<i64>,
    pub provider_version_id: Option<i64>,
    pub model_id: Option<i64>,
    pub model_version_id: Option<i64>,
    pub channel_api: Option<RequestChannelApiHistory>,
    pub provider_credential_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub logical_model_version_id: Option<i64>,
    pub operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub model_kind: Option<ModelKind>,
    pub requested_model_namespace: String,
    pub requested_model_variant: String,
    pub requested_model_name: Option<String>,
    pub request_status: RequestRecordStatus,
    pub received_at: i64,
    pub persisted_at: i64,
    pub upstream_request_sent_at: Option<i64>,
    pub evidence_content_sha256: Vec<u8>,
}

impl RequestProjectionSource {
    fn try_from_rows(
        row: &TerminalRequestRecordRow,
        detail: &TerminalRequestRecordDetailRow,
        model_kind: Option<ModelKind>,
        snapshot: Option<RequestChannelApiSnapshotRow>,
    ) -> Result<Self, CostAnalysisRepositoryError> {
        if !matches!(
            row.requested_model_namespace.as_str(),
            "PHYSICAL" | "LOGICAL"
        ) || !matches!(row.requested_model_variant.as_str(), "BASE" | "SUFFIX")
        {
            return Err(integrity(
                "invalid requested model identity in RequestRecord",
            ));
        }
        if detail.request_record_id != row.record_id {
            return Err(integrity("RequestRecord parent/detail identity mismatch"));
        }
        match (
            detail.upstream_request_sent_at,
            row.upstream_request_sent_after_ms,
        ) {
            (None, None) if row.upstream_protocol.is_none() => {}
            (Some(_sent), Some(offset)) if offset >= 0 && offset <= row.total_duration_ms => {}
            _ => {
                return Err(integrity(
                    "projection dispatch wall time/offset shape mismatch",
                ));
            }
        }
        let channel_api = match (row.channel_snapshot_record_id, snapshot) {
            (None, None)
                if row.provider_credential_id.is_none()
                    && row.upstream_request_sent_after_ms.is_none() =>
            {
                None
            }
            (Some(marker), Some(snapshot))
                if marker == row.record_id && snapshot.request_record_id == row.record_id =>
            {
                let api = decode_channel_snapshot(snapshot)
                    .map_err(|_| integrity("invalid frozen channel API projection source"))?;
                let identity = api.identity;
                let downstream_wire = match row.downstream_protocol {
                    DownstreamProtocol::Openai => UpstreamProtocol::Openai,
                    DownstreamProtocol::Responses => UpstreamProtocol::Responses,
                    DownstreamProtocol::Anthropic => UpstreamProtocol::Anthropic,
                    DownstreamProtocol::Gemini => UpstreamProtocol::Gemini,
                };
                if Some(identity.provider_id()) != row.provider_id
                    || Some(identity.provider_version_id()) != row.provider_version_id
                    || Some(identity.model_id()) != row.model_id
                    || Some(identity.model_version_id()) != row.model_version_id
                    || identity.request_contract().operation() != row.operation
                    || api.selection_reason
                        == cyder_domain::request_evidence::ChannelApiSelectionReason::ProtocolMatch
                        && identity.request_contract().wire_protocol() != downstream_wire
                    || api
                        .provider_credential
                        .as_ref()
                        .map(|credential| credential.id)
                        != row.provider_credential_id
                    || row
                        .upstream_protocol
                        .is_some_and(|wire| wire != identity.request_contract().wire_protocol())
                    || row.upstream_request_sent_after_ms.is_some()
                        && (api.provider_credential.is_none()
                            || api.actual_upstream_method.is_none()
                            || api.actual_upstream_url.is_none()
                            || row.operation == RequestOperation::Generation
                                && !api
                                    .request_patch
                                    .as_ref()
                                    .is_some_and(|patch| patch.executable))
                {
                    return Err(integrity(
                        "frozen channel API projection owner/dispatch mismatch",
                    ));
                }
                Some(api)
            }
            _ => {
                return Err(integrity(
                    "missing or extraneous frozen channel API projection source",
                ));
            }
        };
        Ok(Self {
            request_record_id: row.record_id,
            request_id: row.request_id.clone(),
            api_key_id: row.api_key_id,
            api_key_version_id: row.api_key_version_id,
            api_key_credential_id: row.api_key_credential_id,
            provider_id: row.provider_id,
            provider_version_id: row.provider_version_id,
            model_id: row.model_id,
            model_version_id: row.model_version_id,
            channel_api,
            provider_credential_id: row.provider_credential_id,
            logical_model_id: row.logical_model_id,
            logical_model_version_id: row.logical_model_version_id,
            operation: row.operation,
            downstream_protocol: row.downstream_protocol,
            upstream_protocol: row.upstream_protocol,
            model_kind,
            requested_model_namespace: row.requested_model_namespace.clone(),
            requested_model_variant: row.requested_model_variant.clone(),
            requested_model_name: row.requested_model_name.clone(),
            request_status: row.status,
            received_at: row.received_at,
            persisted_at: row.persisted_at,
            upstream_request_sent_at: detail.upstream_request_sent_at,
            evidence_content_sha256: detail.evidence_content_sha256.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LatestCostFactSource {
    Missing,
    Valid(super::cost_fact::PersistedCostFact),
    Corrupt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CostAnalysisSourceSnapshot {
    pub request: RequestProjectionSource,
    pub usage: Option<UsageFact>,
    pub latest_cost_fact: LatestCostFactSource,
    pub latest_usd_cost_fact: LatestUsdCostFactSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LatestUsdCostFactSource {
    Missing,
    Valid(PersistedUsdCostFact),
    Corrupt,
}

#[derive(Clone, Debug)]
pub struct ProjectedCostAnalysisRequest {
    pub parent: CostAnalysisRequestProjectionRow,
    pub measure: CostAnalysisMeasureProjectionRow,
}

mod source_postgres_models {
    pub(super) use super::_postgres_model::*;
    pub(super) use crate::cost_fact::_postgres_model::*;
    pub(super) use crate::cost_usd::_postgres_model::*;
    pub(super) use crate::request_record::_postgres_model::*;
    pub(super) use crate::usage_fact::_postgres_model::*;
}

mod source_sqlite_models {
    pub(super) use super::_sqlite_model::*;
    pub(super) use crate::cost_fact::_sqlite_model::*;
    pub(super) use crate::cost_usd::_sqlite_model::*;
    pub(super) use crate::request_record::_sqlite_model::*;
    pub(super) use crate::usage_fact::_sqlite_model::*;
}

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = cost_analysis_request_projection)]
    #[diesel(primary_key(request_record_id))]
    pub struct CostAnalysisRequestProjectionRow {
        pub request_record_id: i64,
        pub projection_epoch: i64,
        pub source_presence_mask: i16,
        pub source_fingerprint: Vec<u8>,
        pub source_changed_at: i64,
        pub projected_at: i64,
        pub cost_event_at: i64,
        pub api_key_id: i64,
        pub provider_id: Option<i64>,
        pub model_id: Option<i64>,
        pub logical_model_id: Option<i64>,
        pub requested_model_namespace: String,
        pub requested_model_variant: String,
        pub downstream_protocol: String,
        pub upstream_protocol: Option<String>,
        pub model_kind: Option<String>,
        pub request_status: String,
        pub upstream_dispatched: bool,
        pub usage_billability: Option<i16>,
        pub usage_completeness: Option<i16>,
        pub usage_finality: Option<i16>,
        pub rating_status: Option<String>,
        pub local_currency_code: Option<String>,
        pub channel_type: Option<String>,
        pub api_id: Option<String>,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = cost_analysis_measure_projection)]
    #[diesel(primary_key(request_record_id))]
    pub struct CostAnalysisMeasureProjectionRow {
        pub request_record_id: i64,
        pub token_uncached_input_quantity: Option<i64>,
        pub token_uncached_input_source: Option<i16>,
        pub token_cache_write_quantity: Option<i64>,
        pub token_cache_write_source: Option<i16>,
        pub token_cache_read_quantity: Option<i64>,
        pub token_cache_read_source: Option<i16>,
        pub token_output_quantity: Option<i64>,
        pub token_output_source: Option<i16>,
        pub image_input_count_quantity: Option<i64>,
        pub image_input_count_source: Option<i16>,
        pub image_output_count_quantity: Option<i64>,
        pub image_output_count_source: Option<i16>,
        pub reasoning_output_tokens_quantity: Option<i64>,
        pub reasoning_output_tokens_source: Option<i16>,
        pub image_input_tokens_quantity: Option<i64>,
        pub image_input_tokens_source: Option<i16>,
        pub image_output_tokens_quantity: Option<i64>,
        pub image_output_tokens_source: Option<i16>,
        pub calculated_amount_picos: Option<i64>,
        pub known_subtotal_amount_picos: Option<i64>,
        pub detail_schema_version: i16,
        pub detail_sha256: Vec<u8>,
        pub detail_payload: String,
        pub usd_coverage: Option<String>,
        pub usd_amount_picos: Option<i64>,
        pub usd_capture_source: Option<String>,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, AsChangeset, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = cost_analysis_projection_state)]
    pub struct CostAnalysisProjectionStateRow {
        pub id: i16,
        pub active_epoch: i64,
        pub mode: String,
        pub health: String,
        pub rolling_audit_cursor_request_record_id: Option<i64>,
        pub source_watermark_at: Option<i64>,
        pub projected_watermark_at: Option<i64>,
        pub last_success_at: Option<i64>,
        pub last_reconciliation_at: Option<i64>,
        pub last_rebuild_started_at: Option<i64>,
        pub last_rebuild_completed_at: Option<i64>,
        pub last_observed_pending: i64,
        pub last_observed_scanned: i64,
        pub last_observed_repaired: i64,
        pub last_observed_failed: i64,
        pub consecutive_failures: i64,
        pub last_safe_error_code: Option<String>,
        pub updated_at: i64,
    }
}

#[derive(Debug, Error)]
pub enum CostAnalysisRepositoryError {
    #[error("cost analysis source batch exceeds {COST_ANALYSIS_SOURCE_BATCH_MAX} request records")]
    SourceBatchTooLarge,
    #[error("cost analysis source batch contains an invalid RequestRecord identity")]
    InvalidRequestRecordId,
    #[error("cost analysis repository integrity violation: {0}")]
    Integrity(String),
    #[error("cost analysis export scope contains {count} rows")]
    ExportScopeTooLarge { count: u64 },
    #[error("cost analysis query scope contains {count} rows")]
    QueryScopeTooLarge { count: u64 },
    #[error("cost analysis projection is unavailable")]
    ProjectionUnavailable,
    #[error("cost analysis snapshot consumer closed")]
    SnapshotConsumerClosed,
    #[error("cost analysis database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for CostAnalysisRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        Self::Database {
            operation: "transaction",
            source,
        }
    }
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> CostAnalysisRepositoryError {
    CostAnalysisRepositoryError::Database { operation, source }
}

fn integrity(message: impl Into<String>) -> CostAnalysisRepositoryError {
    CostAnalysisRepositoryError::Integrity(message.into())
}

#[derive(Clone, Debug)]
pub struct CostAnalysisSourceBatch {
    pub snapshots: Vec<CostAnalysisSourceSnapshot>,
    #[cfg(test)]
    pub query_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectionWriteOutcome {
    Inserted,
    Replaced,
    NoOp,
    SkippedStaleEpoch,
}

impl ProjectionWriteOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inserted => "inserted",
            Self::Replaced => "replaced",
            Self::NoOp => "no_op",
            Self::SkippedStaleEpoch => "skipped_stale_epoch",
        }
    }
}

#[derive(Clone, Debug)]
pub struct StoredCostAnalysisProjection {
    pub parent: CostAnalysisRequestProjectionRow,
    pub measure: CostAnalysisMeasureProjectionRow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CostAnalysisRebuildOwner {
    pub active_epoch: i64,
    pub started_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CostAnalysisProjectionCursor {
    pub cost_event_at: i64,
    pub request_record_id: i64,
}

#[derive(Clone, Debug)]
pub struct CostAnalysisProjectionPage {
    pub state: CostAnalysisProjectionStateRow,
    pub rows: Vec<StoredCostAnalysisProjection>,
    pub next_cursor: Option<CostAnalysisProjectionCursor>,
}

#[derive(Clone, Debug, Default)]
pub struct CostAnalysisLiveEntities {
    provider_ids: BTreeSet<i64>,
    model_ids: BTreeSet<i64>,
    logical_model_ids: BTreeSet<i64>,
    rate_card_ids: BTreeSet<i64>,
}

impl CostAnalysisLiveEntities {
    pub fn provider_exists(&self, id: Option<i64>) -> bool {
        id.is_some_and(|id| self.provider_ids.contains(&id))
    }

    pub fn model_exists(&self, id: Option<i64>) -> bool {
        id.is_some_and(|id| self.model_ids.contains(&id))
    }

    pub fn logical_model_exists(&self, id: Option<i64>) -> bool {
        id.is_some_and(|id| self.logical_model_ids.contains(&id))
    }

    pub fn rate_card_exists(&self, id: Option<i64>) -> bool {
        id.is_some_and(|id| self.rate_card_ids.contains(&id))
    }
}

#[derive(Clone, Debug)]
pub enum CostAnalysisProjectionSnapshotEvent {
    Start {
        state: CostAnalysisProjectionStateRow,
        count: u64,
    },
    Batch(Vec<StoredCostAnalysisProjection>),
}

#[derive(Clone, Debug)]
pub struct CostAnalysisExportSnapshot {
    pub state: CostAnalysisProjectionStateRow,
    pub rows: Vec<StoredCostAnalysisProjection>,
}

#[derive(Clone, Debug)]
pub struct CostAnalysisReconciliationScan {
    pub request_record_ids: Vec<i64>,
    pub pending_count: i64,
    pub source_watermark_at: Option<i64>,
    pub projected_watermark_at: Option<i64>,
    pub next_rolling_cursor_request_record_id: Option<i64>,
    pub rolling_audit_wrapped: bool,
}

#[derive(QueryableByName)]
struct ReconciliationCandidateRow {
    #[diesel(sql_type = BigInt)]
    request_record_id: i64,
}

#[derive(QueryableByName)]
struct ReconciliationSummaryRow {
    #[diesel(sql_type = BigInt)]
    pending_count: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_watermark_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    projected_watermark_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct CostAnalysisRebuildValidation {
    pub source_count: i64,
    pub projection_count: i64,
    pub measure_projection_count: i64,
    pub inconsistent_count: i64,
    pub orphan_measure_count: i64,
    pub source_watermark_at: Option<i64>,
    pub projected_watermark_at: Option<i64>,
}

#[derive(QueryableByName)]
struct RebuildValidationRow {
    #[diesel(sql_type = BigInt)]
    source_count: i64,
    #[diesel(sql_type = BigInt)]
    projection_count: i64,
    #[diesel(sql_type = BigInt)]
    measure_projection_count: i64,
    #[diesel(sql_type = BigInt)]
    inconsistent_count: i64,
    #[diesel(sql_type = BigInt)]
    orphan_measure_count: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_watermark_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    projected_watermark_at: Option<i64>,
}

struct RawSourceBatch {
    requests: Vec<(TerminalRequestRecordRow, TerminalRequestRecordDetailRow)>,
    usages: Vec<(UsageFactRow, RequestOperation, Option<UpstreamProtocol>)>,
    cost_facts: Vec<CostFactRow>,
    usd_cost_facts: Vec<CostUsdFactRow>,
    channel_apis: Vec<RequestChannelApiSnapshotRow>,
    model_kinds: BTreeMap<i64, ModelKind>,
    logical_model_kinds: BTreeMap<i64, ModelKind>,
}

macro_rules! apply_cost_analysis_filters {
    ($query:ident, $filters:ident) => {
        if let Some(value) = $filters.api_key_id {
            $query = $query.filter(cost_analysis_request_projection::dsl::api_key_id.eq(value));
        }
        if let Some(value) = $filters.provider_id {
            $query = $query.filter(cost_analysis_request_projection::dsl::provider_id.eq(value));
        }
        if let Some(value) = $filters.model_id {
            $query = $query.filter(cost_analysis_request_projection::dsl::model_id.eq(value));
        }
        if let Some(value) = $filters.channel_type {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::channel_type
                    .eq(channel_storage_name(value)?),
            );
        }
        if let Some(value) = $filters.api_id {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::api_id.eq(channel_storage_name(value)?),
            );
        }
        if let Some(value) = $filters.logical_model_id {
            $query =
                $query.filter(cost_analysis_request_projection::dsl::logical_model_id.eq(value));
        }
        if let Some(value) = $filters.requested_model_namespace {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::requested_model_namespace
                    .eq(requested_model_namespace_name(value)),
            );
        }
        if let Some(value) = $filters.requested_model_variant {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::requested_model_variant
                    .eq(requested_model_variant_name(value)),
            );
        }
        if let Some(value) = $filters.downstream_protocol {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::downstream_protocol
                    .eq(downstream_protocol_name(value)),
            );
        }
        if let Some(value) = $filters.upstream_protocol {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::upstream_protocol
                    .eq(upstream_protocol_name(value)),
            );
        }
        if let Some(value) = $filters.model_kind {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::model_kind.eq(model_kind_name(value)),
            );
        }
        if let Some(value) = $filters.request_status {
            $query = $query
                .filter(cost_analysis_request_projection::dsl::request_status.eq(value.as_str()));
        }
        if let Some(value) = $filters.usage_completeness {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::usage_completeness
                    .eq(encode_completeness(value)),
            );
        }
        if let Some(value) = $filters.usage_finality {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::usage_finality.eq(encode_finality(value)),
            );
        }
        if let Some(value) = $filters.rating_status {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::rating_status.eq(rating_status_name(value)),
            );
        }
        if let Some(value) = $filters.currency_code.as_ref() {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::local_currency_code.eq(value.as_str()),
            );
        }
    };
}

const fn downstream_protocol_name(value: DownstreamProtocol) -> &'static str {
    match value {
        DownstreamProtocol::Openai => "OPENAI",
        DownstreamProtocol::Responses => "RESPONSES",
        DownstreamProtocol::Anthropic => "ANTHROPIC",
        DownstreamProtocol::Gemini => "GEMINI",
    }
}

const fn requested_model_namespace_name(
    value: cyder_domain::logical_model::RequestedModelNamespace,
) -> &'static str {
    match value {
        cyder_domain::logical_model::RequestedModelNamespace::Direct => "PHYSICAL",
        cyder_domain::logical_model::RequestedModelNamespace::Logical => "LOGICAL",
        cyder_domain::logical_model::RequestedModelNamespace::Unknown => "__NO_MATCH__",
    }
}

const fn requested_model_variant_name(
    value: cyder_domain::logical_model::RequestedModelVariant,
) -> &'static str {
    match value {
        cyder_domain::logical_model::RequestedModelVariant::Base => "BASE",
        cyder_domain::logical_model::RequestedModelVariant::Suffix => "SUFFIX",
        cyder_domain::logical_model::RequestedModelVariant::Unknown => "__NO_MATCH__",
    }
}

const fn upstream_protocol_name(value: UpstreamProtocol) -> &'static str {
    match value {
        UpstreamProtocol::Openai => "OPENAI",
        UpstreamProtocol::Responses => "RESPONSES",
        UpstreamProtocol::Anthropic => "ANTHROPIC",
        UpstreamProtocol::Gemini => "GEMINI",
    }
}

const fn model_kind_name(value: ModelKind) -> &'static str {
    match value {
        ModelKind::Chat => "CHAT",
        ModelKind::Embedding => "EMBEDDING",
        ModelKind::Rerank => "RERANK",
    }
}

const fn encode_completeness(value: UsageCompleteness) -> i16 {
    match value {
        UsageCompleteness::Partial => 0,
        UsageCompleteness::Complete => 1,
    }
}

const fn encode_finality(value: UsageFinality) -> i16 {
    match value {
        UsageFinality::NonFinal => 0,
        UsageFinality::Final => 1,
    }
}

const fn rating_status_name(value: RatingStatus) -> &'static str {
    match value {
        RatingStatus::Rated => "RATED",
        RatingStatus::PartiallyRated => "PARTIALLY_RATED",
        RatingStatus::Unrated => "UNRATED",
        RatingStatus::RatingFailed => "RATING_FAILED",
        RatingStatus::NotBillable => "NOT_BILLABLE",
    }
}

pub struct CostAnalysisRepository;

fn channel_storage_name<T: Serialize>(value: T) -> Result<String, CostAnalysisRepositoryError> {
    serde_json::to_value(value)
        .map_err(|_| integrity("invalid channel/API filter"))?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| integrity("invalid channel/API filter"))
}

fn validate_projected_channel_api(
    parent: &CostAnalysisRequestProjectionRow,
) -> Result<(), CostAnalysisRepositoryError> {
    match (&parent.channel_type, &parent.api_id) {
        (None, None) if !parent.upstream_dispatched => Ok(()),
        (Some(channel), Some(api)) if parent.provider_id.is_some() && parent.model_id.is_some() => {
            let channel_type: ChannelType =
                serde_json::from_value(serde_json::Value::String(channel.clone()))
                    .map_err(|_| integrity("invalid projected channel type"))?;
            let api_id: ChannelApiId =
                serde_json::from_value(serde_json::Value::String(api.clone()))
                    .map_err(|_| integrity("invalid projected API ID"))?;
            ChannelApiIdentity {
                channel_type,
                api_id,
            }
            .definition()
            .map_err(|_| integrity("projected API does not belong to its frozen channel"))?;
            Ok(())
        }
        _ => Err(integrity("incomplete projected channel API identity")),
    }
}

mod projection_write;
mod query;
mod rebuild;
mod reconciliation;
mod source;
mod state;

fn validate_projection(
    projection: &ProjectedCostAnalysisRequest,
) -> Result<(), CostAnalysisRepositoryError> {
    let parent = &projection.parent;
    let measure = &projection.measure;
    validate_projected_channel_api(parent)?;
    if parent.request_record_id <= 0
        || parent.projection_epoch <= 0
        || !(0..=3).contains(&parent.source_presence_mask)
        || parent.source_fingerprint.len() != 32
        || parent.source_changed_at < 0
        || parent.projected_at < parent.source_changed_at
        || parent.cost_event_at < 0
        || parent.api_key_id <= 0
        || [parent.provider_id, parent.model_id]
            .into_iter()
            .flatten()
            .any(|value| value <= 0)
        || !matches!(
            parent.requested_model_namespace.as_str(),
            "PHYSICAL" | "LOGICAL"
        )
        || !matches!(parent.requested_model_variant.as_str(), "BASE" | "SUFFIX")
        || measure.request_record_id != parent.request_record_id
    {
        return Err(integrity("invalid cost analysis projection metadata"));
    }
    match parent.requested_model_namespace.as_str() {
        "LOGICAL" if parent.logical_model_id.is_none_or(|id| id > 0) => {}
        "PHYSICAL" if parent.logical_model_id.is_none() => {}
        _ => return Err(integrity("invalid projected logical model namespace")),
    }

    let usage_present = match (
        parent.usage_billability,
        parent.usage_completeness,
        parent.usage_finality,
    ) {
        (None, None, None) => false,
        (Some(0 | 1), Some(0..=2), Some(0 | 1)) => true,
        _ => return Err(integrity("invalid projected UsageFact state")),
    };
    let usage_pairs = [
        (
            measure.token_uncached_input_quantity,
            measure.token_uncached_input_source,
        ),
        (
            measure.token_cache_write_quantity,
            measure.token_cache_write_source,
        ),
        (
            measure.token_cache_read_quantity,
            measure.token_cache_read_source,
        ),
        (measure.token_output_quantity, measure.token_output_source),
        (
            measure.image_input_count_quantity,
            measure.image_input_count_source,
        ),
        (
            measure.image_output_count_quantity,
            measure.image_output_count_source,
        ),
        (
            measure.reasoning_output_tokens_quantity,
            measure.reasoning_output_tokens_source,
        ),
        (
            measure.image_input_tokens_quantity,
            measure.image_input_tokens_source,
        ),
        (
            measure.image_output_tokens_quantity,
            measure.image_output_tokens_source,
        ),
    ];
    if usage_pairs.into_iter().any(|(quantity, source)| {
        !matches!(
            (quantity, source),
            (None, None) | (None, Some(0)) | (Some(0..), Some(1 | 2))
        )
    }) {
        return Err(integrity("invalid cost analysis measure usage pair"));
    }

    let cost_present = parent.rating_status.is_some();
    let expected_mask = i16::from(usage_present) | (i16::from(cost_present) << 1);
    if parent.source_presence_mask != expected_mask {
        return Err(integrity("cost analysis source presence mask mismatch"));
    }

    let valid_local_shape = match parent.rating_status.as_deref() {
        None => {
            parent.local_currency_code.is_none()
                && measure.calculated_amount_picos.is_none()
                && measure.known_subtotal_amount_picos.is_none()
        }
        Some("RATED") => {
            parent.local_currency_code.is_some()
                && measure
                    .calculated_amount_picos
                    .is_some_and(|value| value >= 0)
                && measure.known_subtotal_amount_picos.is_none()
        }
        Some("PARTIALLY_RATED") => {
            parent.local_currency_code.is_some()
                && measure.calculated_amount_picos.is_none()
                && measure
                    .known_subtotal_amount_picos
                    .is_some_and(|value| value >= 0)
        }
        Some("UNRATED" | "RATING_FAILED") => {
            measure.calculated_amount_picos.is_none()
                && measure
                    .known_subtotal_amount_picos
                    .is_none_or(|value| value >= 0)
        }
        Some("NOT_BILLABLE") => {
            parent.local_currency_code.is_none()
                && measure.calculated_amount_picos.is_none()
                && measure.known_subtotal_amount_picos.is_none()
        }
        Some(_) => false,
    };
    if !valid_local_shape {
        return Err(integrity("invalid cost analysis local amount shape"));
    }
    let valid_usd_shape = match measure.usd_coverage.as_deref() {
        None => measure.usd_amount_picos.is_none() && measure.usd_capture_source.is_none(),
        Some("COMPLETE" | "PARTIAL") => {
            measure.usd_amount_picos.is_some_and(|value| value >= 0)
                && matches!(
                    measure.usd_capture_source.as_deref(),
                    Some("REALTIME" | "HISTORICAL_BACKFILL")
                )
        }
        Some(_) => false,
    };
    if !valid_usd_shape {
        return Err(integrity("invalid cost analysis USD amount shape"));
    }

    let schema_version = u32::try_from(measure.detail_schema_version)
        .map_err(|_| integrity("invalid cost analysis measure detail schema"))?;
    if schema_version != COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1 {
        return Err(integrity("unsupported cost analysis measure detail schema"));
    }
    let digest = ContentDigest::try_from_slice(&measure.detail_sha256)
        .map_err(|_| integrity("invalid cost analysis measure detail digest"))?;
    decode_cost_analysis_measure_detail(schema_version, &measure.detail_payload, digest)
        .map_err(|error: CostAnalysisMeasureDetailError| integrity(error.to_string()))?;
    Ok(())
}

fn validate_analysis_query(
    active_epoch: i64,
    range: CostAnalysisTimeRange,
    filters: &CostAnalysisFilter,
) -> Result<(), CostAnalysisRepositoryError> {
    if active_epoch <= 0
        || CostAnalysisTimeRange::try_new(range.start_time, range.end_time) != Ok(range)
        || [filters.api_key_id, filters.provider_id, filters.model_id]
            .into_iter()
            .flatten()
            .any(|value| value <= 0)
        || filters.validate().is_err()
    {
        return Err(integrity("invalid cost analysis query scope"));
    }
    Ok(())
}

fn validate_state(
    state: &CostAnalysisProjectionStateRow,
) -> Result<(), CostAnalysisRepositoryError> {
    if state.id != 1
        || state.active_epoch <= 0
        || !matches!(
            state.mode.as_str(),
            "READY" | "REBUILDING" | "REBUILD_FAILED"
        )
        || !matches!(state.health.as_str(), "HEALTHY" | "DEGRADED")
        || (state.mode != "READY" && state.health != "DEGRADED")
        || (state.mode == "REBUILDING" && state.last_rebuild_started_at.is_none())
        || state.last_observed_pending < 0
        || state.last_observed_scanned < 0
        || state.last_observed_repaired < 0
        || state.last_observed_failed < 0
        || state.consecutive_failures < 0
        || state.updated_at < 0
    {
        return Err(integrity("invalid cost analysis projection state"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
