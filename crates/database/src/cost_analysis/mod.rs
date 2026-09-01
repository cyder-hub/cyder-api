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
    request_record::{RequestRecordParentRow, RequestRecordRow},
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
    usage_fact::{UsageFactRow, decode_fact as decode_usage_fact},
};
use {
    crate::db_object_no_default,
    crate::schema::db_enum::{DbNullableUpstreamProtocol, DbRequestOperation},
    cyder_domain::cost::{
        analysis::{CostAnalysisFilter, CostAnalysisTimeRange},
        rating::RatingStatus,
    },
    cyder_domain::enums::{
        DownstreamProtocol, ModelKind, RequestOperation, RequestRecordStatus, UpstreamProfileType,
        UpstreamProtocol,
    },
    cyder_domain::logical_model::{RequestedModelNamespace, RequestedModelVariant},
    cyder_domain::usage::{UsageCompleteness, UsageFact, UsageFinality},
};

pub const COST_ANALYSIS_SOURCE_BATCH_MAX: usize = 5_000;
pub const COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT: usize = 6;
pub const COST_ANALYSIS_QUERY_BATCH_MAX: usize = 5_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestProjectionSource {
    pub request_record_id: i64,
    pub request_id: String,
    pub api_key_id: i64,
    pub api_key_name: String,
    pub api_key_prefix: String,
    pub api_key_last4: String,
    pub provider_id: Option<i64>,
    pub provider_name: Option<String>,
    pub model_id: Option<i64>,
    pub model_name: Option<String>,
    pub source_id: Option<i64>,
    pub source_label: Option<String>,
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub model_kind: Option<ModelKind>,
    pub requested_model_namespace: RequestedModelNamespace,
    pub requested_model_variant: RequestedModelVariant,
    pub requested_model_name: Option<String>,
    pub base_requested_model_name: Option<String>,
    pub resolved_patch_suffix: Option<String>,
    pub logical_model_id: Option<i64>,
    pub logical_model_name_snapshot: Option<String>,
    pub logical_model_revision: Option<i64>,
    pub request_status: RequestRecordStatus,
    pub received_at: i64,
    pub completed_at: i64,
    pub persisted_at: i64,
    pub upstream_request_sent_after_ms: Option<i64>,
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
            requested_model_namespace: RequestedModelNamespace::from_persisted_name(
                row.requested_model_name.as_deref(),
            ),
            requested_model_variant: RequestedModelVariant::from_persisted_identity(
                row.requested_model_name.as_deref(),
                row.base_requested_model_name.as_deref(),
                row.resolved_patch_suffix.as_deref(),
            ),
            requested_model_name: row.requested_model_name.clone(),
            base_requested_model_name: row.base_requested_model_name.clone(),
            resolved_patch_suffix: row.resolved_patch_suffix.clone(),
            logical_model_id: row.logical_model_id,
            logical_model_name_snapshot: row.logical_model_name_snapshot.clone(),
            logical_model_revision: row.logical_model_revision,
            request_status: row.status(),
            received_at: row.received_at,
            completed_at: row.completed_at,
            persisted_at: row.persisted_at,
            upstream_request_sent_after_ms: row.upstream_request_sent_after_ms,
        }
    }
}

impl From<&RequestRecordParentRow> for RequestProjectionSource {
    fn from(row: &RequestRecordParentRow) -> Self {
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
            requested_model_namespace: RequestedModelNamespace::from_persisted_name(
                row.requested_model_name.as_deref(),
            ),
            requested_model_variant: RequestedModelVariant::from_persisted_identity(
                row.requested_model_name.as_deref(),
                row.base_requested_model_name.as_deref(),
                row.resolved_patch_suffix.as_deref(),
            ),
            requested_model_name: row.requested_model_name.clone(),
            base_requested_model_name: row.base_requested_model_name.clone(),
            resolved_patch_suffix: row.resolved_patch_suffix.clone(),
            logical_model_id: row.logical_model_id,
            logical_model_name_snapshot: row.logical_model_name_snapshot.clone(),
            logical_model_revision: row.logical_model_revision,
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
    pub reported: Option<super::reported_cost_evidence::PersistedReportedCostEvidence>,
}

#[derive(Clone, Debug)]
pub struct ProjectedCostAnalysisRequest {
    pub parent: CostAnalysisRequestProjectionRow,
    pub usage: CostAnalysisUsageProjectionRow,
    pub gaps: Vec<CostAnalysisGapProjectionRow>,
}

mod source_postgres_models {
    pub(super) use super::_postgres_model::*;
    pub(super) use crate::cost_fact::_postgres_model::*;
    pub(super) use crate::reported_cost_evidence::_postgres_model::*;
    pub(super) use crate::request_record::_postgres_model::*;
    pub(super) use crate::usage_fact::_postgres_model::*;
}

mod source_sqlite_models {
    pub(super) use super::_sqlite_model::*;
    pub(super) use crate::cost_fact::_sqlite_model::*;
    pub(super) use crate::reported_cost_evidence::_sqlite_model::*;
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
        pub source_fingerprint: String,
        pub source_changed_at: i64,
        pub projected_at: i64,
        pub request_id: String,
        pub api_key_id: i64,
        pub api_key_name: String,
        pub api_key_prefix: String,
        pub api_key_last4: String,
        pub provider_id: Option<i64>,
        pub provider_name: Option<String>,
        pub model_id: Option<i64>,
        pub model_name: Option<String>,
        pub source_id: Option<i64>,
        pub source_label: Option<String>,
        pub downstream_protocol: String,
        pub upstream_protocol: Option<String>,
        pub model_kind: Option<String>,
        pub request_status: String,
        pub upstream_dispatched: bool,
        pub received_at: i64,
        pub completed_at: i64,
        pub cost_event_at: i64,
        pub requested_model_namespace: String,
        pub requested_model_variant: String,
        pub requested_model_name: Option<String>,
        pub base_requested_model_name: Option<String>,
        pub resolved_patch_suffix: Option<String>,
        pub logical_model_id: Option<i64>,
        pub logical_model_name_snapshot: Option<String>,
        pub logical_model_revision: Option<i64>,
        pub rating_status: Option<String>,
        pub context_state: Option<String>,
        pub rate_card_id: Option<i64>,
        pub rate_card_version_id: Option<i64>,
        pub rate_card_version_number: Option<i64>,
        pub promotion_id: Option<i64>,
        pub version_currency_code: Option<String>,
        pub calculated_currency_code: Option<String>,
        pub calculated_amount_picos: Option<i64>,
        pub known_subtotal_currency_code: Option<String>,
        pub known_subtotal_amount_picos: Option<i64>,
        pub local_currency_code: Option<String>,
        pub reported_profile: String,
        pub reported_state: String,
        pub reported_currency_code: Option<String>,
        pub reported_amount_picos: Option<i64>,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = cost_analysis_usage_projection)]
    #[diesel(primary_key(request_record_id))]
    pub struct CostAnalysisUsageProjectionRow {
        pub request_record_id: i64,
        pub projection_epoch: i64,
        pub usage_billability: Option<i16>,
        pub usage_completeness: Option<i16>,
        pub usage_finality: Option<i16>,
        pub token_uncached_input_quantity: Option<i64>,
        pub token_uncached_input_source: Option<i16>,
        pub token_cache_write_quantity: Option<i64>,
        pub token_cache_write_source: Option<i16>,
        pub token_cache_read_quantity: Option<i64>,
        pub token_cache_read_source: Option<i16>,
        pub token_output_quantity: Option<i64>,
        pub token_output_source: Option<i16>,
        pub request_count_quantity: Option<i64>,
        pub request_count_source: Option<i16>,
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
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = cost_analysis_gap_projection)]
    #[diesel(primary_key(request_record_id, ordinal))]
    pub struct CostAnalysisGapProjectionRow {
        pub request_record_id: i64,
        pub ordinal: i16,
        pub projection_epoch: i64,
        pub code: String,
        pub meter: Option<String>,
        pub rule_id: Option<i64>,
        pub safe_message: Option<String>,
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
    pub usage: CostAnalysisUsageProjectionRow,
    pub gaps: Vec<CostAnalysisGapProjectionRow>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CostAnalysisProjectionCursor {
    pub cost_event_at: i64,
    pub request_record_id: i64,
}

#[derive(Clone, Debug)]
pub struct CostAnalysisProjectionPage {
    pub rows: Vec<StoredCostAnalysisProjection>,
    pub next_cursor: Option<CostAnalysisProjectionCursor>,
}

#[derive(Clone, Debug, Default)]
pub struct CostAnalysisLiveEntities {
    provider_ids: BTreeSet<i64>,
    model_ids: BTreeSet<i64>,
    logical_model_ids: BTreeSet<i64>,
    source_provider_ids: BTreeMap<i64, i64>,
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

    pub fn source_exists(&self, id: Option<i64>, provider_id: Option<i64>) -> bool {
        id.zip(provider_id).is_some_and(|(id, provider_id)| {
            self.source_provider_ids.get(&id) == Some(&provider_id)
        })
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
    pub usage_projection_count: i64,
    pub inconsistent_count: i64,
    pub orphan_usage_count: i64,
    pub orphan_gap_count: i64,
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
    usage_projection_count: i64,
    #[diesel(sql_type = BigInt)]
    inconsistent_count: i64,
    #[diesel(sql_type = BigInt)]
    orphan_usage_count: i64,
    #[diesel(sql_type = BigInt)]
    orphan_gap_count: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_watermark_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    projected_watermark_at: Option<i64>,
}

struct RawSourceBatch {
    requests: Vec<RequestRecordParentRow>,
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
        if let Some(value) = $filters.logical_model_id {
            $query =
                $query.filter(cost_analysis_request_projection::dsl::logical_model_id.eq(value));
        }
        if let Some(value) = $filters.requested_model_namespace {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::requested_model_namespace.eq(value.as_str()),
            );
        }
        if let Some(value) = $filters.requested_model_variant {
            $query = $query.filter(
                cost_analysis_request_projection::dsl::requested_model_variant.eq(value.as_str()),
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
                cost_analysis_usage_projection::dsl::usage_completeness
                    .eq(encode_completeness(value)),
            );
        }
        if let Some(value) = $filters.usage_finality {
            $query = $query.filter(
                cost_analysis_usage_projection::dsl::usage_finality.eq(encode_finality(value)),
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

pub struct CostAnalysisRepository;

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
    let usage = &projection.usage;
    if parent.request_record_id <= 0
        || parent.projection_epoch <= 0
        || parent.source_fingerprint.len() != 64
        || !parent
            .source_fingerprint
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || !matches!(
            parent.requested_model_namespace.as_str(),
            "DIRECT" | "LOGICAL" | "UNKNOWN"
        )
        || !matches!(
            parent.requested_model_variant.as_str(),
            "BASE" | "SUFFIX" | "UNKNOWN"
        )
        || usage.request_record_id != parent.request_record_id
        || usage.projection_epoch != parent.projection_epoch
    {
        return Err(integrity("invalid cost analysis projection metadata"));
    }
    match parent.requested_model_namespace.as_str() {
        "LOGICAL" => match (
            parent.logical_model_id,
            parent.logical_model_name_snapshot.as_deref(),
            parent.logical_model_revision,
        ) {
            (Some(id), Some(label), Some(revision))
                if id > 0 && !label.is_empty() && revision >= 0 => {}
            (None, None, None) => {}
            _ => return Err(integrity("invalid projected logical model identity")),
        },
        "DIRECT" | "UNKNOWN"
            if parent.logical_model_id.is_none()
                && parent.logical_model_name_snapshot.is_none()
                && parent.logical_model_revision.is_none() => {}
        _ => return Err(integrity("invalid projected logical model namespace")),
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
