//! Exact subminute facts use the same frozen identities and effective leaves
//! as ingestion, constrained by the subject and the active family markers.

use super::super::{STATISTICS_SCHEMA_EPOCH, self_projection::SELF_NUMERIC_COLUMNS};

fn token_fields() -> (String, String) {
    let mut fields = Vec::new();
    let mut duplicates = Vec::new();
    for (prefix, predicate) in [
        (
            "uncached",
            "q.direction='INPUT' AND q.cache_kind='UNCACHED'",
        ),
        (
            "cache_write",
            "q.direction='INPUT' AND q.cache_kind='WRITE'",
        ),
        ("cache_read", "q.direction='INPUT' AND q.cache_kind='READ'"),
        (
            "output",
            "q.direction='OUTPUT' AND q.cache_kind='NOT_APPLICABLE'",
        ),
    ] {
        fields.push(format!("COALESCE(CAST(SUM(CASE WHEN {predicate} AND q.availability='KNOWN' THEN q.quantity ELSE 0 END) AS BIGINT),0) AS {prefix}_sum"));
        fields.push(format!("CAST(SUM(CASE WHEN {predicate} AND q.availability='KNOWN' THEN 1 ELSE 0 END) AS BIGINT) AS {prefix}_known_count"));
        fields.push(format!("CAST(SUM(CASE WHEN {predicate} AND q.availability='UNKNOWN' THEN 1 ELSE 0 END) AS BIGINT) AS {prefix}_unknown_count"));
        duplicates.push(format!("SUM(CASE WHEN {predicate} AND q.availability IN ('KNOWN','UNKNOWN') THEN 1 ELSE 0 END)>1"));
    }
    (fields.join(","), duplicates.join(" OR "))
}

pub(super) fn edge_ctes() -> String {
    let (token_fields, duplicates) = token_fields();
    let token_sums = SELF_NUMERIC_COLUMNS[4..16]
        .iter()
        .map(|column| format!("CAST(SUM(c.{column}) AS BIGINT) AS {column}"))
        .collect::<Vec<_>>()
        .join(",");
    let complete =
        "c.uncached_known_count=1 AND c.cache_write_known_count=1 AND c.cache_read_known_count=1";
    let epoch = STATISTICS_SCHEMA_EPOCH;
    format!(
        r#"
edge_records AS MATERIALIZED (
 SELECT b.bucket_index,r.record_id,r.user_id,r.api_key_id,r.operation,r.status,r.received_at,r.evidence_content_sha256,
        COALESCE(e.model_id,CAST(0 AS BIGINT)) AS primary_model_id,
        COALESCE(r.logical_model_id,CAST(0 AS BIGINT)) AS logical_model_id,
        COALESCE(e.public_name,'') AS primary_label,
        CASE WHEN r.logical_model_id IS NOT NULL THEN COALESCE(lv.public_name,rd.base_requested_model_name,r.requested_model_name) ELSE '' END AS logical_label,
        k.name AS key_label,
        CASE WHEN iq.status='INGESTED' THEN 1 ELSE 0 END AS request_ready,
        CASE WHEN iw.status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END AS wallet_ready
 FROM params p CROSS JOIN segments b CROSS JOIN request_record r
 JOIN api_key a ON a.id=r.api_key_id AND a.user_id=r.user_id
 JOIN api_key_version k ON k.id=r.api_key_version_id AND k.api_key_id=r.api_key_id
 LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id
 LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id
 LEFT JOIN request_execution_component e ON e.request_record_id=r.record_id AND e.component_role='PRIMARY'
 LEFT JOIN statistics_ingest_state iq ON iq.request_record_id=r.record_id AND iq.family='REQUEST' AND iq.amount_kind='NONE' AND iq.schema_epoch={epoch} AND iq.source_fingerprint=r.evidence_content_sha256
 LEFT JOIN statistics_ingest_state iw ON iw.request_record_id=r.record_id AND iw.family='MONEY' AND iw.amount_kind='WALLET_SOURCE' AND iw.schema_epoch={epoch}
 WHERE b.source_kind='EDGE' AND r.user_id=p.user_id AND r.received_at>=p.from_ms AND r.received_at<p.to_ms AND r.received_at>=b.from_ms AND r.received_at<b.to_ms
   AND (p.api_key_id IS NULL OR r.api_key_id=p.api_key_id)
   AND (p.primary_model_id IS NULL OR e.model_id=p.primary_model_id)
   AND (p.logical_model_id IS NULL OR r.logical_model_id=p.logical_model_id)
   AND (p.operation IS NULL OR r.operation=p.operation)
),
edge_token_components AS (
 SELECT er.bucket_index,er.record_id,q.component_ordinal,{token_fields},
        CAST(CASE WHEN {duplicates} THEN 1 ELSE 0 END AS BIGINT) AS integrity_failures
 FROM params p JOIN edge_records er ON er.user_id=p.user_id
 JOIN statistics_ingest_state iu ON iu.request_record_id=er.record_id AND iu.family='USAGE' AND iu.amount_kind='NONE' AND iu.schema_epoch={epoch} AND iu.status='INGESTED' AND iu.source_fingerprint=er.evidence_content_sha256
 JOIN request_usage_quantity q ON q.request_record_id=er.record_id
 WHERE q.measure='TOKEN' AND q.modality='TEXT' AND q.purpose='STANDARD'
   AND q.observation_scope='COMPONENT' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF')
 GROUP BY er.bucket_index,er.record_id,q.component_ordinal
),
edge_tokens AS (
 SELECT c.bucket_index,c.record_id,{token_sums},
        CAST(SUM(CASE WHEN {complete} THEN c.cache_read_sum ELSE 0 END) AS BIGINT) AS cache_ratio_read_sum,
        CAST(SUM(CASE WHEN {complete} THEN c.uncached_sum+c.cache_write_sum+c.cache_read_sum ELSE 0 END) AS BIGINT) AS cache_ratio_input_sum,
        CAST(SUM(CASE WHEN {complete} THEN 1 ELSE 0 END) AS BIGINT) AS cache_ratio_valid_count,
        MAX(c.integrity_failures) AS integrity_failures
 FROM edge_token_components c GROUP BY c.bucket_index,c.record_id
),
edge_wallet_allocations AS (
 SELECT er.bucket_index,er.record_id,
        COALESCE(CAST(SUM(sc.converted_amount_picos) AS BIGINT),0) AS allocation_sum,
        COUNT(sc.converted_amount_picos) AS allocation_known_count,
        MAX(CASE WHEN sc.converted_amount_picos IS NOT NULL AND (sc.converted_amount_picos<0 OR sc.account_currency_code<>p.wallet_currency) THEN 1 ELSE 0 END) AS invalid_allocation
 FROM params p JOIN edge_records er ON er.user_id=p.user_id AND er.wallet_ready=1
 LEFT JOIN credit_settlement_component sc ON sc.request_record_id=er.record_id
 GROUP BY er.bucket_index,er.record_id
),
edge_wallet AS (
 SELECT er.bucket_index,er.record_id,
        s.status AS settlement_status,s.converted_amount_picos,
        CASE WHEN t.amount_picos<0 AND t.amount_picos<>-9223372036854775808 THEN 0-t.amount_picos ELSE 0 END AS debit_picos,
        CASE WHEN t.amount_picos<0 OR (t.id IS NULL AND s.status='SETTLED' AND s.converted_amount_picos=0) THEN 1 ELSE 0 END AS known_debit,
        CASE WHEN t.id IS NOT NULL AND (t.amount_picos>=0 OR t.amount_picos=-9223372036854775808 OR t.credit_account_id<>s.credit_account_id)
                  OR s.converted_amount_picos IS NOT NULL AND s.converted_amount_picos<>COALESCE(0-t.amount_picos,0)
                  OR s.status='UNSETTLED' AND (s.converted_amount_picos IS NOT NULL OR t.id IS NOT NULL OR COALESCE(al.allocation_known_count,0)>0)
                  OR ca.user_id IS NOT NULL AND ca.user_id<>er.user_id
                  OR s.api_key_id IS NOT NULL AND s.api_key_id<>er.api_key_id
                  OR s.account_currency_code IS NOT NULL AND s.account_currency_code<>p.wallet_currency
                  OR ca.currency_code IS NOT NULL AND ca.currency_code<>p.wallet_currency
                  OR COALESCE(al.allocation_sum,0)<>COALESCE(0-t.amount_picos,0)
                  OR COALESCE(al.invalid_allocation,0)<>0
             THEN 1 ELSE 0 END AS integrity_failures
 FROM params p JOIN edge_records er ON er.user_id=p.user_id AND er.wallet_ready=1
 LEFT JOIN credit_settlement s ON s.request_record_id=er.record_id
 LEFT JOIN credit_transaction t ON t.request_record_id=er.record_id AND t.kind='COST_DEBIT'
 LEFT JOIN credit_account ca ON ca.id=s.credit_account_id
 LEFT JOIN edge_wallet_allocations al ON al.record_id=er.record_id AND al.bucket_index=er.bucket_index
)
"#
    )
}

pub(super) fn edge_arm() -> String {
    let mut numeric = Vec::new();
    numeric.push("CAST(er.request_ready AS BIGINT)".to_owned());
    for status in ["SUCCESS", "ERROR", "CANCELLED"] {
        numeric.push(format!(
            "CAST(CASE WHEN er.request_ready=1 AND er.status='{status}' THEN 1 ELSE 0 END AS BIGINT)"
        ));
    }
    for column in &SELF_NUMERIC_COLUMNS[4..19] {
        numeric.push(format!("COALESCE(t.{column},CAST(0 AS BIGINT))"));
    }
    numeric.extend([
        "CAST(CASE WHEN er.wallet_ready=1 AND w.known_debit=1 THEN w.debit_picos ELSE 0 END AS BIGINT)".into(),
        "CAST(CASE WHEN er.wallet_ready=1 AND w.known_debit=1 THEN 1 ELSE 0 END AS BIGINT)".into(),
        "CAST(CASE WHEN er.wallet_ready=1 AND COALESCE(w.known_debit,0)=0 THEN 1 ELSE 0 END AS BIGINT)".into(),
        "CAST(CASE WHEN er.wallet_ready=1 AND w.known_debit=1 AND w.settlement_status='PARTIALLY_SETTLED' THEN 1 ELSE 0 END AS BIGINT)".into(),
    ]);
    let numeric = numeric
        .into_iter()
        .zip(SELF_NUMERIC_COLUMNS)
        .map(|(value, column)| format!("{value} AS {column}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "SELECT er.bucket_index,er.primary_model_id,er.logical_model_id,er.api_key_id,er.operation,er.primary_label,er.logical_label,er.key_label,er.received_at AS label_received_at,er.record_id AS label_request_record_id,{numeric},CAST(CASE WHEN er.request_ready=1 AND er.wallet_ready=0 THEN 1 ELSE 0 END AS BIGINT) AS wallet_pending_count,CASE WHEN w.known_debit=1 THEN p.wallet_currency ELSE '' END AS wallet_currency,CAST(COALESCE(t.integrity_failures,0)+COALESCE(w.integrity_failures,0) AS BIGINT) AS integrity_failures FROM params p JOIN edge_records er ON er.user_id=p.user_id LEFT JOIN edge_tokens t ON t.record_id=er.record_id AND t.bucket_index=er.bucket_index LEFT JOIN edge_wallet w ON w.record_id=er.record_id AND w.bucket_index=er.bucket_index"
    )
}

// Pending coverage comes from distinct source requests, not subtraction after
// grouping. Family ingestion can finish in a different order across requests;
// a clipped subtraction would change coverage when switching grouping or buckets.
pub(super) fn pending_wallet_rollup_arm() -> String {
    let epoch = STATISTICS_SCHEMA_EPOCH;
    let numeric = SELF_NUMERIC_COLUMNS
        .map(|column| format!("CAST(0 AS BIGINT) AS {column}"))
        .join(",");
    format!(
        r#"SELECT b.bucket_index,COALESCE(e.model_id,CAST(0 AS BIGINT)) AS primary_model_id,COALESCE(r.logical_model_id,CAST(0 AS BIGINT)) AS logical_model_id,r.api_key_id,r.operation,COALESCE(e.public_name,'') AS primary_label,CASE WHEN r.logical_model_id IS NOT NULL THEN COALESCE(lv.public_name,rd.base_requested_model_name,r.requested_model_name) ELSE '' END AS logical_label,k.name AS key_label,r.received_at AS label_received_at,r.record_id AS label_request_record_id,{numeric},CAST(1 AS BIGINT) AS wallet_pending_count,CAST('' AS TEXT) AS wallet_currency,CAST(0 AS BIGINT) AS integrity_failures
 FROM params p JOIN statistics_ingest_state iw ON iw.schema_epoch={epoch} AND iw.family='MONEY' AND iw.amount_kind='WALLET_SOURCE' AND iw.status='PENDING'
 JOIN request_record r ON r.record_id=iw.request_record_id AND r.user_id=p.user_id
 JOIN segments b ON b.source_kind IN ('MINUTE','DAY') AND r.received_at>=b.from_ms AND r.received_at<b.to_ms
 JOIN statistics_ingest_state iq ON iq.request_record_id=r.record_id AND iq.schema_epoch={epoch} AND iq.family='REQUEST' AND iq.amount_kind='NONE' AND iq.status='INGESTED'
 JOIN api_key a ON a.id=r.api_key_id AND a.user_id=r.user_id
 JOIN api_key_version k ON k.id=r.api_key_version_id AND k.api_key_id=r.api_key_id
 LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id
 LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id
 LEFT JOIN request_execution_component e ON e.request_record_id=r.record_id AND e.component_role='PRIMARY'
 WHERE (p.api_key_id IS NULL OR r.api_key_id=p.api_key_id)
 AND (p.primary_model_id IS NULL OR e.model_id=p.primary_model_id)
 AND (p.logical_model_id IS NULL OR r.logical_model_id=p.logical_model_id)
 AND (p.operation IS NULL OR r.operation=p.operation)"#
    )
}
