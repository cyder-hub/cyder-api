//! Historical names and IDs are selected solely from the subject's retained
//! requests in the selected range. Live groups and directory names are absent.

use super::types::StatisticsSelfOptionKind;

pub(super) fn search_pattern(search: &str) -> String {
    let mut value = String::with_capacity(search.len() + 2);
    value.push('%');
    for character in search.to_lowercase().chars() {
        if matches!(character, '!' | '%' | '_') {
            value.push('!');
        }
        value.push(character);
    }
    value.push('%');
    value
}

pub(super) fn options_cte(kind: StatisticsSelfOptionKind) -> String {
    let (identity, label, extra, partition) = match kind {
        StatisticsSelfOptionKind::Physical => (
            "e.model_id",
            "e.public_name",
            "JOIN request_execution_component e ON e.request_record_id=r.record_id AND e.component_role='PRIMARY'",
            "id",
        ),
        StatisticsSelfOptionKind::Logical => (
            "r.logical_model_id",
            "COALESCE(lv.public_name,rd.base_requested_model_name,r.requested_model_name)",
            "LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id",
            "id",
        ),
        StatisticsSelfOptionKind::ApiKey => ("r.api_key_id", "k.name", "", "id"),
        StatisticsSelfOptionKind::Operation => ("CAST(0 AS BIGINT)", "r.operation", "", "name"),
    };
    let logical = if kind == StatisticsSelfOptionKind::Logical {
        "AND r.logical_model_id IS NOT NULL"
    } else {
        ""
    };
    format!(
        r#"WITH params AS (SELECT CAST($1 AS BIGINT) AS user_id,CAST($2 AS BIGINT) AS from_ms,CAST($3 AS BIGINT) AS to_ms,CAST($4 AS TEXT) AS search),
 candidates AS (SELECT {identity} AS id,{label} AS name,r.received_at,r.record_id
 FROM params p CROSS JOIN request_record r
 JOIN api_key a ON a.id=r.api_key_id AND a.user_id=r.user_id
 JOIN api_key_version k ON k.id=r.api_key_version_id AND k.api_key_id=r.api_key_id
 {extra} WHERE r.user_id=p.user_id AND r.received_at>=p.from_ms AND r.received_at<p.to_ms {logical}),
 ordered AS (SELECT id,name,ROW_NUMBER() OVER(PARTITION BY {partition} ORDER BY received_at DESC,record_id DESC) AS label_order FROM candidates),
 named AS (SELECT id,name FROM ordered CROSS JOIN params p WHERE label_order=1 AND LOWER(name) LIKE p.search ESCAPE '!')"#
    )
}
