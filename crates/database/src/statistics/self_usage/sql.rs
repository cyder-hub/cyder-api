//! Subject-bound SQL planning shared by totals, trends and both group pages.

use super::super::{StatisticsBucketRange, read::ReadPlan, self_projection::SELF_NUMERIC_COLUMNS};
use crate::error::PersistenceError;

// These immutable scalar inputs are reused by every arm, but must remain
// visible to the planner so absent filters can fold before index selection.
pub(super) const PARAMS_SQL: &str = "params AS NOT MATERIALIZED (SELECT CAST($1 AS BIGINT) AS user_id,CAST($2 AS BIGINT) AS from_ms,CAST($3 AS BIGINT) AS to_ms,CAST($4 AS BIGINT) AS api_key_id,CAST($5 AS BIGINT) AS primary_model_id,CAST($6 AS BIGINT) AS logical_model_id,CAST($7 AS TEXT) AS operation,CAST($8 AS TEXT) AS wallet_currency)";

pub(super) struct SegmentSql {
    pub values: String,
}

impl SegmentSql {
    pub fn new(buckets: &[StatisticsBucketRange]) -> Result<Self, PersistenceError> {
        let mut values = Vec::new();
        for (index, bucket) in buckets.iter().enumerate() {
            if bucket.start_ms == bucket.end_ms {
                continue;
            }
            let plan = ReadPlan::new(bucket.start_ms, bucket.end_ms)?;
            for (start, end) in plan.minutes {
                values.push(format!(
                    "(CAST({index} AS BIGINT),CAST({start} AS BIGINT),CAST({end} AS BIGINT),'MINUTE')"
                ));
            }
            if let Some((start, end)) = plan.day {
                values.push(format!(
                    "(CAST({index} AS BIGINT),CAST({start} AS BIGINT),CAST({end} AS BIGINT),'DAY')"
                ));
            }
            for (start, end) in plan.edges {
                values.push(format!(
                    "(CAST({index} AS BIGINT),CAST({start} AS BIGINT),CAST({end} AS BIGINT),'EDGE')"
                ));
            }
        }
        let values = if values.is_empty() {
            "SELECT CAST(0 AS BIGINT),CAST(0 AS BIGINT),CAST(0 AS BIGINT),CAST('EMPTY' AS TEXT) WHERE FALSE".into()
        } else {
            format!("VALUES {}", values.join(","))
        };
        Ok(Self { values })
    }

    pub fn cte(&self) -> String {
        format!(
            "segments(bucket_index,from_ms,to_ms,source_kind) AS ({})",
            self.values
        )
    }
}

pub(super) fn rollup_arm(table: &str, source_kind: &str) -> String {
    let numeric = SELF_NUMERIC_COLUMNS
        .map(|column| format!("r.{column}"))
        .join(",");
    // All validated segments lie inside the requested range. Keep that bound
    // explicit at the base scan: a multi-segment join can otherwise scan and
    // materialize the User's entire history before matching individual buckets.
    format!(
        "SELECT b.bucket_index,r.primary_model_id,r.logical_model_id,r.api_key_id,r.operation,r.primary_label,r.logical_label,r.key_label,r.label_received_at,r.label_request_record_id,{numeric},CAST(0 AS BIGINT) AS wallet_pending_count,r.wallet_currency,CAST(CASE WHEN r.wallet_currency<>'' AND r.wallet_currency<>p.wallet_currency THEN 1 ELSE 0 END AS BIGINT) AS integrity_failures FROM params p CROSS JOIN segments b CROSS JOIN {table} r WHERE b.source_kind='{source_kind}' AND r.user_id=p.user_id AND r.bucket_start_ms>=p.from_ms AND r.bucket_start_ms<p.to_ms AND r.bucket_start_ms>=b.from_ms AND r.bucket_start_ms<b.to_ms AND (p.api_key_id IS NULL OR r.api_key_id=p.api_key_id) AND (p.primary_model_id IS NULL OR r.primary_model_id=p.primary_model_id) AND (p.logical_model_id IS NULL OR r.logical_model_id=p.logical_model_id) AND (p.operation IS NULL OR r.operation=p.operation)"
    )
}

pub(super) fn group_expressions(logical: bool) -> (&'static str, &'static str, &'static str) {
    if logical {
        (
            "CASE WHEN d.logical_model_id>0 THEN 'LOGICAL' WHEN d.primary_model_id>0 THEN 'PHYSICAL_DIRECT' ELSE 'UNKNOWN' END",
            "CASE WHEN d.logical_model_id>0 THEN d.logical_model_id ELSE 0 END",
            "CASE WHEN d.logical_model_id>0 THEN d.logical_label ELSE NULL END",
        )
    } else {
        (
            "CASE WHEN d.primary_model_id>0 THEN 'PHYSICAL' ELSE 'UNKNOWN' END",
            "d.primary_model_id",
            "CASE WHEN d.primary_model_id>0 THEN d.primary_label ELSE NULL END",
        )
    }
}
