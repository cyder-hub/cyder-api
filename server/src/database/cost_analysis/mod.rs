use std::collections::{BTreeMap, BTreeSet};

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Nullable};
use serde::Serialize;
use thiserror::Error;

use super::{
    cost_fact::{
        CostFactIssueRow, CostFactLineRow, CostFactRow, decode_aggregate as decode_cost_fact,
    },
    error::PersistenceError,
    reported_cost_evidence::{
        ReportedCostEvidenceRow, decode_row as decode_reported_cost_evidence,
    },
    request_record::RequestRecordRow,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
    usage_fact::{UsageFactRow, decode_fact as decode_usage_fact},
};
use crate::{
    db_object_no_default,
    domain::cost::{
        analysis::{CostAnalysisFilter, CostAnalysisTimeRange},
        rating::RatingStatus,
    },
    domain::usage::{UsageCompleteness, UsageFact, UsageFinality},
    schema::enum_def::{
        DownstreamProtocol, ModelKind, RequestOperation, RequestRecordStatus, UpstreamProfileType,
        UpstreamProtocol,
    },
};

pub const COST_ANALYSIS_SOURCE_BATCH_MAX: usize = 5_000;
pub const COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT: usize = 6;
pub const COST_ANALYSIS_QUERY_BATCH_MAX: usize = 5_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RequestProjectionSource {
    pub(crate) request_record_id: i64,
    pub(crate) request_id: String,
    pub(crate) api_key_id: i64,
    pub(crate) api_key_name: String,
    pub(crate) api_key_prefix: String,
    pub(crate) api_key_last4: String,
    pub(crate) provider_id: Option<i64>,
    pub(crate) provider_name: Option<String>,
    pub(crate) model_id: Option<i64>,
    pub(crate) model_name: Option<String>,
    pub(crate) source_id: Option<i64>,
    pub(crate) source_label: Option<String>,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) upstream_protocol: Option<UpstreamProtocol>,
    pub(crate) model_kind: Option<ModelKind>,
    pub(crate) request_status: RequestRecordStatus,
    pub(crate) received_at: i64,
    pub(crate) completed_at: i64,
    pub(crate) persisted_at: i64,
    pub(crate) upstream_request_sent_after_ms: Option<i64>,
}

impl From<&RequestRecordRow> for RequestProjectionSource {
    fn from(row: &RequestRecordRow) -> Self {
        Self {
            request_record_id: row.record_id(),
            request_id: row.request_id.clone(),
            api_key_id: row.api_key_id,
            api_key_name: row.api_key_name.clone(),
            api_key_prefix: row.api_key_prefix.clone(),
            api_key_last4: row.api_key_last4.clone(),
            provider_id: row.provider_id,
            provider_name: row.provider_name.clone(),
            model_id: row.model_id,
            model_name: row.model_name.clone(),
            source_id: row.source_id,
            source_label: source_snapshot_label(row.source_profile_type, row.source_id),
            downstream_protocol: row.downstream_protocol,
            upstream_protocol: row.upstream_protocol,
            model_kind: row.model_kind,
            request_status: row.status(),
            received_at: row.received_at,
            completed_at: row.completed_at,
            persisted_at: row.persisted_at,
            upstream_request_sent_after_ms: row.upstream_request_sent_after_ms,
        }
    }
}

fn source_snapshot_label(
    profile: Option<UpstreamProfileType>,
    source_id: Option<i64>,
) -> Option<String> {
    let source_id = source_id?;
    let profile = match profile? {
        UpstreamProfileType::Openai => "OpenAI",
        UpstreamProfileType::OpenaiCompatible => "OpenAI-Compatible",
        UpstreamProfileType::Gemini => "Gemini",
        UpstreamProfileType::Vertex => "Vertex",
        UpstreamProfileType::Anthropic => "Anthropic",
        UpstreamProfileType::Responses => "Responses",
        UpstreamProfileType::GeminiOpenai => "Gemini OpenAI-Compatible",
    };
    Some(format!("{profile} · #{source_id}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LatestCostFactSource {
    Missing,
    Valid(super::cost_fact::PersistedCostFact),
    Corrupt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CostAnalysisSourceSnapshot {
    pub(crate) request: RequestProjectionSource,
    pub(crate) usage: Option<UsageFact>,
    pub(crate) latest_cost_fact: LatestCostFactSource,
    pub(crate) reported: Option<super::reported_cost_evidence::PersistedReportedCostEvidence>,
}

#[derive(Clone, Debug)]
pub(crate) struct ProjectedCostAnalysisRequest {
    pub(crate) parent: CostAnalysisRequestProjectionRow,
    pub(crate) gaps: Vec<CostAnalysisGapProjectionRow>,
}

mod source_postgres_models {
    pub(super) use super::_postgres_model::*;
    pub(super) use crate::database::cost_fact::_postgres_model::*;
    pub(super) use crate::database::reported_cost_evidence::_postgres_model::*;
    pub(super) use crate::database::request_record::_postgres_model::*;
    pub(super) use crate::database::usage_fact::_postgres_model::*;
}

mod source_sqlite_models {
    pub(super) use super::_sqlite_model::*;
    pub(super) use crate::database::cost_fact::_sqlite_model::*;
    pub(super) use crate::database::reported_cost_evidence::_sqlite_model::*;
    pub(super) use crate::database::request_record::_sqlite_model::*;
    pub(super) use crate::database::usage_fact::_sqlite_model::*;
}

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = cost_analysis_request_projection)]
    #[diesel(primary_key(request_record_id))]
    pub struct CostAnalysisRequestProjectionRow {
        pub(crate) request_record_id: i64,
        pub(crate) projection_epoch: i64,
        pub(crate) source_fingerprint: String,
        pub(crate) source_changed_at: i64,
        pub(crate) projected_at: i64,
        pub(crate) request_id: String,
        pub(crate) api_key_id: i64,
        pub(crate) api_key_name: String,
        pub(crate) api_key_prefix: String,
        pub(crate) api_key_last4: String,
        pub(crate) provider_id: Option<i64>,
        pub(crate) provider_name: Option<String>,
        pub(crate) model_id: Option<i64>,
        pub(crate) model_name: Option<String>,
        pub(crate) source_id: Option<i64>,
        pub(crate) source_label: Option<String>,
        pub(crate) downstream_protocol: String,
        pub(crate) upstream_protocol: Option<String>,
        pub(crate) model_kind: Option<String>,
        pub(crate) request_status: String,
        pub(crate) upstream_dispatched: bool,
        pub(crate) received_at: i64,
        pub(crate) completed_at: i64,
        pub(crate) cost_event_at: i64,
        pub(crate) usage_billability: Option<i16>,
        pub(crate) usage_completeness: Option<i16>,
        pub(crate) usage_finality: Option<i16>,
        pub(crate) token_uncached_input_quantity: Option<i64>,
        pub(crate) token_uncached_input_source: Option<i16>,
        pub(crate) token_cache_write_quantity: Option<i64>,
        pub(crate) token_cache_write_source: Option<i16>,
        pub(crate) token_cache_read_quantity: Option<i64>,
        pub(crate) token_cache_read_source: Option<i16>,
        pub(crate) token_output_quantity: Option<i64>,
        pub(crate) token_output_source: Option<i16>,
        pub(crate) request_count_quantity: Option<i64>,
        pub(crate) request_count_source: Option<i16>,
        pub(crate) image_input_count_quantity: Option<i64>,
        pub(crate) image_input_count_source: Option<i16>,
        pub(crate) image_output_count_quantity: Option<i64>,
        pub(crate) image_output_count_source: Option<i16>,
        pub(crate) reasoning_output_tokens_quantity: Option<i64>,
        pub(crate) reasoning_output_tokens_source: Option<i16>,
        pub(crate) image_input_tokens_quantity: Option<i64>,
        pub(crate) image_input_tokens_source: Option<i16>,
        pub(crate) image_output_tokens_quantity: Option<i64>,
        pub(crate) image_output_tokens_source: Option<i16>,
        pub(crate) rating_status: Option<String>,
        pub(crate) context_state: Option<String>,
        pub(crate) rate_card_id: Option<i64>,
        pub(crate) rate_card_version_id: Option<i64>,
        pub(crate) rate_card_version_number: Option<i64>,
        pub(crate) promotion_id: Option<i64>,
        pub(crate) version_currency_code: Option<String>,
        pub(crate) calculated_currency_code: Option<String>,
        pub(crate) calculated_amount_picos: Option<i64>,
        pub(crate) known_subtotal_currency_code: Option<String>,
        pub(crate) known_subtotal_amount_picos: Option<i64>,
        pub(crate) local_currency_code: Option<String>,
        pub(crate) reported_profile: String,
        pub(crate) reported_state: String,
        pub(crate) reported_currency_code: Option<String>,
        pub(crate) reported_amount_picos: Option<i64>,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = cost_analysis_gap_projection)]
    #[diesel(primary_key(request_record_id, ordinal))]
    pub struct CostAnalysisGapProjectionRow {
        pub(crate) request_record_id: i64,
        pub(crate) ordinal: i16,
        pub(crate) projection_epoch: i64,
        pub(crate) code: String,
        pub(crate) meter: Option<String>,
        pub(crate) rule_id: Option<i64>,
        pub(crate) safe_message: Option<String>,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, AsChangeset, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = cost_analysis_projection_state)]
    pub struct CostAnalysisProjectionStateRow {
        pub(crate) id: i16,
        pub(crate) active_epoch: i64,
        pub(crate) mode: String,
        pub(crate) health: String,
        pub(crate) rolling_audit_cursor_request_record_id: Option<i64>,
        pub(crate) source_watermark_at: Option<i64>,
        pub(crate) projected_watermark_at: Option<i64>,
        pub(crate) last_success_at: Option<i64>,
        pub(crate) last_reconciliation_at: Option<i64>,
        pub(crate) last_rebuild_started_at: Option<i64>,
        pub(crate) last_rebuild_completed_at: Option<i64>,
        pub(crate) last_observed_pending: i64,
        pub(crate) last_observed_scanned: i64,
        pub(crate) last_observed_repaired: i64,
        pub(crate) last_observed_failed: i64,
        pub(crate) consecutive_failures: i64,
        pub(crate) last_safe_error_code: Option<String>,
        pub(crate) updated_at: i64,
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
pub(crate) struct CostAnalysisSourceBatch {
    pub(crate) snapshots: Vec<CostAnalysisSourceSnapshot>,
    #[cfg(test)]
    pub(crate) query_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectionWriteOutcome {
    Inserted,
    Replaced,
    NoOp,
    SkippedStaleEpoch,
}

impl ProjectionWriteOutcome {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Inserted => "inserted",
            Self::Replaced => "replaced",
            Self::NoOp => "no_op",
            Self::SkippedStaleEpoch => "skipped_stale_epoch",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct StoredCostAnalysisProjection {
    pub(crate) parent: CostAnalysisRequestProjectionRow,
    pub(crate) gaps: Vec<CostAnalysisGapProjectionRow>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CostAnalysisProjectionCursor {
    pub(crate) cost_event_at: i64,
    pub(crate) request_record_id: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct CostAnalysisProjectionPage {
    pub(crate) rows: Vec<StoredCostAnalysisProjection>,
    pub(crate) next_cursor: Option<CostAnalysisProjectionCursor>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CostAnalysisLiveEntities {
    provider_ids: BTreeSet<i64>,
    model_ids: BTreeSet<i64>,
    source_provider_ids: BTreeMap<i64, i64>,
    rate_card_ids: BTreeSet<i64>,
}

impl CostAnalysisLiveEntities {
    pub(crate) fn provider_exists(&self, id: Option<i64>) -> bool {
        id.is_some_and(|id| self.provider_ids.contains(&id))
    }

    pub(crate) fn model_exists(&self, id: Option<i64>) -> bool {
        id.is_some_and(|id| self.model_ids.contains(&id))
    }

    pub(crate) fn source_exists(&self, id: Option<i64>, provider_id: Option<i64>) -> bool {
        id.zip(provider_id).is_some_and(|(id, provider_id)| {
            self.source_provider_ids.get(&id) == Some(&provider_id)
        })
    }

    pub(crate) fn rate_card_exists(&self, id: Option<i64>) -> bool {
        id.is_some_and(|id| self.rate_card_ids.contains(&id))
    }
}

#[derive(Clone, Debug)]
pub(crate) enum CostAnalysisProjectionSnapshotEvent {
    Start {
        state: CostAnalysisProjectionStateRow,
        count: u64,
    },
    Batch(Vec<StoredCostAnalysisProjection>),
}

#[derive(Clone, Debug)]
pub(crate) struct CostAnalysisExportSnapshot {
    pub(crate) rows: Vec<StoredCostAnalysisProjection>,
}

#[derive(Clone, Debug)]
pub(crate) struct CostAnalysisReconciliationScan {
    pub(crate) request_record_ids: Vec<i64>,
    pub(crate) pending_count: i64,
    pub(crate) source_watermark_at: Option<i64>,
    pub(crate) projected_watermark_at: Option<i64>,
    pub(crate) next_rolling_cursor_request_record_id: Option<i64>,
    pub(crate) rolling_audit_wrapped: bool,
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
pub(crate) struct CostAnalysisRebuildValidation {
    pub(crate) source_count: i64,
    pub(crate) projection_count: i64,
    pub(crate) inconsistent_count: i64,
    pub(crate) orphan_gap_count: i64,
    pub(crate) source_watermark_at: Option<i64>,
    pub(crate) projected_watermark_at: Option<i64>,
}

#[derive(QueryableByName)]
struct RebuildValidationRow {
    #[diesel(sql_type = BigInt)]
    source_count: i64,
    #[diesel(sql_type = BigInt)]
    projection_count: i64,
    #[diesel(sql_type = BigInt)]
    inconsistent_count: i64,
    #[diesel(sql_type = BigInt)]
    orphan_gap_count: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_watermark_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    projected_watermark_at: Option<i64>,
}

struct RawSourceBatch {
    requests: Vec<RequestRecordRow>,
    usages: Vec<(UsageFactRow, RequestOperation, Option<UpstreamProtocol>)>,
    cost_facts: Vec<CostFactRow>,
    cost_fact_lines: Vec<CostFactLineRow>,
    cost_fact_issues: Vec<CostFactIssueRow>,
    reported: Vec<ReportedCostEvidenceRow>,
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
        if let Some(value) = $filters.source_id {
            $query = $query.filter(cost_analysis_request_projection::dsl::source_id.eq(value));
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

pub(crate) struct CostAnalysisRepository;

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
    if parent.request_record_id <= 0
        || parent.projection_epoch <= 0
        || parent.source_fingerprint.len() != 64
        || !parent
            .source_fingerprint
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(integrity("invalid cost analysis projection metadata"));
    }
    for (ordinal, gap) in projection.gaps.iter().enumerate() {
        if gap.request_record_id != parent.request_record_id
            || gap.ordinal != i16::try_from(ordinal).map_err(|_| integrity("gap overflow"))?
            || gap.projection_epoch != parent.projection_epoch
        {
            return Err(integrity("cost analysis parent/gap metadata mismatch"));
        }
    }
    Ok(())
}

fn validate_analysis_query(
    active_epoch: i64,
    range: CostAnalysisTimeRange,
    filters: &CostAnalysisFilter,
) -> Result<(), CostAnalysisRepositoryError> {
    if active_epoch <= 0
        || CostAnalysisTimeRange::try_new(range.start_time, range.end_time) != Ok(range)
        || [
            filters.api_key_id,
            filters.provider_id,
            filters.model_id,
            filters.source_id,
        ]
        .into_iter()
        .flatten()
        .any(|value| value <= 0)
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
