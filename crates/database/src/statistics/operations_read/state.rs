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
pub(super) struct State {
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
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
    #[diesel(sql_type=BigInt)]
    pending_count: i64,
    #[diesel(sql_type=BigInt)]
    awaiting_usd_count: i64,
    #[diesel(sql_type=BigInt)]
    ingested_count: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    data_updated_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    money_updated_at: Option<i64>,
    #[diesel(sql_type=BigInt)]
    usd_mask_sum: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    retained_from_ms: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    projected_from_ms: Option<i64>,
}
pub(super) const SQL: &str = "WITH ingests AS (SELECT COALESCE(CAST(SUM(CASE WHEN status='PENDING' THEN 1 ELSE 0 END) AS BIGINT),0) AS pending_count,COALESCE(CAST(SUM(CASE WHEN status='AWAITING_USD' THEN 1 ELSE 0 END) AS BIGINT),0) AS awaiting_usd_count,COALESCE(CAST(SUM(CASE WHEN status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END) AS BIGINT),0) AS ingested_count,MAX(ingested_at) AS data_updated_at FROM statistics_ingest_state WHERE schema_epoch=(SELECT schema_epoch FROM statistics_rebuild_state WHERE id=1)),money AS (SELECT MAX(updated_at) AS money_updated_at,COALESCE(CAST(SUM(usd_mask) AS BIGINT),0) AS usd_mask_sum FROM statistics_operations_money_state) SELECT s.schema_epoch,s.status,s.upper_received_at,s.upper_request_record_id,s.cursor_received_at,s.cursor_request_record_id,s.last_success_at,s.updated_at,i.pending_count,i.awaiting_usd_count,i.ingested_count,i.data_updated_at,m.money_updated_at,m.usd_mask_sum,(SELECT MIN(received_at) FROM request_record) AS retained_from_ms,(SELECT MIN(bucket_start_ms) FROM statistics_operations_key WHERE view='REQUEST' AND storage_mode='SIMPLE' AND group_kind='TOTAL' AND bucket_width_ms=60000) AS projected_from_ms FROM statistics_rebuild_state s CROSS JOIN ingests i CROSS JOIN money m WHERE s.id=1";
impl State {
    pub fn projection(&self) -> StatisticsProjectionStatus {
        StatisticsProjectionStatus {
            rebuild_status: self.status.clone(),
            schema_epoch: self.schema_epoch,
            pending_count: self.pending_count,
            awaiting_usd_count: self.awaiting_usd_count,
            cursor_received_at: self.cursor_received_at,
            cursor_request_record_id: self.cursor_request_record_id,
            upper_received_at: self.upper_received_at,
            upper_request_record_id: self.upper_request_record_id,
            last_success_at: self.last_success_at,
            data_updated_at: self
                .data_updated_at
                .into_iter()
                .chain(self.money_updated_at)
                .max(),
        }
    }
    pub fn revision(&self) -> String {
        format!(
            "e{}:s{}:r{}:c{}:d{}:m{}:n{}:p{}:a{}:f{}",
            self.schema_epoch,
            self.status,
            self.updated_at,
            self.cursor_request_record_id.unwrap_or(0),
            self.data_updated_at.unwrap_or(0),
            self.money_updated_at.unwrap_or(0),
            self.ingested_count,
            self.pending_count,
            self.awaiting_usd_count,
            self.usd_mask_sum
        )
    }
    pub fn coverage(&self, range: StatisticsRange) -> ComparisonCoverageInput {
        let state = match self.projection().mode() {
            "READY" => ComparisonProjectionState::Ready,
            "LAGGING" => ComparisonProjectionState::Lagging,
            _ => ComparisonProjectionState::Building,
        };
        ComparisonCoverageInput {
            retained_from_ms: self.retained_from_ms,
            projected_from_ms: self.projected_from_ms,
            projected_through_ms: if self.status == "COMPLETED" {
                Some(range.end_ms)
            } else {
                self.cursor_received_at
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
