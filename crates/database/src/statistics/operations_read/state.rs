use crate::statistics::StatisticsProjectionStatus;
use cyder_domain::statistics::{
    StatisticsRange,
    comparison::*,
    quality::{QUALITY_HISTOGRAM_VERSION, QUALITY_METRIC_DEFINITION_VERSION},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

#[derive(QueryableByName)]
pub(crate) struct StateRow {
    #[diesel(embed)]
    summary: crate::statistics::summary::PackedSnapshotRow,
    #[diesel(sql_type=BigInt)]
    pub schema_epoch: i64,
    #[diesel(sql_type=Text)]
    status: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    upper_received_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    upper_request_record_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    cursor_received_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    cursor_request_record_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    last_success_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    data_updated_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    money_updated_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    retained_from_ms: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    projected_from_ms: Option<i64>,
}
macro_rules! status_sql {
    ($time:literal, $coverage:literal, $aggregate:literal, $shard:literal) => {
        concat!(
            "SELECT s.schema_epoch,s.status,s.upper_received_at,s.upper_request_record_id,s.cursor_received_at,s.cursor_request_record_id,s.last_success_at,c.schema_epoch AS summary_schema_epoch,c.initialized,c.generation,c.rebuild_revision,",
            $time, " AS data_updated_at,", $coverage,
            ",(SELECT ",
            $aggregate,
            " FROM (SELECT shard_id,", $shard,
            " AS shard_text FROM statistics_projection_summary_shard ORDER BY shard_id LIMIT 17) ordered_shards) AS summary_shards FROM statistics_rebuild_state s CROSS JOIN statistics_projection_summary_control c WHERE s.id=1 AND c.id=1"
        )
    };
}
macro_rules! backend_status_sql {
    ($postgres:expr, $time:literal, $coverage:literal) => {
        if $postgres {
            status_sql!(
                $time,
                $coverage,
                "STRING_AGG(shard_text,';' ORDER BY shard_id)",
                "CAST(shard_id AS TEXT)||','||CAST(pending_count AS TEXT)||','||CAST(awaiting_usd_count AS TEXT)||','||CAST(ingested_count AS TEXT)||','||CAST(usd_mask_sum AS TEXT)||','||CAST(mutation_revision AS TEXT)"
            )
        } else {
            status_sql!(
                $time,
                $coverage,
                "GROUP_CONCAT(shard_text,';')",
                "json_array(shard_id,pending_count,awaiting_usd_count,ingested_count,usd_mask_sum,mutation_revision)"
            )
        }
    };
}
pub(crate) fn page_sql(postgres: bool) -> &'static str {
    backend_status_sql!(
        postgres,
        "(SELECT ingested_at FROM statistics_ingest_state WHERE schema_epoch=s.schema_epoch AND ingested_at IS NOT NULL ORDER BY ingested_at DESC LIMIT 1)",
        "(SELECT updated_at FROM statistics_operations_money_state ORDER BY updated_at DESC LIMIT 1) AS money_updated_at,(SELECT received_at FROM request_record ORDER BY received_at LIMIT 1) AS retained_from_ms,(SELECT bucket_start_ms FROM statistics_operations_key WHERE view='REQUEST' AND storage_mode='SIMPLE' AND group_kind='TOTAL' AND bucket_width_ms=60000 ORDER BY bucket_start_ms LIMIT 1) AS projected_from_ms"
    )
}
pub(crate) fn projection_sql(postgres: bool) -> &'static str {
    backend_status_sql!(
        postgres,
        "(SELECT MAX(value) FROM (SELECT (SELECT ingested_at FROM statistics_ingest_state WHERE schema_epoch=s.schema_epoch AND status='INGESTED' AND ingested_at IS NOT NULL ORDER BY ingested_at DESC LIMIT 1) AS value UNION ALL SELECT (SELECT ingested_at FROM statistics_ingest_state WHERE schema_epoch=s.schema_epoch AND status='AWAITING_USD' AND ingested_at IS NOT NULL ORDER BY ingested_at DESC LIMIT 1) AS value) times)",
        "CAST(NULL AS BIGINT) AS money_updated_at,CAST(NULL AS BIGINT) AS retained_from_ms,CAST(NULL AS BIGINT) AS projected_from_ms"
    )
}

/// The SQL is fixed by the backend and PAGE; cached plans never retain a
/// snapshot. PAGE separates the two statements' static query identities.
pub(crate) struct Query<const PAGE: bool>;
impl<const PAGE: bool> diesel::query_builder::QueryId for Query<PAGE> {
    type QueryId = Self;
    const HAS_STATIC_QUERY_ID: bool = true;
}
impl<const PAGE: bool> diesel::query_builder::Query for Query<PAGE> {
    type SqlType = diesel::sql_types::Untyped;
}
impl<C, const PAGE: bool> diesel::RunQueryDsl<C> for Query<PAGE> {}
macro_rules! state_query_backend {
    ($backend:ty, $postgres:expr) => {
        impl<const PAGE: bool> diesel::query_builder::QueryFragment<$backend> for Query<PAGE> {
            fn walk_ast<'b>(
                &'b self,
                mut out: diesel::query_builder::AstPass<'_, 'b, $backend>,
            ) -> diesel::QueryResult<()> {
                crate::statistics::ingest_batch::check_budget_diesel()?;
                out.push_sql(if PAGE {
                    page_sql($postgres)
                } else {
                    projection_sql($postgres)
                });
                Ok(())
            }
        }
    };
}
state_query_backend!(diesel::pg::Pg, true);
state_query_backend!(diesel::sqlite::Sqlite, false);

pub(crate) struct State {
    pub schema_epoch: i64,
    head: StateRow,
    summary: crate::statistics::summary::Snapshot,
}
impl State {
    pub fn decode(rows: Vec<StateRow>) -> Result<Self, crate::error::PersistenceError> {
        let mut rows = rows.into_iter();
        let head = rows
            .next()
            .ok_or_else(|| super::integrity("missing status metadata"))?;
        if rows.next().is_some() {
            return Err(super::integrity("duplicate status metadata"));
        }
        let summary = head.summary.decode()?;
        if head.schema_epoch != head.summary.summary_schema_epoch {
            return Err(super::integrity("summary and rebuild epoch differ"));
        }
        Ok(Self {
            schema_epoch: head.schema_epoch,
            head,
            summary,
        })
    }

    pub fn projection(&self) -> StatisticsProjectionStatus {
        StatisticsProjectionStatus {
            rebuild_status: self.head.status.clone(),
            schema_epoch: self.schema_epoch,
            pending_count: self.summary.counts.pending,
            awaiting_usd_count: self.summary.counts.awaiting_usd,
            cursor_received_at: self.head.cursor_received_at,
            cursor_request_record_id: self.head.cursor_request_record_id,
            upper_received_at: self.head.upper_received_at,
            upper_request_record_id: self.head.upper_request_record_id,
            last_success_at: self.head.last_success_at,
            data_updated_at: self
                .head
                .data_updated_at
                .into_iter()
                .chain(self.head.money_updated_at)
                .max(),
        }
    }
    pub fn projection_status(&self) -> StatisticsProjectionStatus {
        let mut status = self.projection();
        status.data_updated_at = self.head.data_updated_at;
        status
    }
    pub fn revision(&self) -> String {
        self.summary.revision()
    }
    pub fn coverage(&self, range: StatisticsRange) -> ComparisonCoverageInput {
        let state = match self.projection().mode() {
            "READY" => ComparisonProjectionState::Ready,
            "LAGGING" => ComparisonProjectionState::Lagging,
            _ => ComparisonProjectionState::Building,
        };
        ComparisonCoverageInput {
            retained_from_ms: self.head.retained_from_ms,
            projected_from_ms: self.head.projected_from_ms,
            projected_through_ms: if self.head.status == "COMPLETED" {
                Some(range.end_ms)
            } else {
                self.head.cursor_received_at
            },
            state,
            definition: Some(ComparisonDefinition {
                statistics_epoch: self.schema_epoch as u16,
                quality_version: QUALITY_METRIC_DEFINITION_VERSION,
                histogram_version: QUALITY_HISTOGRAM_VERSION,
            }),
        }
    }
}
