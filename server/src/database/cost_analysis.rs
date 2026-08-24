use std::collections::{BTreeMap, BTreeSet};

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Nullable};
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
    cost::rating::RatingStatus,
    db_object_no_default,
    schema::enum_def::{DownstreamProtocol, ModelKind, RequestOperation, UpstreamProtocol},
    service::cost_analysis::projection::{
        CostAnalysisSourceSnapshot, LatestCostFactSource, ProjectedCostAnalysisRequest,
        RequestProjectionSource,
    },
    service::cost_analysis::{CostAnalysisFilter, CostAnalysisTimeRange},
    usage::{UsageCompleteness, UsageFact, UsageFinality},
};

pub const COST_ANALYSIS_SOURCE_BATCH_MAX: usize = 5_000;
pub const COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT: usize = 6;
pub const COST_ANALYSIS_QUERY_BATCH_MAX: usize = 5_000;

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
        pub(crate) source_cost_fact_revision: i64,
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
        pub(crate) source_cost_fact_revision: i64,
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
    #[error("injected cost analysis projection transaction failure")]
    InjectedFailure,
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
    pub(crate) query_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectionWriteOutcome {
    Inserted,
    Replaced,
    NoOp,
    SkippedLowerRevision,
    SkippedStaleEpoch,
}

impl ProjectionWriteOutcome {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Inserted => "inserted",
            Self::Replaced => "replaced",
            Self::NoOp => "no_op",
            Self::SkippedLowerRevision => "skipped_lower_revision",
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CostAnalysisProjectionOrder {
    Ascending,
    Descending,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProjectionWriteFailpoint {
    None,
    AfterExistingProjectionDelete,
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

impl CostAnalysisRepository {
    pub(crate) async fn load_source_batch(
        database: &DatabaseRuntime,
        request_record_ids: &[i64],
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisSourceBatch, CostAnalysisRepositoryError> {
        if request_record_ids.len() > COST_ANALYSIS_SOURCE_BATCH_MAX {
            return Err(CostAnalysisRepositoryError::SourceBatchTooLarge);
        }
        if request_record_ids.iter().any(|request_id| *request_id <= 0) {
            return Err(CostAnalysisRepositoryError::InvalidRequestRecordId);
        }
        let request_record_ids = request_record_ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if request_record_ids.is_empty() {
            return Ok(CostAnalysisSourceBatch {
                snapshots: Vec::new(),
                query_count: 0,
            });
        }
        let ids_sql = request_record_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let latest_cost_facts_sql = format!(
            "SELECT latest.* FROM cost_fact latest \
             WHERE latest.request_record_id IN ({ids_sql}) \
               AND NOT EXISTS (\
                   SELECT 1 FROM cost_fact newer \
                   WHERE newer.request_record_id = latest.request_record_id \
                     AND newer.revision > latest.revision\
               ) \
             ORDER BY latest.request_record_id ASC"
        );
        let query_ids = request_record_ids.clone();
        let raw = database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let requests = diesel_async::RunQueryDsl::load::<RequestRecordRowDb>(
                                request_record::table
                                    .filter(request_record::dsl::record_id.eq_any(&query_ids))
                                    .order(request_record::dsl::record_id.asc())
                                    .select(RequestRecordRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load projection RequestRecords", source))?
                            .into_iter()
                            .map(RequestRecordRowDb::from_db)
                            .collect();
                            let usages = diesel_async::RunQueryDsl::load::<(
                                UsageFactRowDb,
                                RequestOperation,
                                Option<UpstreamProtocol>,
                            )>(
                                usage_fact::table
                                    .inner_join(request_record::table)
                                    .filter(usage_fact::dsl::request_record_id.eq_any(&query_ids))
                                    .order(usage_fact::dsl::request_record_id.asc())
                                    .select((
                                        UsageFactRowDb::as_select(),
                                        request_record::dsl::operation,
                                        request_record::dsl::upstream_protocol,
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load projection UsageFacts", source))?
                            .into_iter()
                            .map(|(row, operation, protocol)| (row.from_db(), operation, protocol))
                            .collect::<Vec<_>>();
                            let cost_facts = diesel_async::RunQueryDsl::load::<CostFactRowDb>(
                                diesel::sql_query(latest_cost_facts_sql),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load latest projection CostFacts", source))?
                            .into_iter()
                            .map(CostFactRowDb::from_db)
                            .collect::<Vec<_>>();
                            let cost_fact_ids =
                                cost_facts.iter().map(|row| row.id).collect::<Vec<_>>();
                            let cost_fact_lines = diesel_async::RunQueryDsl::load::<
                                CostFactLineRowDb,
                            >(
                                cost_fact_line::table
                                    .filter(
                                        cost_fact_line::dsl::cost_fact_id.eq_any(&cost_fact_ids),
                                    )
                                    .order((
                                        cost_fact_line::dsl::cost_fact_id.asc(),
                                        cost_fact_line::dsl::ordinal.asc(),
                                    ))
                                    .select(CostFactLineRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load latest projection CostFact lines", source)
                            })?
                            .into_iter()
                            .map(CostFactLineRowDb::from_db)
                            .collect::<Vec<_>>();
                            let cost_fact_issues = diesel_async::RunQueryDsl::load::<
                                CostFactIssueRowDb,
                            >(
                                cost_fact_issue::table
                                    .filter(
                                        cost_fact_issue::dsl::cost_fact_id.eq_any(&cost_fact_ids),
                                    )
                                    .order((
                                        cost_fact_issue::dsl::cost_fact_id.asc(),
                                        cost_fact_issue::dsl::ordinal.asc(),
                                    ))
                                    .select(CostFactIssueRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load latest projection CostFact issues", source)
                            })?
                            .into_iter()
                            .map(CostFactIssueRowDb::from_db)
                            .collect::<Vec<_>>();
                            let reported =
                                diesel_async::RunQueryDsl::load::<ReportedCostEvidenceRowDb>(
                                    reported_cost_evidence::table
                                        .filter(
                                            reported_cost_evidence::dsl::request_record_id
                                                .eq_any(&query_ids),
                                        )
                                        .order(reported_cost_evidence::dsl::request_record_id.asc())
                                        .select(ReportedCostEvidenceRowDb::as_select()),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load projection reported cost evidence", source)
                                })?
                                .into_iter()
                                .map(ReportedCostEvidenceRowDb::from_db)
                                .collect();
                            Ok::<RawSourceBatch, CostAnalysisRepositoryError>(RawSourceBatch {
                                requests,
                                usages,
                                cost_facts,
                                cost_fact_lines,
                                cost_fact_issues,
                                reported,
                            })
                        }
                    )
                })
            })
            .await?;
        Self::decode_source_batch(raw)
    }

    fn decode_source_batch(
        raw: RawSourceBatch,
    ) -> Result<CostAnalysisSourceBatch, CostAnalysisRepositoryError> {
        let mut usages = BTreeMap::<i64, UsageFact>::new();
        for (row, operation, protocol) in raw.usages {
            let request_record_id = row.request_record_id;
            let fact = decode_usage_fact(row, operation, protocol).map_err(integrity)?;
            if usages.insert(request_record_id, fact).is_some() {
                return Err(integrity("duplicate UsageFact in projection source batch"));
            }
        }
        let mut reported = BTreeMap::new();
        for row in raw.reported {
            let request_record_id = row.request_record_id;
            let evidence =
                decode_reported_cost_evidence(row).map_err(|error| integrity(error.to_string()))?;
            if reported.insert(request_record_id, evidence).is_some() {
                return Err(integrity(
                    "duplicate reported cost evidence in projection source batch",
                ));
            }
        }
        let mut lines = BTreeMap::<i64, Vec<_>>::new();
        for line in raw.cost_fact_lines {
            lines.entry(line.cost_fact_id).or_default().push(line);
        }
        let mut issues = BTreeMap::<i64, Vec<_>>::new();
        for issue in raw.cost_fact_issues {
            issues.entry(issue.cost_fact_id).or_default().push(issue);
        }
        let mut cost_facts = BTreeMap::new();
        for parent in raw.cost_facts {
            let request_record_id = parent.request_record_id;
            let revision = parent.revision;
            let cost_fact_id = parent.id;
            let latest = match decode_cost_fact(
                parent,
                lines.remove(&cost_fact_id).unwrap_or_default(),
                issues.remove(&cost_fact_id).unwrap_or_default(),
            ) {
                Ok(cost_fact) => LatestCostFactSource::Valid(cost_fact),
                Err(_) => LatestCostFactSource::Corrupt { revision },
            };
            if cost_facts.insert(request_record_id, latest).is_some() {
                return Err(integrity(
                    "multiple highest CostFacts in projection source batch",
                ));
            }
        }
        if !lines.is_empty() || !issues.is_empty() {
            return Err(integrity(
                "orphan CostFact child in projection source batch",
            ));
        }
        let mut snapshots = Vec::with_capacity(raw.requests.len());
        for request in raw.requests {
            let request_record_id = request.record_id();
            snapshots.push(CostAnalysisSourceSnapshot {
                request: RequestProjectionSource::from(&request),
                usage: usages.remove(&request_record_id),
                latest_cost_fact: cost_facts
                    .remove(&request_record_id)
                    .unwrap_or(LatestCostFactSource::Missing),
                reported: reported.remove(&request_record_id),
            });
        }
        if !usages.is_empty() || !cost_facts.is_empty() || !reported.is_empty() {
            return Err(integrity(
                "projection facts reference a missing RequestRecord",
            ));
        }
        Ok(CostAnalysisSourceBatch {
            snapshots,
            query_count: COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT,
        })
    }

    pub(crate) async fn write_projection(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        Self::write_projection_inner(
            database,
            projection,
            workload,
            ProjectionWriteFailpoint::None,
            false,
        )
        .await
    }

    pub(crate) async fn repair_projection_content(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        Self::write_projection_inner(
            database,
            projection,
            workload,
            ProjectionWriteFailpoint::None,
            true,
        )
        .await
    }

    async fn write_projection_inner(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
        failpoint: ProjectionWriteFailpoint,
        replace_matching_projection: bool,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        validate_projection(projection)?;
        let parent = projection.parent.clone();
        let gaps = projection.gaps.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        insert_rows(insert_rows),
                        {
                            use diesel_async::AsyncConnection;
                            conn.transaction(async move |conn| {
                                if backend == DatabaseBackendKind::Postgres {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query(format!(
                                            "SELECT pg_advisory_xact_lock({})",
                                            parent.request_record_id
                                        )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("lock cost analysis projection", source)
                                    })?;
                                } else {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::update(
                                            cost_analysis_projection_state::table.filter(
                                                cost_analysis_projection_state::dsl::id.eq(0_i16),
                                            ),
                                        )
                                        .set(
                                            cost_analysis_projection_state::dsl::updated_at.eq(
                                                cost_analysis_projection_state::dsl::updated_at,
                                            ),
                                        ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("lock SQLite cost analysis projection", source)
                                    })?;
                                }
                                let active_epoch =
                                    diesel_async::RunQueryDsl::first::<i64>(
                                        cost_analysis_projection_state::table
                                            .filter(
                                                cost_analysis_projection_state::dsl::id.eq(1_i16),
                                            )
                                            .select(
                                                cost_analysis_projection_state::dsl::active_epoch,
                                            ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("load active projection epoch", source)
                                    })?;
                                if parent.projection_epoch < active_epoch {
                                    return Ok(ProjectionWriteOutcome::SkippedStaleEpoch);
                                }
                                if parent.projection_epoch > active_epoch {
                                    return Err(integrity(format!(
                                        "projection epoch {} is not active epoch {active_epoch}",
                                        parent.projection_epoch
                                    )));
                                }
                                let existing =
                                    diesel_async::RunQueryDsl::first::<
                                        CostAnalysisRequestProjectionRowDb,
                                    >(
                                        cost_analysis_request_projection::table
                                            .filter(
                                                cost_analysis_request_projection::dsl::request_record_id
                                                    .eq(parent.request_record_id),
                                            )
                                            .select(
                                                CostAnalysisRequestProjectionRowDb::as_select(),
                                            ),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()
                                    .map_err(|source| {
                                        db_error("load existing cost analysis projection", source)
                                    })?
                                    .map(CostAnalysisRequestProjectionRowDb::from_db);
                                let outcome = match existing.as_ref() {
                                    None => ProjectionWriteOutcome::Inserted,
                                    Some(existing)
                                        if existing.projection_epoch > parent.projection_epoch =>
                                    {
                                        return Ok(ProjectionWriteOutcome::SkippedStaleEpoch);
                                    }
                                    Some(existing)
                                        if existing.projection_epoch == parent.projection_epoch
                                            && existing.source_cost_fact_revision
                                                > parent.source_cost_fact_revision =>
                                    {
                                        return Ok(ProjectionWriteOutcome::SkippedLowerRevision);
                                    }
                                    Some(existing)
                                        if existing.projection_epoch == parent.projection_epoch
                                            && existing.source_cost_fact_revision
                                                == parent.source_cost_fact_revision =>
                                    {
                                        if existing.source_fingerprint == parent.source_fingerprint {
                                            if replace_matching_projection {
                                                ProjectionWriteOutcome::Replaced
                                            } else {
                                                return Ok(ProjectionWriteOutcome::NoOp);
                                            }
                                        } else {
                                            return Err(integrity(format!(
                                                "RequestRecord {} has conflicting projection fingerprint at epoch {} revision {}",
                                                parent.request_record_id,
                                                parent.projection_epoch,
                                                parent.source_cost_fact_revision
                                            )));
                                        }
                                    }
                                    Some(_) => ProjectionWriteOutcome::Replaced,
                                };
                                if existing.is_some() {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::delete(
                                            cost_analysis_request_projection::table.filter(
                                                cost_analysis_request_projection::dsl::request_record_id
                                                    .eq(parent.request_record_id),
                                            ),
                                        ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("delete replaced cost analysis projection", source)
                                    })?;
                                    if failpoint
                                        == ProjectionWriteFailpoint::AfterExistingProjectionDelete
                                    {
                                        return Err(CostAnalysisRepositoryError::InjectedFailure);
                                    }
                                }
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(cost_analysis_request_projection::table)
                                        .values(CostAnalysisRequestProjectionRowDb::to_db(&parent)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("insert cost analysis projection", source)
                                })?;
                                if affected != 1 {
                                    return Err(integrity(
                                        "cost analysis projection insert affected no row",
                                    ));
                                }
                                if !gaps.is_empty() {
                                    let gap_rows = gaps
                                        .iter()
                                        .map(CostAnalysisGapProjectionRowDb::to_db)
                                        .collect::<Vec<_>>();
                                    let affected = insert_rows!(
                                        &mut *conn,
                                        cost_analysis_gap_projection::table,
                                        &gap_rows
                                    );
                                    if affected != gaps.len() {
                                        return Err(integrity(
                                            "cost analysis gap insert count mismatch",
                                        ));
                                    }
                                }
                                Ok(outcome)
                            })
                            .await
                        }
                    )
                })
            })
            .await
    }

    #[cfg(test)]
    async fn write_projection_with_delete_failpoint(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        Self::write_projection_inner(
            database,
            projection,
            DatabaseWorkload::Background,
            ProjectionWriteFailpoint::AfterExistingProjectionDelete,
            false,
        )
        .await
    }

    pub(crate) async fn scan_reconciliation_candidates(
        database: &DatabaseRuntime,
        start_time: i64,
        end_time: i64,
        persisted_before_or_at: i64,
        active_epoch: i64,
        rolling_cursor_request_record_id: Option<i64>,
        limit: usize,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisReconciliationScan, CostAnalysisRepositoryError> {
        if start_time < 0
            || end_time <= start_time
            || persisted_before_or_at < 0
            || active_epoch <= 0
            || !(1..=COST_ANALYSIS_SOURCE_BATCH_MAX).contains(&limit)
            || rolling_cursor_request_record_id.is_some_and(|cursor| cursor <= 0)
        {
            return Err(integrity("invalid cost analysis reconciliation scan"));
        }
        let dirty_predicate = format!(
            "(p.request_record_id IS NULL OR p.projection_epoch <> {active_epoch} OR \
             p.source_cost_fact_revision <> COALESCE((SELECT MAX(cf.revision) FROM cost_fact cf \
             WHERE cf.request_record_id = r.record_id), 0))"
        );
        let range_predicate = format!(
            "r.received_at >= {start_time} AND r.received_at < {end_time} \
             AND r.persisted_at <= {persisted_before_or_at}"
        );
        let dirty_sql = format!(
            "SELECT r.record_id AS request_record_id FROM request_record r \
             LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
             WHERE {range_predicate} AND {dirty_predicate} \
             ORDER BY r.record_id ASC LIMIT {limit}"
        );
        let summary_sql = format!(
            "SELECT CAST(COALESCE(SUM(CASE WHEN {dirty_predicate} THEN 1 ELSE 0 END), 0) AS BIGINT) AS pending_count, \
                    MAX(CASE \
                        WHEN cf.created_at IS NOT NULL AND cf.created_at >= r.persisted_at \
                            AND (e.observed_at IS NULL OR cf.created_at >= e.observed_at) \
                            THEN cf.created_at \
                        WHEN e.observed_at IS NOT NULL AND e.observed_at >= r.persisted_at \
                            THEN e.observed_at \
                        ELSE r.persisted_at END) AS source_watermark_at, \
                    MAX(CASE WHEN p.projection_epoch = {active_epoch} THEN p.source_changed_at ELSE NULL END) AS projected_watermark_at \
             FROM request_record r \
             LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
             LEFT JOIN cost_fact cf ON cf.request_record_id = r.record_id \
                AND NOT EXISTS (SELECT 1 FROM cost_fact newer \
                    WHERE newer.request_record_id = cf.request_record_id \
                    AND newer.revision > cf.revision) \
             LEFT JOIN reported_cost_evidence e ON e.request_record_id = r.record_id \
             WHERE {range_predicate}"
        );
        let audit_predicate = format!(
            "p.request_record_id IS NOT NULL AND p.projection_epoch = {active_epoch} AND \
             p.source_cost_fact_revision = COALESCE((SELECT MAX(cf.revision) FROM cost_fact cf \
             WHERE cf.request_record_id = r.record_id), 0)"
        );
        let cursor = rolling_cursor_request_record_id.unwrap_or(0);
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let dirty = diesel_async::RunQueryDsl::load::<ReconciliationCandidateRow>(
                            diesel::sql_query(dirty_sql),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("scan dirty cost analysis projections", source))?;
                        let summary = diesel_async::RunQueryDsl::get_result::<ReconciliationSummaryRow>(
                            diesel::sql_query(summary_sql),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("summarize cost analysis reconciliation", source))?;
                        let mut request_record_ids = dirty
                            .into_iter()
                            .map(|row| row.request_record_id)
                            .collect::<Vec<_>>();
                        let audit_capacity = limit.saturating_sub(request_record_ids.len());
                        let mut audited = Vec::new();
                        let mut rolling_audit_wrapped = false;
                        if audit_capacity > 0 {
                            let after_cursor_sql = format!(
                                "SELECT r.record_id AS request_record_id FROM request_record r \
                                 INNER JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
                                 WHERE {range_predicate} AND {audit_predicate} AND r.record_id > {cursor} \
                                 ORDER BY r.record_id ASC LIMIT {audit_capacity}"
                            );
                            audited = diesel_async::RunQueryDsl::load::<ReconciliationCandidateRow>(
                                diesel::sql_query(after_cursor_sql),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("scan cost analysis rolling audit", source))?
                            .into_iter()
                            .map(|row| row.request_record_id)
                            .collect();
                            if audited.len() < audit_capacity && cursor > 0 {
                                rolling_audit_wrapped = true;
                                let wrap_capacity = audit_capacity - audited.len();
                                let wrap_sql = format!(
                                    "SELECT r.record_id AS request_record_id FROM request_record r \
                                     INNER JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
                                     WHERE {range_predicate} AND {audit_predicate} AND r.record_id <= {cursor} \
                                     ORDER BY r.record_id ASC LIMIT {wrap_capacity}"
                                );
                                audited.extend(
                                    diesel_async::RunQueryDsl::load::<ReconciliationCandidateRow>(
                                        diesel::sql_query(wrap_sql),
                                        &mut **conn,
                                    )
                                    .await
                                    .map_err(|source| db_error("wrap cost analysis rolling audit", source))?
                                    .into_iter()
                                    .map(|row| row.request_record_id),
                                );
                            }
                        }
                        let next_rolling_cursor_request_record_id = audited.last().copied();
                        request_record_ids.extend(audited);
                        request_record_ids.sort_unstable();
                        request_record_ids.dedup();
                        request_record_ids.truncate(limit);
                        Ok(CostAnalysisReconciliationScan {
                            request_record_ids,
                            pending_count: summary.pending_count,
                            source_watermark_at: summary.source_watermark_at,
                            projected_watermark_at: summary.projected_watermark_at,
                            next_rolling_cursor_request_record_id,
                            rolling_audit_wrapped,
                        })
                    })
                })
            })
            .await
    }

    pub(crate) async fn load_projection_batch(
        database: &DatabaseRuntime,
        request_record_ids: &[i64],
        workload: DatabaseWorkload,
    ) -> Result<BTreeMap<i64, StoredCostAnalysisProjection>, CostAnalysisRepositoryError> {
        if request_record_ids.len() > COST_ANALYSIS_SOURCE_BATCH_MAX {
            return Err(CostAnalysisRepositoryError::SourceBatchTooLarge);
        }
        if request_record_ids.iter().any(|request_id| *request_id <= 0) {
            return Err(CostAnalysisRepositoryError::InvalidRequestRecordId);
        }
        let ids = request_record_ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let parents = diesel_async::RunQueryDsl::load::<
                                CostAnalysisRequestProjectionRowDb,
                            >(
                                cost_analysis_request_projection::table
                                    .filter(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .eq_any(&ids),
                                    )
                                    .order(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .asc(),
                                    )
                                    .select(CostAnalysisRequestProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load cost analysis projection batch", source)
                            })?
                            .into_iter()
                            .map(CostAnalysisRequestProjectionRowDb::from_db)
                            .collect::<Vec<_>>();
                            let gaps = diesel_async::RunQueryDsl::load::<
                                CostAnalysisGapProjectionRowDb,
                            >(
                                cost_analysis_gap_projection::table
                                    .filter(
                                        cost_analysis_gap_projection::dsl::request_record_id
                                            .eq_any(&ids),
                                    )
                                    .order((
                                        cost_analysis_gap_projection::dsl::request_record_id.asc(),
                                        cost_analysis_gap_projection::dsl::ordinal.asc(),
                                    ))
                                    .select(CostAnalysisGapProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load cost analysis gap projection batch", source)
                            })?
                            .into_iter()
                            .map(CostAnalysisGapProjectionRowDb::from_db)
                            .collect::<Vec<_>>();
                            let mut gaps_by_request = BTreeMap::<i64, Vec<_>>::new();
                            for gap in gaps {
                                gaps_by_request
                                    .entry(gap.request_record_id)
                                    .or_default()
                                    .push(gap);
                            }
                            Ok(parents
                                .into_iter()
                                .map(|parent| {
                                    let request_record_id = parent.request_record_id;
                                    let gaps = gaps_by_request
                                        .remove(&request_record_id)
                                        .unwrap_or_default();
                                    (
                                        request_record_id,
                                        StoredCostAnalysisProjection { parent, gaps },
                                    )
                                })
                                .collect())
                        }
                    )
                })
            })
            .await
    }

    pub(crate) async fn count_filtered_projections(
        database: &DatabaseRuntime,
        active_epoch: i64,
        range: CostAnalysisTimeRange,
        filters: &CostAnalysisFilter,
        workload: DatabaseWorkload,
    ) -> Result<u64, CostAnalysisRepositoryError> {
        validate_analysis_query(active_epoch, range, filters)?;
        let filters = filters.clone();
        let count = database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let mut query = cost_analysis_request_projection::table
                                .filter(
                                    cost_analysis_request_projection::dsl::projection_epoch
                                        .eq(active_epoch),
                                )
                                .filter(
                                    cost_analysis_request_projection::dsl::cost_event_at
                                        .ge(range.start_time),
                                )
                                .filter(
                                    cost_analysis_request_projection::dsl::cost_event_at
                                        .lt(range.end_time),
                                )
                                .into_boxed();
                            apply_cost_analysis_filters!(query, filters);
                            diesel_async::RunQueryDsl::first::<i64>(
                                query.select(diesel::dsl::count_star()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count filtered cost analysis projections", source)
                            })
                        }
                    )
                })
            })
            .await?;
        u64::try_from(count).map_err(|_| integrity("negative cost analysis projection count"))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn scan_filtered_projections(
        database: &DatabaseRuntime,
        active_epoch: i64,
        range: CostAnalysisTimeRange,
        filters: &CostAnalysisFilter,
        cursor: Option<CostAnalysisProjectionCursor>,
        order: CostAnalysisProjectionOrder,
        limit: usize,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisProjectionPage, CostAnalysisRepositoryError> {
        validate_analysis_query(active_epoch, range, filters)?;
        if !(1..=COST_ANALYSIS_QUERY_BATCH_MAX).contains(&limit)
            || cursor
                .is_some_and(|cursor| cursor.cost_event_at < 0 || cursor.request_record_id <= 0)
        {
            return Err(integrity("invalid cost analysis query page"));
        }
        let filters = filters.clone();
        let query_limit = i64::try_from(limit + 1)
            .map_err(|_| integrity("invalid cost analysis query page limit"))?;
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let mut query = cost_analysis_request_projection::table
                                .filter(
                                    cost_analysis_request_projection::dsl::projection_epoch
                                        .eq(active_epoch),
                                )
                                .filter(
                                    cost_analysis_request_projection::dsl::cost_event_at
                                        .ge(range.start_time),
                                )
                                .filter(
                                    cost_analysis_request_projection::dsl::cost_event_at
                                        .lt(range.end_time),
                                )
                                .into_boxed();
                            apply_cost_analysis_filters!(query, filters);
                            if let Some(cursor) = cursor {
                                query = match order {
                                    CostAnalysisProjectionOrder::Ascending => query.filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .gt(cursor.cost_event_at)
                                            .or(cost_analysis_request_projection::dsl::cost_event_at
                                                .eq(cursor.cost_event_at)
                                                .and(cost_analysis_request_projection::dsl::request_record_id
                                                    .gt(cursor.request_record_id))),
                                    ),
                                    CostAnalysisProjectionOrder::Descending => query.filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .lt(cursor.cost_event_at)
                                            .or(cost_analysis_request_projection::dsl::cost_event_at
                                                .eq(cursor.cost_event_at)
                                                .and(cost_analysis_request_projection::dsl::request_record_id
                                                    .lt(cursor.request_record_id))),
                                    ),
                                };
                            }
                            query = match order {
                                CostAnalysisProjectionOrder::Ascending => query.order((
                                    cost_analysis_request_projection::dsl::cost_event_at.asc(),
                                    cost_analysis_request_projection::dsl::request_record_id.asc(),
                                )),
                                CostAnalysisProjectionOrder::Descending => query.order((
                                    cost_analysis_request_projection::dsl::cost_event_at.desc(),
                                    cost_analysis_request_projection::dsl::request_record_id.desc(),
                                )),
                            };
                            let mut parents = diesel_async::RunQueryDsl::load::<
                                CostAnalysisRequestProjectionRowDb,
                            >(
                                query
                                    .limit(query_limit)
                                    .select(CostAnalysisRequestProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("scan filtered cost analysis projections", source)
                            })?
                            .into_iter()
                            .map(CostAnalysisRequestProjectionRowDb::from_db)
                            .collect::<Vec<_>>();
                            let has_more = parents.len() > limit;
                            if has_more {
                                parents.pop();
                            }
                            let next_cursor = has_more.then(|| {
                                let parent = parents
                                    .last()
                                    .expect("a cost analysis page with more rows is non-empty");
                                CostAnalysisProjectionCursor {
                                    cost_event_at: parent.cost_event_at,
                                    request_record_id: parent.request_record_id,
                                }
                            });
                            let ids = parents
                                .iter()
                                .map(|parent| parent.request_record_id)
                                .collect::<Vec<_>>();
                            let gaps = if ids.is_empty() {
                                Vec::new()
                            } else {
                                diesel_async::RunQueryDsl::load::<
                                    CostAnalysisGapProjectionRowDb,
                                >(
                                    cost_analysis_gap_projection::table
                                        .filter(
                                            cost_analysis_gap_projection::dsl::projection_epoch
                                                .eq(active_epoch),
                                        )
                                        .filter(
                                            cost_analysis_gap_projection::dsl::request_record_id
                                                .eq_any(&ids),
                                        )
                                        .order((
                                            cost_analysis_gap_projection::dsl::request_record_id
                                                .asc(),
                                            cost_analysis_gap_projection::dsl::ordinal.asc(),
                                        ))
                                        .select(CostAnalysisGapProjectionRowDb::as_select()),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load filtered cost analysis gaps", source)
                                })?
                                .into_iter()
                                .map(CostAnalysisGapProjectionRowDb::from_db)
                                .collect::<Vec<_>>()
                            };
                            let mut gaps_by_request = BTreeMap::<i64, Vec<_>>::new();
                            for gap in gaps {
                                gaps_by_request
                                    .entry(gap.request_record_id)
                                    .or_default()
                                    .push(gap);
                            }
                            let rows = parents
                                .into_iter()
                                .map(|parent| {
                                    let request_record_id = parent.request_record_id;
                                    StoredCostAnalysisProjection {
                                        parent,
                                        gaps: gaps_by_request
                                            .remove(&request_record_id)
                                            .unwrap_or_default(),
                                    }
                                })
                                .collect();
                            if !gaps_by_request.is_empty() {
                                return Err(integrity(
                                    "filtered cost analysis gaps reference a missing projection",
                                ));
                            }
                            Ok(CostAnalysisProjectionPage { rows, next_cursor })
                        }
                    )
                })
            })
            .await
    }

    pub(crate) async fn load_live_entities(
        database: &DatabaseRuntime,
        rows: &[StoredCostAnalysisProjection],
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisLiveEntities, CostAnalysisRepositoryError> {
        let provider_ids = rows
            .iter()
            .filter_map(|row| row.parent.provider_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let model_ids = rows
            .iter()
            .filter_map(|row| row.parent.model_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let source_ids = rows
            .iter()
            .filter_map(|row| row.parent.source_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let rate_card_ids = rows
            .iter()
            .filter_map(|row| row.parent.rate_card_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let provider_ids = diesel_async::RunQueryDsl::load::<i64>(
                            provider::table
                                .filter(provider::dsl::id.eq_any(provider_ids))
                                .filter(provider::dsl::deleted_at.is_null())
                                .select(provider::dsl::id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load live cost analysis providers", source))?
                        .into_iter()
                        .collect();
                        let model_ids = diesel_async::RunQueryDsl::load::<i64>(
                            model::table
                                .inner_join(
                                    provider::table
                                        .on(provider::dsl::id.eq(model::dsl::provider_id)),
                                )
                                .filter(model::dsl::id.eq_any(model_ids))
                                .filter(model::dsl::deleted_at.is_null())
                                .filter(provider::dsl::deleted_at.is_null())
                                .select(model::dsl::id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load live cost analysis models", source))?
                        .into_iter()
                        .collect();
                        let source_provider_ids =
                            diesel_async::RunQueryDsl::load::<(i64, i64)>(
                                upstream_source::table
                                    .inner_join(provider::table.on(
                                        provider::dsl::id.eq(upstream_source::dsl::provider_id),
                                    ))
                                    .filter(upstream_source::dsl::id.eq_any(source_ids))
                                    .filter(upstream_source::dsl::deleted_at.is_null())
                                    .filter(provider::dsl::deleted_at.is_null())
                                    .select((
                                        upstream_source::dsl::id,
                                        upstream_source::dsl::provider_id,
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load live cost analysis sources", source))?
                            .into_iter()
                            .collect();
                        let rate_card_ids = diesel_async::RunQueryDsl::load::<i64>(
                            rate_card::table
                                .filter(rate_card::dsl::id.eq_any(rate_card_ids))
                                .select(rate_card::dsl::id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load live cost analysis rate cards", source))?
                        .into_iter()
                        .collect();
                        Ok(CostAnalysisLiveEntities {
                            provider_ids,
                            model_ids,
                            source_provider_ids,
                            rate_card_ids,
                        })
                    })
                })
            })
            .await
    }

    pub(crate) async fn stream_filtered_projection_snapshot(
        database: &DatabaseRuntime,
        range: CostAnalysisTimeRange,
        filters: &CostAnalysisFilter,
        maximum: u64,
        sender: tokio::sync::mpsc::Sender<CostAnalysisProjectionSnapshotEvent>,
        workload: DatabaseWorkload,
    ) -> Result<(), CostAnalysisRepositoryError> {
        validate_analysis_query(1, range, filters)?;
        if maximum == 0 || maximum > i64::MAX as u64 {
            return Err(integrity("invalid cost analysis snapshot limit"));
        }
        let filters = filters.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            use diesel_async::AsyncConnection;
                            conn.transaction(async move |conn| {
                                if backend == DatabaseBackendKind::Postgres {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query(
                                            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                        ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("set cost analysis query snapshot", source)
                                    })?;
                                }
                                let state = diesel_async::RunQueryDsl::first::<
                                    CostAnalysisProjectionStateRowDb,
                                >(
                                    cost_analysis_projection_state::table
                                        .filter(
                                            cost_analysis_projection_state::dsl::id.eq(1_i16),
                                        )
                                        .select(CostAnalysisProjectionStateRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .map(CostAnalysisProjectionStateRowDb::from_db)
                                .map_err(|source| {
                                    db_error("load cost analysis query state", source)
                                })?;
                                validate_state(&state)?;
                                if state.mode != "READY" {
                                    return Err(
                                        CostAnalysisRepositoryError::ProjectionUnavailable,
                                    );
                                }
                                let active_epoch = state.active_epoch;
                                let mut count_query = cost_analysis_request_projection::table
                                    .filter(
                                        cost_analysis_request_projection::dsl::projection_epoch
                                            .eq(active_epoch),
                                    )
                                    .filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .ge(range.start_time),
                                    )
                                    .filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .lt(range.end_time),
                                    )
                                    .into_boxed();
                                apply_cost_analysis_filters!(count_query, filters);
                                let count = diesel_async::RunQueryDsl::first::<i64>(
                                    count_query.select(diesel::dsl::count_star()),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("count cost analysis query snapshot", source)
                                })?;
                                let count = u64::try_from(count).map_err(|_| {
                                    integrity("negative cost analysis query snapshot count")
                                })?;
                                if count > maximum {
                                    return Err(CostAnalysisRepositoryError::QueryScopeTooLarge {
                                        count,
                                    });
                                }
                                sender
                                    .send(CostAnalysisProjectionSnapshotEvent::Start {
                                        state,
                                        count,
                                    })
                                    .await
                                    .map_err(|_| {
                                        CostAnalysisRepositoryError::SnapshotConsumerClosed
                                    })?;

                                let mut scanned = 0_u64;
                                let mut cursor = None::<CostAnalysisProjectionCursor>;
                                loop {
                                    let mut query = cost_analysis_request_projection::table
                                        .filter(
                                            cost_analysis_request_projection::dsl::projection_epoch
                                                .eq(active_epoch),
                                        )
                                        .filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .ge(range.start_time),
                                        )
                                        .filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .lt(range.end_time),
                                        )
                                        .into_boxed();
                                    apply_cost_analysis_filters!(query, filters);
                                    if let Some(cursor) = cursor {
                                        query = query.filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .gt(cursor.cost_event_at)
                                                .or(cost_analysis_request_projection::dsl::cost_event_at
                                                    .eq(cursor.cost_event_at)
                                                    .and(cost_analysis_request_projection::dsl::request_record_id
                                                        .gt(cursor.request_record_id))),
                                        );
                                    }
                                    let parents = diesel_async::RunQueryDsl::load::<
                                        CostAnalysisRequestProjectionRowDb,
                                    >(
                                        query
                                            .order((
                                                cost_analysis_request_projection::dsl::cost_event_at
                                                    .asc(),
                                                cost_analysis_request_projection::dsl::request_record_id
                                                    .asc(),
                                            ))
                                            .limit(COST_ANALYSIS_QUERY_BATCH_MAX as i64)
                                            .select(
                                                CostAnalysisRequestProjectionRowDb::as_select(),
                                            ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error(
                                            "load cost analysis query snapshot parents",
                                            source,
                                        )
                                    })?
                                    .into_iter()
                                    .map(CostAnalysisRequestProjectionRowDb::from_db)
                                    .collect::<Vec<_>>();
                                    if parents.is_empty() {
                                        break;
                                    }
                                    let batch_len = parents.len();
                                    let last = parents
                                        .last()
                                        .expect("non-empty query batch has a last projection");
                                    cursor = Some(CostAnalysisProjectionCursor {
                                        cost_event_at: last.cost_event_at,
                                        request_record_id: last.request_record_id,
                                    });
                                    let ids = parents
                                        .iter()
                                        .map(|parent| parent.request_record_id)
                                        .collect::<Vec<_>>();
                                    let gaps = diesel_async::RunQueryDsl::load::<
                                        CostAnalysisGapProjectionRowDb,
                                    >(
                                        cost_analysis_gap_projection::table
                                            .filter(
                                                cost_analysis_gap_projection::dsl::projection_epoch
                                                    .eq(active_epoch),
                                            )
                                            .filter(
                                                cost_analysis_gap_projection::dsl::request_record_id
                                                    .eq_any(&ids),
                                            )
                                            .order((
                                                cost_analysis_gap_projection::dsl::request_record_id
                                                    .asc(),
                                                cost_analysis_gap_projection::dsl::ordinal.asc(),
                                            ))
                                            .select(CostAnalysisGapProjectionRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error(
                                            "load cost analysis query snapshot gaps",
                                            source,
                                        )
                                    })?
                                    .into_iter()
                                    .map(CostAnalysisGapProjectionRowDb::from_db)
                                    .collect::<Vec<_>>();
                                    let mut gaps_by_request = BTreeMap::<i64, Vec<_>>::new();
                                    for gap in gaps {
                                        gaps_by_request
                                            .entry(gap.request_record_id)
                                            .or_default()
                                            .push(gap);
                                    }
                                    let rows = parents
                                        .into_iter()
                                        .map(|parent| {
                                            let request_record_id = parent.request_record_id;
                                            StoredCostAnalysisProjection {
                                                parent,
                                                gaps: gaps_by_request
                                                    .remove(&request_record_id)
                                                    .unwrap_or_default(),
                                            }
                                        })
                                        .collect::<Vec<_>>();
                                    if !gaps_by_request.is_empty() {
                                        return Err(integrity(
                                            "query snapshot gap references a missing projection",
                                        ));
                                    }
                                    scanned = scanned
                                        .checked_add(u64::try_from(batch_len).unwrap_or(u64::MAX))
                                        .ok_or_else(|| {
                                            integrity("cost analysis query scan count overflow")
                                        })?;
                                    sender
                                        .send(CostAnalysisProjectionSnapshotEvent::Batch(rows))
                                        .await
                                        .map_err(|_| {
                                            CostAnalysisRepositoryError::SnapshotConsumerClosed
                                        })?;
                                    if batch_len < COST_ANALYSIS_QUERY_BATCH_MAX {
                                        break;
                                    }
                                }
                                if scanned != count {
                                    return Err(integrity(
                                        "cost analysis query snapshot count changed",
                                    ));
                                }
                                Ok(())
                            })
                            .await
                        }
                    )
                })
            })
            .await
    }

    pub(crate) async fn load_export_snapshot(
        database: &DatabaseRuntime,
        active_epoch: i64,
        range: CostAnalysisTimeRange,
        filters: &CostAnalysisFilter,
        maximum: u64,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisExportSnapshot, CostAnalysisRepositoryError> {
        validate_analysis_query(active_epoch, range, filters)?;
        if maximum == 0 || maximum > i64::MAX as u64 {
            return Err(integrity("invalid cost analysis export limit"));
        }
        let filters = filters.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            use diesel_async::AsyncConnection;
                            conn.transaction(async move |conn| {
                                if backend == DatabaseBackendKind::Postgres {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query(
                                            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ",
                                        ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("set cost analysis export snapshot", source)
                                    })?;
                                }
                                let (snapshot_epoch, snapshot_mode) =
                                    diesel_async::RunQueryDsl::first::<(i64, String)>(
                                        cost_analysis_projection_state::table
                                            .filter(
                                                cost_analysis_projection_state::dsl::id.eq(1_i16),
                                            )
                                            .select((
                                                cost_analysis_projection_state::dsl::active_epoch,
                                                cost_analysis_projection_state::dsl::mode,
                                            )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("load cost analysis export state", source)
                                    })?;
                                if snapshot_epoch != active_epoch || snapshot_mode != "READY" {
                                    return Err(
                                        CostAnalysisRepositoryError::ProjectionUnavailable,
                                    );
                                }

                                let mut count_query = cost_analysis_request_projection::table
                                    .filter(
                                        cost_analysis_request_projection::dsl::projection_epoch
                                            .eq(active_epoch),
                                    )
                                    .filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .ge(range.start_time),
                                    )
                                    .filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .lt(range.end_time),
                                    )
                                    .into_boxed();
                                apply_cost_analysis_filters!(count_query, filters);
                                let count = diesel_async::RunQueryDsl::first::<i64>(
                                    count_query.select(diesel::dsl::count_star()),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("count cost analysis export snapshot", source)
                                })?;
                                let count = u64::try_from(count).map_err(|_| {
                                    integrity("negative cost analysis export count")
                                })?;
                                if count > maximum {
                                    return Err(CostAnalysisRepositoryError::ExportScopeTooLarge {
                                        count,
                                    });
                                }

                                let capacity = usize::try_from(count).map_err(|_| {
                                    integrity("cost analysis export count is not addressable")
                                })?;
                                let mut rows = Vec::with_capacity(capacity);
                                let mut cursor = None::<CostAnalysisProjectionCursor>;
                                loop {
                                    let mut query = cost_analysis_request_projection::table
                                        .filter(
                                            cost_analysis_request_projection::dsl::projection_epoch
                                                .eq(active_epoch),
                                        )
                                        .filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .ge(range.start_time),
                                        )
                                        .filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .lt(range.end_time),
                                        )
                                        .into_boxed();
                                    apply_cost_analysis_filters!(query, filters);
                                    if let Some(cursor) = cursor {
                                        query = query.filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .lt(cursor.cost_event_at)
                                                .or(cost_analysis_request_projection::dsl::cost_event_at
                                                    .eq(cursor.cost_event_at)
                                                    .and(cost_analysis_request_projection::dsl::request_record_id
                                                        .lt(cursor.request_record_id))),
                                        );
                                    }
                                    let parents = diesel_async::RunQueryDsl::load::<
                                        CostAnalysisRequestProjectionRowDb,
                                    >(
                                        query
                                            .order((
                                                cost_analysis_request_projection::dsl::cost_event_at
                                                    .desc(),
                                                cost_analysis_request_projection::dsl::request_record_id
                                                    .desc(),
                                            ))
                                            .limit(COST_ANALYSIS_QUERY_BATCH_MAX as i64)
                                            .select(
                                                CostAnalysisRequestProjectionRowDb::as_select(),
                                            ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("load cost analysis export parents", source)
                                    })?
                                    .into_iter()
                                    .map(CostAnalysisRequestProjectionRowDb::from_db)
                                    .collect::<Vec<_>>();
                                    if parents.is_empty() {
                                        break;
                                    }
                                    let last = parents
                                        .last()
                                        .expect("non-empty export batch has a last parent");
                                    cursor = Some(CostAnalysisProjectionCursor {
                                        cost_event_at: last.cost_event_at,
                                        request_record_id: last.request_record_id,
                                    });
                                    let batch_len = parents.len();
                                    let ids = parents
                                        .iter()
                                        .map(|parent| parent.request_record_id)
                                        .collect::<Vec<_>>();
                                    let gaps = diesel_async::RunQueryDsl::load::<
                                        CostAnalysisGapProjectionRowDb,
                                    >(
                                        cost_analysis_gap_projection::table
                                            .filter(
                                                cost_analysis_gap_projection::dsl::projection_epoch
                                                    .eq(active_epoch),
                                            )
                                            .filter(
                                                cost_analysis_gap_projection::dsl::request_record_id
                                                    .eq_any(&ids),
                                            )
                                            .order((
                                                cost_analysis_gap_projection::dsl::request_record_id
                                                    .asc(),
                                                cost_analysis_gap_projection::dsl::ordinal.asc(),
                                            ))
                                            .select(CostAnalysisGapProjectionRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("load cost analysis export gaps", source)
                                    })?
                                    .into_iter()
                                    .map(CostAnalysisGapProjectionRowDb::from_db)
                                    .collect::<Vec<_>>();
                                    let mut gaps_by_request = BTreeMap::<i64, Vec<_>>::new();
                                    for gap in gaps {
                                        gaps_by_request
                                            .entry(gap.request_record_id)
                                            .or_default()
                                            .push(gap);
                                    }
                                    rows.extend(parents.into_iter().map(|parent| {
                                        let request_record_id = parent.request_record_id;
                                        StoredCostAnalysisProjection {
                                            parent,
                                            gaps: gaps_by_request
                                                .remove(&request_record_id)
                                                .unwrap_or_default(),
                                        }
                                    }));
                                    if !gaps_by_request.is_empty() {
                                        return Err(integrity(
                                            "cost analysis export gap references a missing parent",
                                        ));
                                    }
                                    if batch_len < COST_ANALYSIS_QUERY_BATCH_MAX {
                                        break;
                                    }
                                }
                                if rows.len() != capacity {
                                    return Err(integrity(
                                        "cost analysis export snapshot count changed",
                                    ));
                                }
                                Ok(CostAnalysisExportSnapshot { rows })
                            })
                            .await
                        }
                    )
                })
            })
            .await
    }

    pub(crate) async fn list_request_record_ids_after(
        database: &DatabaseRuntime,
        after_request_record_id: i64,
        limit: usize,
        workload: DatabaseWorkload,
    ) -> Result<Vec<i64>, CostAnalysisRepositoryError> {
        if after_request_record_id < 0 || !(1..=COST_ANALYSIS_SOURCE_BATCH_MAX).contains(&limit) {
            return Err(integrity("invalid cost analysis rebuild scan"));
        }
        let limit = i64::try_from(limit).map_err(|_| integrity("invalid rebuild batch limit"))?;
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<i64>(
                            request_record::table
                                .filter(request_record::dsl::record_id.gt(after_request_record_id))
                                .order(request_record::dsl::record_id.asc())
                                .limit(limit)
                                .select(request_record::dsl::record_id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("scan RequestRecords for rebuild", source))
                    })
                })
            })
            .await
    }

    pub(crate) async fn begin_rebuild(
        database: &DatabaseRuntime,
        expected: &CostAnalysisProjectionStateRow,
        replacement: &CostAnalysisProjectionStateRow,
        workload: DatabaseWorkload,
    ) -> Result<bool, CostAnalysisRepositoryError> {
        validate_state(replacement)?;
        if replacement.mode != "REBUILDING"
            || replacement.active_epoch != expected.active_epoch.checked_add(1).unwrap_or(0)
            || replacement.updated_at <= expected.updated_at
        {
            return Err(integrity("invalid cost analysis rebuild transition"));
        }
        let expected = expected.clone();
        let replacement = replacement.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if backend == DatabaseBackendKind::Postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query("SELECT pg_advisory_xact_lock(75250010)"),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("lock cost analysis rebuild", source))?;
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_analysis_projection_state::table
                                        .filter(cost_analysis_projection_state::dsl::id.eq(1_i16))
                                        .filter(
                                            cost_analysis_projection_state::dsl::active_epoch
                                                .eq(expected.active_epoch),
                                        )
                                        .filter(
                                            cost_analysis_projection_state::dsl::mode
                                                .eq(&expected.mode),
                                        )
                                        .filter(
                                            cost_analysis_projection_state::dsl::updated_at
                                                .eq(expected.updated_at),
                                        ),
                                )
                                .set(CostAnalysisProjectionStateRowDb::to_db(&replacement)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("start cost analysis rebuild", source))?;
                            if affected == 0 {
                                return Ok(false);
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(cost_analysis_request_projection::table),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("clear cost analysis projections", source)
                            })?;
                            Ok(true)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub(crate) async fn validate_rebuild(
        database: &DatabaseRuntime,
        active_epoch: i64,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisRebuildValidation, CostAnalysisRepositoryError> {
        if active_epoch <= 0 {
            return Err(integrity("invalid cost analysis rebuild epoch"));
        }
        let sql = format!(
            "SELECT \
                CAST((SELECT COUNT(*) FROM request_record) AS BIGINT) AS source_count, \
                CAST((SELECT COUNT(*) FROM cost_analysis_request_projection p WHERE p.projection_epoch = {active_epoch}) AS BIGINT) AS projection_count, \
                CAST((SELECT COUNT(*) FROM request_record r \
                    LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
                    WHERE p.request_record_id IS NULL OR p.projection_epoch <> {active_epoch} \
                    OR p.source_cost_fact_revision <> COALESCE((SELECT MAX(cf.revision) FROM cost_fact cf WHERE cf.request_record_id = r.record_id), 0)) AS BIGINT) AS inconsistent_count, \
                CAST((SELECT COUNT(*) FROM cost_analysis_gap_projection g \
                    LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = g.request_record_id \
                        AND p.projection_epoch = g.projection_epoch \
                        AND p.source_cost_fact_revision = g.source_cost_fact_revision \
                    WHERE p.request_record_id IS NULL) AS BIGINT) AS orphan_gap_count, \
                (SELECT MAX(CASE \
                    WHEN cf.created_at IS NOT NULL AND cf.created_at >= r.persisted_at \
                        AND (e.observed_at IS NULL OR cf.created_at >= e.observed_at) \
                        THEN cf.created_at \
                    WHEN e.observed_at IS NOT NULL AND e.observed_at >= r.persisted_at \
                        THEN e.observed_at \
                    ELSE r.persisted_at END) \
                 FROM request_record r \
                 LEFT JOIN cost_fact cf ON cf.request_record_id = r.record_id \
                    AND NOT EXISTS (SELECT 1 FROM cost_fact newer \
                        WHERE newer.request_record_id = cf.request_record_id \
                        AND newer.revision > cf.revision) \
                 LEFT JOIN reported_cost_evidence e ON e.request_record_id = r.record_id) AS source_watermark_at, \
                (SELECT MAX(source_changed_at) FROM cost_analysis_request_projection WHERE projection_epoch = {active_epoch}) AS projected_watermark_at"
        );
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::get_result::<RebuildValidationRow>(
                            diesel::sql_query(sql),
                            &mut **conn,
                        )
                        .await
                        .map(|row| CostAnalysisRebuildValidation {
                            source_count: row.source_count,
                            projection_count: row.projection_count,
                            inconsistent_count: row.inconsistent_count,
                            orphan_gap_count: row.orphan_gap_count,
                            source_watermark_at: row.source_watermark_at,
                            projected_watermark_at: row.projected_watermark_at,
                        })
                        .map_err(|source| db_error("validate cost analysis rebuild", source))
                    })
                })
            })
            .await
    }

    #[cfg(test)]
    pub(crate) async fn corrupt_projection_for_test(
        database: &DatabaseRuntime,
        request_record_id: i64,
        source_fingerprint: Option<String>,
        api_key_name: Option<String>,
    ) -> Result<(), CostAnalysisRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let affected = match (source_fingerprint, api_key_name) {
                            (Some(fingerprint), None) => diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_analysis_request_projection::table.filter(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .eq(request_record_id),
                                    ),
                                )
                                .set(
                                    cost_analysis_request_projection::dsl::source_fingerprint
                                        .eq(fingerprint),
                                ),
                                &mut **conn,
                            )
                            .await,
                            (None, Some(name)) => diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_analysis_request_projection::table.filter(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .eq(request_record_id),
                                    ),
                                )
                                .set(cost_analysis_request_projection::dsl::api_key_name.eq(name)),
                                &mut **conn,
                            )
                            .await,
                            _ => return Err(integrity("invalid test projection corruption")),
                        }
                        .map_err(|source| {
                            db_error("corrupt test cost analysis projection", source)
                        })?;
                        if affected != 1 {
                            return Err(integrity("test projection corruption missed row"));
                        }
                        Ok(())
                    })
                })
            })
            .await
    }

    pub(crate) async fn load_projection(
        database: &DatabaseRuntime,
        request_record_id: i64,
        workload: DatabaseWorkload,
    ) -> Result<Option<StoredCostAnalysisProjection>, CostAnalysisRepositoryError> {
        if request_record_id <= 0 {
            return Err(CostAnalysisRepositoryError::InvalidRequestRecordId);
        }
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let parent = diesel_async::RunQueryDsl::first::<
                                CostAnalysisRequestProjectionRowDb,
                            >(
                                cost_analysis_request_projection::table
                                    .filter(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .eq(request_record_id),
                                    )
                                    .select(CostAnalysisRequestProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("load cost analysis projection", source))?
                            .map(CostAnalysisRequestProjectionRowDb::from_db);
                            let Some(parent) = parent else {
                                return Ok(None);
                            };
                            let gaps =
                                diesel_async::RunQueryDsl::load::<CostAnalysisGapProjectionRowDb>(
                                    cost_analysis_gap_projection::table
                                        .filter(
                                            cost_analysis_gap_projection::dsl::request_record_id
                                                .eq(request_record_id),
                                        )
                                        .order(cost_analysis_gap_projection::dsl::ordinal.asc())
                                        .select(CostAnalysisGapProjectionRowDb::as_select()),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load cost analysis projection gaps", source)
                                })?
                                .into_iter()
                                .map(CostAnalysisGapProjectionRowDb::from_db)
                                .collect();
                            Ok(Some(StoredCostAnalysisProjection { parent, gaps }))
                        }
                    )
                })
            })
            .await
    }

    pub(crate) async fn load_state(
        database: &DatabaseRuntime,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisProjectionStateRow, CostAnalysisRepositoryError> {
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<CostAnalysisProjectionStateRowDb>(
                            cost_analysis_projection_state::table
                                .filter(cost_analysis_projection_state::dsl::id.eq(1_i16))
                                .select(CostAnalysisProjectionStateRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map(CostAnalysisProjectionStateRowDb::from_db)
                        .map_err(|source| db_error("load cost analysis projection state", source))
                    })
                })
            })
            .await
    }

    pub(crate) async fn compare_and_set_state(
        database: &DatabaseRuntime,
        expected_epoch: i64,
        expected_mode: &str,
        expected_updated_at: i64,
        replacement: &CostAnalysisProjectionStateRow,
        workload: DatabaseWorkload,
    ) -> Result<bool, CostAnalysisRepositoryError> {
        validate_state(replacement)?;
        if expected_epoch <= 0
            || expected_updated_at < 0
            || !matches!(expected_mode, "READY" | "REBUILDING" | "REBUILD_FAILED")
        {
            return Err(integrity("invalid projection state CAS expectation"));
        }
        let expected_mode = expected_mode.to_string();
        let replacement = replacement.clone();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                cost_analysis_projection_state::table
                                    .filter(cost_analysis_projection_state::dsl::id.eq(1_i16))
                                    .filter(
                                        cost_analysis_projection_state::dsl::active_epoch
                                            .eq(expected_epoch),
                                    )
                                    .filter(
                                        cost_analysis_projection_state::dsl::mode
                                            .eq(&expected_mode),
                                    )
                                    .filter(
                                        cost_analysis_projection_state::dsl::updated_at
                                            .eq(expected_updated_at),
                                    ),
                            )
                            .set(CostAnalysisProjectionStateRowDb::to_db(&replacement)),
                            &mut **conn,
                        )
                        .await
                        .map(|affected| affected == 1)
                        .map_err(|source| {
                            db_error("compare-and-set cost analysis projection state", source)
                        })
                    })
                })
            })
            .await
    }
}

fn validate_projection(
    projection: &ProjectedCostAnalysisRequest,
) -> Result<(), CostAnalysisRepositoryError> {
    let parent = &projection.parent;
    if parent.request_record_id <= 0
        || parent.projection_epoch <= 0
        || parent.source_cost_fact_revision < 0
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
            || gap.source_cost_fact_revision != parent.source_cost_fact_revision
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
mod tests {
    use super::*;
    use crate::{
        cost::rating::{CostFactDraft, RatingFingerprint, RatingTrigger},
        database::{
            TestDatabase,
            cost_fact::{CostFactRepository, PersistedCostFact},
            request_record::{PersistOutcome, RequestRecordRepository, success_record_fixture},
        },
        service::{
            cost_analysis::projection::{LatestCostFactSource, build_projection},
            request_evidence::EvidenceEnvelopeV10,
        },
    };

    fn manual_rerate(source: &PersistedCostFact, marker: u8) -> CostFactDraft {
        CostFactDraft::try_new(
            RatingTrigger::ManualRerate,
            Some(format!("repository rerate {marker}")),
            source.fact.status(),
            source.fact.context().cloned(),
            source.fact.calculated().cloned(),
            source.fact.known_subtotal().cloned(),
            source.fact.lines().to_vec(),
            source.fact.issues().to_vec(),
            RatingFingerprint::from_bytes([marker; 32]),
        )
        .expect("manual rerate fixture should preserve a valid CostFact shape")
    }

    async fn insert_request(database: &TestDatabase, suffix: u64) -> i64 {
        let request_id = format!("75a50000-0000-4000-8000-{suffix:012x}");
        let record = success_record_fixture(&request_id, 1_000 + i64::try_from(suffix).unwrap());
        let envelope =
            EvidenceEnvelopeV10::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .expect("repository fixture envelope should be valid");
        match RequestRecordRepository::persist_envelope(database, &envelope)
            .await
            .expect("repository fixture should persist")
        {
            PersistOutcome::Inserted { request_record_id } => request_record_id,
            outcome => panic!("unexpected repository fixture outcome: {outcome:?}"),
        }
    }

    async fn snapshot_for(
        database: &TestDatabase,
        request_record_id: i64,
    ) -> CostAnalysisSourceSnapshot {
        let batch = CostAnalysisRepository::load_source_batch(
            database,
            &[request_record_id],
            DatabaseWorkload::Background,
        )
        .await
        .expect("source snapshot should load");
        assert_eq!(batch.query_count, COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT);
        assert_eq!(batch.snapshots.len(), 1);
        batch.snapshots.into_iter().next().unwrap()
    }

    async fn repository_contract(database: &TestDatabase) {
        let empty =
            CostAnalysisRepository::load_source_batch(database, &[], DatabaseWorkload::Background)
                .await
                .expect("empty source batch should succeed");
        assert!(empty.snapshots.is_empty());
        assert_eq!(empty.query_count, 0);
        assert!(matches!(
            CostAnalysisRepository::load_source_batch(
                database,
                &vec![1; COST_ANALYSIS_SOURCE_BATCH_MAX + 1],
                DatabaseWorkload::Background,
            )
            .await,
            Err(CostAnalysisRepositoryError::SourceBatchTooLarge)
        ));

        let first_id = insert_request(database, 1).await;
        let second_id = insert_request(database, 2).await;
        let batch = CostAnalysisRepository::load_source_batch(
            database,
            &[second_id, first_id, first_id],
            DatabaseWorkload::Background,
        )
        .await
        .expect("deduplicated source batch should load");
        assert_eq!(batch.query_count, COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT);
        assert_eq!(batch.snapshots.len(), 2);
        assert!(
            batch
                .snapshots
                .iter()
                .all(|snapshot| snapshot.usage.is_some())
        );
        assert!(
            batch
                .snapshots
                .iter()
                .all(|snapshot| snapshot.reported.is_some())
        );

        let source_v1 = snapshot_for(database, first_id).await;
        let initial = match &source_v1.latest_cost_fact {
            LatestCostFactSource::Valid(cost_fact) => {
                assert_eq!(cost_fact.revision, 1);
                cost_fact.clone()
            }
            latest => panic!("expected valid initial CostFact, got {latest:?}"),
        };
        let projection_v1 = build_projection(&source_v1, 1, initial.created_at + 10)
            .expect("initial projection should build");
        assert_eq!(
            CostAnalysisRepository::write_projection(
                database,
                &projection_v1,
                DatabaseWorkload::Background,
            )
            .await
            .expect("initial projection should persist"),
            ProjectionWriteOutcome::Inserted
        );
        assert_eq!(
            CostAnalysisRepository::write_projection(
                database,
                &projection_v1,
                DatabaseWorkload::Background,
            )
            .await
            .expect("identical projection should be idempotent"),
            ProjectionWriteOutcome::NoOp
        );

        let rerate_v2 =
            CostFactRepository::append_manual(database, first_id, &manual_rerate(&initial, 2))
                .await
                .expect("revision two should append")
                .aggregate;
        let source_v2 = snapshot_for(database, first_id).await;
        assert!(matches!(
            &source_v2.latest_cost_fact,
            LatestCostFactSource::Valid(fact) if fact.revision == 2
        ));
        let projection_v2 = build_projection(&source_v2, 1, rerate_v2.created_at + 10)
            .expect("revision two projection should build");
        let rerate_v3 =
            CostFactRepository::append_manual(database, first_id, &manual_rerate(&rerate_v2, 3))
                .await
                .expect("revision three should append")
                .aggregate;
        let source_v3 = snapshot_for(database, first_id).await;
        let projection_v3 = build_projection(&source_v3, 1, rerate_v3.created_at + 10)
            .expect("revision three projection should build");

        let (write_v2, write_v3) = tokio::join!(
            CostAnalysisRepository::write_projection(
                database,
                &projection_v2,
                DatabaseWorkload::Background,
            ),
            CostAnalysisRepository::write_projection(
                database,
                &projection_v3,
                DatabaseWorkload::Background,
            )
        );
        assert!(write_v2.is_ok());
        assert!(write_v3.is_ok());
        let stored = CostAnalysisRepository::load_projection(
            database,
            first_id,
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("latest projection should load")
        .expect("latest projection should exist");
        assert_eq!(stored.parent.source_cost_fact_revision, 3);
        assert_eq!(
            stored.parent.source_fingerprint,
            projection_v3.parent.source_fingerprint
        );
        assert_eq!(stored.gaps.len(), projection_v3.gaps.len());
        assert_eq!(
            CostAnalysisRepository::write_projection(
                database,
                &projection_v1,
                DatabaseWorkload::Background,
            )
            .await
            .expect("lower revision should be skipped"),
            ProjectionWriteOutcome::SkippedLowerRevision
        );

        let mut conflicting = projection_v3.clone();
        conflicting.parent.source_fingerprint = "f".repeat(64);
        assert!(matches!(
            CostAnalysisRepository::write_projection(
                database,
                &conflicting,
                DatabaseWorkload::Background,
            )
            .await,
            Err(CostAnalysisRepositoryError::Integrity(_))
        ));

        let rerate_v4 =
            CostFactRepository::append_manual(database, first_id, &manual_rerate(&rerate_v3, 4))
                .await
                .expect("revision four should append")
                .aggregate;
        let projection_v4 = build_projection(
            &snapshot_for(database, first_id).await,
            1,
            rerate_v4.created_at + 10,
        )
        .expect("revision four projection should build");
        assert!(matches!(
            CostAnalysisRepository::write_projection_with_delete_failpoint(
                database,
                &projection_v4,
            )
            .await,
            Err(CostAnalysisRepositoryError::InjectedFailure)
        ));
        let after_rollback = CostAnalysisRepository::load_projection(
            database,
            first_id,
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("projection should load after rollback")
        .expect("projection should survive rollback");
        assert_eq!(after_rollback.parent.source_cost_fact_revision, 3);
        assert_eq!(after_rollback.gaps.len(), projection_v3.gaps.len());
        assert_eq!(
            CostAnalysisRepository::write_projection(
                database,
                &projection_v4,
                DatabaseWorkload::Background,
            )
            .await
            .expect("revision four should replace atomically"),
            ProjectionWriteOutcome::Replaced
        );

        let stored_v4 = CostAnalysisRepository::load_projection(
            database,
            first_id,
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("projection should load for query assertions")
        .expect("projection should exist for query assertions");
        let parent = &stored_v4.parent;
        let range = CostAnalysisTimeRange::try_new(
            parent.cost_event_at,
            parent.cost_event_at.saturating_add(1),
        )
        .unwrap();
        let matching_filters = vec![
            CostAnalysisFilter {
                api_key_id: Some(parent.api_key_id),
                ..Default::default()
            },
            CostAnalysisFilter {
                provider_id: parent.provider_id,
                ..Default::default()
            },
            CostAnalysisFilter {
                model_id: parent.model_id,
                ..Default::default()
            },
            CostAnalysisFilter {
                source_id: parent.source_id,
                ..Default::default()
            },
            CostAnalysisFilter {
                downstream_protocol: Some(match parent.downstream_protocol.as_str() {
                    "OPENAI" => DownstreamProtocol::Openai,
                    "RESPONSES" => DownstreamProtocol::Responses,
                    "ANTHROPIC" => DownstreamProtocol::Anthropic,
                    "GEMINI" => DownstreamProtocol::Gemini,
                    value => panic!("unexpected downstream protocol {value}"),
                }),
                ..Default::default()
            },
            CostAnalysisFilter {
                upstream_protocol: parent
                    .upstream_protocol
                    .as_deref()
                    .map(|value| match value {
                        "OPENAI" => UpstreamProtocol::Openai,
                        "RESPONSES" => UpstreamProtocol::Responses,
                        "ANTHROPIC" => UpstreamProtocol::Anthropic,
                        "GEMINI" => UpstreamProtocol::Gemini,
                        value => panic!("unexpected upstream protocol {value}"),
                    }),
                ..Default::default()
            },
            CostAnalysisFilter {
                model_kind: parent.model_kind.as_deref().map(|value| match value {
                    "CHAT" => ModelKind::Chat,
                    "EMBEDDING" => ModelKind::Embedding,
                    "RERANK" => ModelKind::Rerank,
                    value => panic!("unexpected model kind {value}"),
                }),
                ..Default::default()
            },
            CostAnalysisFilter {
                request_status: Some(match parent.request_status.as_str() {
                    "SUCCESS" => crate::schema::enum_def::RequestRecordStatus::Success,
                    "ERROR" => crate::schema::enum_def::RequestRecordStatus::Error,
                    "CANCELLED" => crate::schema::enum_def::RequestRecordStatus::Cancelled,
                    value => panic!("unexpected request status {value}"),
                }),
                ..Default::default()
            },
            CostAnalysisFilter {
                usage_completeness: parent.usage_completeness.map(|value| match value {
                    0 => UsageCompleteness::Partial,
                    1 => UsageCompleteness::Complete,
                    value => panic!("unexpected usage completeness {value}"),
                }),
                ..Default::default()
            },
            CostAnalysisFilter {
                usage_finality: parent.usage_finality.map(|value| match value {
                    0 => UsageFinality::NonFinal,
                    1 => UsageFinality::Final,
                    value => panic!("unexpected usage finality {value}"),
                }),
                ..Default::default()
            },
            CostAnalysisFilter {
                rating_status: parent.rating_status.as_deref().map(|value| match value {
                    "RATED" => RatingStatus::Rated,
                    "PARTIALLY_RATED" => RatingStatus::PartiallyRated,
                    "UNRATED" => RatingStatus::Unrated,
                    "RATING_FAILED" => RatingStatus::RatingFailed,
                    "NOT_BILLABLE" => RatingStatus::NotBillable,
                    value => panic!("unexpected rating status {value}"),
                }),
                ..Default::default()
            },
            CostAnalysisFilter {
                currency_code: parent
                    .local_currency_code
                    .as_deref()
                    .map(|value| crate::cost::rate_card::CurrencyCode::parse(value).unwrap()),
                ..Default::default()
            },
        ];
        for filters in &matching_filters {
            assert_eq!(
                CostAnalysisRepository::count_filtered_projections(
                    database,
                    1,
                    range,
                    filters,
                    DatabaseWorkload::Foreground,
                )
                .await
                .expect("each individual filter should execute"),
                1,
                "individual filter did not match its projected value: {filters:?}",
            );
        }
        let mut combined = CostAnalysisFilter::default();
        for filters in matching_filters {
            combined.api_key_id = combined.api_key_id.or(filters.api_key_id);
            combined.provider_id = combined.provider_id.or(filters.provider_id);
            combined.model_id = combined.model_id.or(filters.model_id);
            combined.source_id = combined.source_id.or(filters.source_id);
            combined.downstream_protocol =
                combined.downstream_protocol.or(filters.downstream_protocol);
            combined.upstream_protocol = combined.upstream_protocol.or(filters.upstream_protocol);
            combined.model_kind = combined.model_kind.or(filters.model_kind);
            combined.request_status = combined.request_status.or(filters.request_status);
            combined.usage_completeness =
                combined.usage_completeness.or(filters.usage_completeness);
            combined.usage_finality = combined.usage_finality.or(filters.usage_finality);
            combined.rating_status = combined.rating_status.or(filters.rating_status);
            combined.currency_code = combined.currency_code.or(filters.currency_code);
        }
        assert_eq!(
            CostAnalysisRepository::count_filtered_projections(
                database,
                1,
                range,
                &combined,
                DatabaseWorkload::Foreground,
            )
            .await
            .expect("combined filters should execute"),
            1,
        );
        let outside = CostAnalysisTimeRange::try_new(
            parent.cost_event_at.saturating_add(1),
            parent.cost_event_at.saturating_add(2),
        )
        .unwrap();
        assert_eq!(
            CostAnalysisRepository::count_filtered_projections(
                database,
                1,
                outside,
                &CostAnalysisFilter::default(),
                DatabaseWorkload::Foreground,
            )
            .await
            .expect("exclusive end boundary should execute"),
            0,
        );
        let mismatch = CostAnalysisFilter {
            api_key_id: Some(parent.api_key_id.saturating_add(999)),
            ..Default::default()
        };
        assert_eq!(
            CostAnalysisRepository::count_filtered_projections(
                database,
                1,
                range,
                &mismatch,
                DatabaseWorkload::Foreground,
            )
            .await
            .expect("empty filter result should execute"),
            0,
        );

        let third_id = insert_request(database, 3).await;
        for request_record_id in [second_id, third_id] {
            let source = snapshot_for(database, request_record_id).await;
            let mut projection = build_projection(
                &source,
                1,
                stored_v4
                    .parent
                    .projected_at
                    .saturating_add(request_record_id),
            )
            .expect("pagination projection should build");
            projection.parent.cost_event_at = parent.cost_event_at;
            CostAnalysisRepository::write_projection(
                database,
                &projection,
                DatabaseWorkload::Background,
            )
            .await
            .expect("pagination projection should persist");
        }
        let pagination_range = CostAnalysisTimeRange::try_new(
            parent.cost_event_at,
            parent.cost_event_at.saturating_add(1),
        )
        .unwrap();
        let mut cursor = None;
        let mut paged_ids = Vec::new();
        loop {
            let page = CostAnalysisRepository::scan_filtered_projections(
                database,
                1,
                pagination_range,
                &CostAnalysisFilter::default(),
                cursor,
                CostAnalysisProjectionOrder::Descending,
                1,
                DatabaseWorkload::Foreground,
            )
            .await
            .expect("keyset page should load");
            paged_ids.extend(page.rows.iter().map(|row| row.parent.request_record_id));
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(paged_ids, vec![third_id, second_id, first_id]);
        assert_eq!(paged_ids.iter().copied().collect::<BTreeSet<_>>().len(), 3);
        let export = CostAnalysisRepository::load_export_snapshot(
            database,
            1,
            pagination_range,
            &CostAnalysisFilter::default(),
            3,
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("exact-limit export snapshot should load");
        assert_eq!(
            export
                .rows
                .iter()
                .map(|row| row.parent.request_record_id)
                .collect::<Vec<_>>(),
            vec![third_id, second_id, first_id],
        );
        assert!(matches!(
            CostAnalysisRepository::load_export_snapshot(
                database,
                1,
                pagination_range,
                &CostAnalysisFilter::default(),
                2,
                DatabaseWorkload::Foreground,
            )
            .await,
            Err(CostAnalysisRepositoryError::ExportScopeTooLarge { count: 3 })
        ));
        let empty_export = CostAnalysisRepository::load_export_snapshot(
            database,
            1,
            outside,
            &CostAnalysisFilter::default(),
            3,
            DatabaseWorkload::Foreground,
        )
        .await
        .expect("empty export snapshot should load");
        assert!(empty_export.rows.is_empty());
        if database.backend() == DatabaseBackendKind::Sqlite {
            let indexed_shapes = [
                ("1 = 1", "idx_cost_analysis_projection_time"),
                (
                    "api_key_id = 1",
                    "idx_cost_analysis_projection_api_key_time",
                ),
                (
                    "provider_id = 1",
                    "idx_cost_analysis_projection_provider_time",
                ),
                ("model_id = 1", "idx_cost_analysis_projection_model_time"),
                ("source_id = 1", "idx_cost_analysis_projection_source_time"),
                (
                    "request_status = 'SUCCESS'",
                    "idx_cost_analysis_projection_status_time",
                ),
                (
                    "downstream_protocol = 'OPENAI'",
                    "idx_cost_analysis_projection_downstream_time",
                ),
                (
                    "upstream_protocol = 'OPENAI'",
                    "idx_cost_analysis_projection_upstream_time",
                ),
                (
                    "model_kind = 'CHAT'",
                    "idx_cost_analysis_projection_model_kind_time",
                ),
                (
                    "usage_completeness = 1",
                    "idx_cost_analysis_projection_usage_completeness_time",
                ),
                (
                    "usage_finality = 1",
                    "idx_cost_analysis_projection_usage_finality_time",
                ),
                (
                    "rating_status = 'RATED'",
                    "idx_cost_analysis_projection_rating_status_time",
                ),
                (
                    "local_currency_code = 'USD'",
                    "idx_cost_analysis_projection_currency_time",
                ),
            ];
            for (predicate, expected_index) in indexed_shapes {
                let plan = database.sqlite_query_plan(&format!(
                    "SELECT request_record_id FROM cost_analysis_request_projection \
                     WHERE projection_epoch = 1 AND cost_event_at >= 0 \
                       AND cost_event_at < 9223372036854775807 AND {predicate} \
                     ORDER BY cost_event_at DESC, request_record_id DESC LIMIT 201"
                ));
                assert!(
                    plan.iter().any(|line| line.contains(expected_index)),
                    "query should use {expected_index}: {plan:?}",
                );
                assert!(
                    plan.iter().all(|line| !line.contains("USE TEMP B-TREE")),
                    "filtered keyset query must not require an unindexed sort: {plan:?}",
                );
            }
        }

        let mut latest_revision = rerate_v4;
        for revision in 5..=100 {
            latest_revision = CostFactRepository::append_manual(
                database,
                first_id,
                &manual_rerate(&latest_revision, u8::try_from(revision).unwrap()),
            )
            .await
            .unwrap_or_else(|error| panic!("revision {revision} should append: {error}"))
            .aggregate;
        }
        assert_eq!(latest_revision.revision, 100);
        let projection_v100 = build_projection(
            &snapshot_for(database, first_id).await,
            1,
            latest_revision.created_at.saturating_add(10),
        )
        .expect("revision 100 projection should build");
        assert_eq!(
            CostAnalysisRepository::write_projection(
                database,
                &projection_v100,
                DatabaseWorkload::Background,
            )
            .await
            .expect("revision 100 projection should persist"),
            ProjectionWriteOutcome::Replaced,
        );
        assert_eq!(
            CostAnalysisRepository::write_projection(
                database,
                &projection_v4,
                DatabaseWorkload::Background,
            )
            .await
            .expect("late revision four must be safely ignored"),
            ProjectionWriteOutcome::SkippedLowerRevision,
        );
        assert_eq!(
            CostAnalysisRepository::load_projection(
                database,
                first_id,
                DatabaseWorkload::Foreground,
            )
            .await
            .unwrap()
            .unwrap()
            .parent
            .source_cost_fact_revision,
            100,
        );

        let state = CostAnalysisRepository::load_state(database, DatabaseWorkload::Foreground)
            .await
            .expect("projection state should load");
        let mut degraded = state.clone();
        degraded.health = "DEGRADED".into();
        degraded.consecutive_failures = 1;
        degraded.last_safe_error_code = Some("TEST_DEGRADED".into());
        degraded.updated_at = degraded.updated_at.saturating_add(1);
        assert!(
            CostAnalysisRepository::compare_and_set_state(
                database,
                state.active_epoch,
                &state.mode,
                state.updated_at,
                &degraded,
                DatabaseWorkload::Background,
            )
            .await
            .expect("matching state CAS should succeed")
        );
        assert!(
            !CostAnalysisRepository::compare_and_set_state(
                database,
                state.active_epoch,
                &state.mode,
                state.updated_at,
                &state,
                DatabaseWorkload::Background,
            )
            .await
            .expect("stale state CAS should report false")
        );
    }

    #[tokio::test]
    async fn sqlite_source_batch_revision_guard_atomic_gaps_and_state_cas() {
        let database =
            TestDatabase::new_sqlite_default("r75-cost-analysis-repository.sqlite").await;
        repository_contract(&database).await;
    }

    #[tokio::test]
    #[ignore = "requires dedicated PostgreSQL 17 database cyder_r75_migration_test"]
    async fn postgres17_source_batch_revision_guard_atomic_gaps_and_state_cas() {
        let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
            .expect("CYDER_TEST_POSTGRES_URL must name the dedicated PostgreSQL 17 database");
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_r75_migration_test",
            "postgres",
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        repository_contract(&database).await;
    }
}
