//! Database group membership, exact rank and pagination over retained facts.
//! SUM sees 16-bit limbs only after a per-group cardinality bound proves that
//! its signed integer accumulator cannot overflow on SQLite or PostgreSQL.
use super::{
    PersistenceError, integrity,
    scan::StatementPage,
    selection::{JOINS, Scope, SourceSelection},
};
use crate::statistics::{StatisticsOperationsOrder, StatisticsOperationsQuery};
use cyder_domain::statistics::{
    operations::*,
    request::{StatisticsGroup, StatisticsGrouping},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

#[derive(QueryableByName)]
pub(in crate::statistics) struct RankRow {
    #[diesel(sql_type=Nullable<Text>)]
    pub kind: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pub total: i64,
    #[diesel(sql_type=BigInt)]
    pub exceeded: i64,
}

#[cfg(test)]
mod tests {
    #[test]
    fn exact_limb_bound_also_reserves_the_incoming_carry() {
        let limit = i64::MAX as u128;
        let safe_rows = limit / 65_536;
        assert!(safe_rows * 65_535 + safe_rows <= limit);
        let unsafe_rows = limit / 65_535;
        assert!(unsafe_rows * 65_535 + unsafe_rows > limit);
    }
}
pub(in crate::statistics) fn group(
    kind: &str,
    id: i64,
) -> Result<OperationsGroup, PersistenceError> {
    Ok(match (kind, id) {
        ("PHYSICAL", id) if id > 0 => OperationsGroup::Physical(id),
        ("LOGICAL", id) if id > 0 => OperationsGroup::Logical(id),
        ("PHYSICAL_DIRECT", 0) => OperationsGroup::PhysicalDirect,
        ("UNKNOWN", 0) => OperationsGroup::Unknown,
        _ => return Err(integrity("rank group identity")),
    })
}
pub(in crate::statistics) fn group_for_admin(
    kind: &str,
    id: i64,
) -> Result<StatisticsGroup, PersistenceError> {
    Ok(match (kind, id) {
        ("PROVIDER", id) if id > 0 => StatisticsGroup::Provider(id),
        ("PHYSICAL", id) if id > 0 => StatisticsGroup::Physical(id),
        ("LOGICAL", id) if id > 0 => StatisticsGroup::Logical(id),
        ("PHYSICAL_DIRECT", 0) => StatisticsGroup::PhysicalDirect,
        ("UNKNOWN", 0) => StatisticsGroup::Unknown,
        _ => return Err(integrity("native rank group identity")),
    })
}
/// Raw owner rows feed the exact limb sum without first adding i64 values.
/// In REQUEST every owner inherits the parent's group; COMPONENT owns its model.
pub(super) fn membership(
    grouping: StatisticsGrouping,
    selection: OperationsSelection,
    source: &SourceSelection,
    from: &str,
    primary: bool,
    value: String,
) -> String {
    let model = if primary || selection.view == OperationsView::Request {
        "r.model_id"
    } else {
        "tmv.model_id"
    };
    let (kind, id) = match grouping {
        StatisticsGrouping::Provider => (
            "CASE WHEN r.provider_id IS NULL THEN 'UNKNOWN' ELSE 'PROVIDER' END".into(),
            "COALESCE(r.provider_id,0)".into(),
        ),
        StatisticsGrouping::Physical => (
            format!("CASE WHEN {model} IS NULL THEN 'UNKNOWN' ELSE 'PHYSICAL' END"),
            format!("COALESCE({model},0)"),
        ),
        StatisticsGrouping::Logical => (
            format!(
                "CASE WHEN r.logical_model_id IS NOT NULL THEN 'LOGICAL' WHEN {model} IS NOT NULL THEN 'PHYSICAL_DIRECT' ELSE 'UNKNOWN' END"
            ),
            "COALESCE(r.logical_model_id,0)".to_owned(),
        ),
    };
    let predicate = if selection.view == OperationsView::Request {
        "1=1"
    } else if primary {
        &source.primary
    } else {
        &source.tool
    };
    let join = if primary {
        ""
    } else {
        "JOIN request_record_tool t ON t.request_record_id=r.record_id LEFT JOIN model_version tmv ON tmv.id=t.model_version_id"
    };
    format!(
        "SELECT r.record_id,s.period,{kind} AS kind,{id} AS id,{} AS is_primary,{value} AS value {from} {join} WHERE {predicate}",
        i32::from(primary)
    )
}
pub(in crate::statistics) fn query(
    query: &StatisticsOperationsQuery,
    _postgres: bool,
) -> Result<StatementPage, PersistenceError> {
    query_grouped(
        query,
        query.plan.selection.grouping.into(),
        match query.order {
            StatisticsOperationsOrder::Requests => FactRankMetric::Requests,
            StatisticsOperationsOrder::OutputTokens => FactRankMetric::OutputTokens,
            StatisticsOperationsOrder::Money => {
                FactRankMetric::Money(query.plan.selection.money_metric)
            }
        },
    )
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactRankMetric {
    Requests,
    TotalTokens,
    OutputTokens,
    Money(OperationsMoneyMetric),
}
pub(in crate::statistics) fn query_grouped(
    query: &StatisticsOperationsQuery,
    grouping: StatisticsGrouping,
    metric: FactRankMetric,
) -> Result<StatementPage, PersistenceError> {
    query_native(&FactRankQuery {
        selection: query.plan.selection,
        current: query.plan.current,
        previous: query.plan.previous,
        page: query.page,
        grouping,
        metric,
        descending: true,
    })
}
pub(in crate::statistics) struct FactRankQuery {
    pub selection: OperationsSelection,
    pub current: cyder_domain::statistics::StatisticsRange,
    pub previous: Option<cyder_domain::statistics::StatisticsRange>,
    pub page: crate::statistics::StatisticsOperationsPage,
    pub grouping: StatisticsGrouping,
    pub metric: FactRankMetric,
    pub descending: bool,
}
pub(in crate::statistics) fn query_native(
    query: &FactRankQuery,
) -> Result<StatementPage, PersistenceError> {
    let (selection, grouping, metric) = (query.selection, query.grouping, query.metric);
    let source = SourceSelection::new(selection)?;
    let current = query.current;
    let period = format!(
        "CASE WHEN r.received_at>={} AND r.received_at<{} THEN 0 ELSE 1 END",
        current.start_ms, current.end_ms
    );
    let ranges = std::iter::once(current)
        .chain(query.previous)
        .map(|r| {
            format!(
                "(r.received_at>={} AND r.received_at<{})",
                r.start_ms, r.end_ms
            )
        })
        .collect::<Vec<_>>()
        .join(" OR ");
    let selected = format!(
        "SELECT r.record_id,{period} AS period FROM request_record r {JOINS} WHERE ({}) AND ({ranges})",
        source.scope.predicate
    );
    let from = format!(
        "FROM selected_requests s JOIN request_record r ON r.record_id=s.record_id {JOINS}"
    );
    let owner = |primary| {
        let alias = if primary { "d" } else { "t" };
        let known_price = format!(
            "{alias}.pricing_currency_code IS NOT NULL AND (r.api_key_id IS NOT NULL OR {alias}.pricing_status IN ('RATED','PARTIALLY_RATED') OR {alias}.amount_picos<>0 OR {alias}.usd_amount_picos<>0)"
        );
        let value = match metric {
            FactRankMetric::Requests => "CAST(0 AS BIGINT)".into(),
            FactRankMetric::OutputTokens => {
                format!("CASE WHEN ({alias}.usage_flags&16)<>0 THEN {alias}.output_tokens END")
            }
            FactRankMetric::TotalTokens => {
                format!("CASE WHEN ({alias}.usage_flags&4)<>0 THEN {alias}.token_lower_bound END")
            }
            FactRankMetric::Money(money_metric) => match money_metric {
                OperationsMoneyMetric::Valuation => format!(
                    "CASE WHEN r.api_key_id IS NULL AND {alias}.pricing_status='NOT_BILLABLE' THEN CAST(0 AS BIGINT) WHEN {known_price} THEN {alias}.usd_amount_picos END"
                ),
                OperationsMoneyMetric::Cost => format!(
                    "CASE WHEN ({alias}.accounting_flags&1)=0 THEN CAST(0 AS BIGINT) WHEN {known_price} THEN {alias}.usd_amount_picos END"
                ),
                OperationsMoneyMetric::WalletDebit => format!(
                    "CASE WHEN {alias}.wallet_amount_picos>0 THEN {alias}.usd_amount_picos ELSE CAST(0 AS BIGINT) END"
                ),
            },
        };
        let value = if primary {
            value
                .replace("d.usage_flags", "d.primary_usage_flags")
                .replace("d.output_tokens", "d.primary_output_tokens")
                .replace("d.token_lower_bound", "d.primary_token_lower_bound")
                .replace("d.pricing_currency_code", "d.primary_pricing_currency_code")
                .replace("d.pricing_status", "d.primary_pricing_status")
                .replace("d.amount_picos", "d.primary_amount_picos")
                .replace("d.usd_amount_picos", "d.primary_usd_amount_picos")
                .replace("d.wallet_amount_picos", "d.primary_wallet_amount_picos")
        } else {
            value
        };
        membership(grouping, selection, &source, &from, primary, value)
    };
    let raw = format!("{} UNION ALL {}", owner(true), owner(false));
    Ok(exact_page_ordered(
        vec![
            format!("selected_requests AS ({selected})"),
            format!("raw AS ({raw})"),
        ],
        source.scope,
        metric == FactRankMetric::Requests,
        query.page.limit,
        query.page.offset,
        query.descending,
    ))
}

/// Both rank owners supply one raw membership relation, then share integer
/// limb accumulation, stable ties, unknown ordering and post-rank pagination.
pub(super) fn exact_page(
    ctes: Vec<String>,
    scope: Scope,
    by_requests: bool,
    limit: i64,
    offset: i64,
) -> StatementPage {
    exact_page_ordered(ctes, scope, by_requests, limit, offset, true)
}
fn exact_page_ordered(
    mut ctes: Vec<String>,
    scope: Scope,
    by_requests: bool,
    limit: i64,
    offset: i64,
    descending: bool,
) -> StatementPage {
    // Reserve the incoming carry as well as each 16-bit limb's raw sum.
    const SAFE_ROWS: i64 = i64::MAX / 65_536;
    ctes.push("counts AS (SELECT kind,id,CAST(COUNT(*) AS BIGINT) AS n,CAST(COUNT(CASE WHEN period=0 THEN 1 END) AS BIGINT) AS current_n,CAST(COUNT(DISTINCT CASE WHEN period=0 AND is_primary=1 THEN record_id END) AS BIGINT) AS requests,MAX(CASE WHEN period=0 AND value IS NOT NULL THEN 1 ELSE 0 END) AS known FROM raw GROUP BY kind,id)".into());
    let sums=(0..8).map(|i|if by_requests {
        if i<4 {format!("((c.requests >> {}) & 65535) AS p{i}",16*i)}else{format!("CAST(0 AS BIGINT) AS p{i}")}
    }else if i<4 {format!("CAST(SUM(CASE WHEN c.n<={SAFE_ROWS} AND r.period=0 AND r.value>=0 THEN ((r.value >> {}) & 65535) ELSE 0 END) AS BIGINT) AS p{i}",16*i)}else{format!("CAST(0 AS BIGINT) AS p{i}")}).collect::<Vec<_>>().join(",");
    let known = if by_requests {
        "1"
    } else {
        "CASE WHEN c.current_n=0 THEN 1 ELSE c.known END"
    };
    let values = if by_requests {
        format!(
            "SELECT c.kind,c.id,{sums},CAST(0 AS BIGINT) AS exceeded,{known} AS has_known FROM counts c"
        )
    } else {
        format!(
            "SELECT c.kind,c.id,{sums},MAX(CASE WHEN c.n>{SAFE_ROWS} OR r.value<0 THEN 1 ELSE 0 END) AS exceeded,{known} AS has_known FROM counts c JOIN raw r ON r.kind=c.kind AND r.id=c.id GROUP BY c.kind,c.id,c.n,c.current_n,c.known"
        )
    };
    ctes.push(format!("n0 AS ({values})"));
    for limb in 1..8 {
        let fields = (0..8)
            .map(|i| {
                if i == limb - 1 {
                    format!("(p{i} & 65535) AS p{i}")
                } else if i == limb {
                    format!("p{i}+(p{} >> 16) AS p{i}", i - 1)
                } else {
                    format!("p{i}")
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        ctes.push(format!(
            "n{limb} AS (SELECT kind,id,{fields},exceeded,has_known FROM n{})",
            limb - 1
        ));
    }
    let direction = if descending { "DESC" } else { "ASC" };
    let order = (0..8)
        .rev()
        .map(|i| format!("p{i} {direction}"))
        .collect::<Vec<_>>()
        .join(",");
    ctes.push(format!("paged AS (SELECT kind,id,ROW_NUMBER() OVER(ORDER BY has_known DESC,{order},kind,id) AS ordinal FROM n7 ORDER BY has_known DESC,{order},kind,id LIMIT {} OFFSET {})",limit,offset));
    StatementPage {
        cacheable: false,
        sql: format!(
            "WITH {} SELECT p.kind,p.id,CAST((SELECT COUNT(*) FROM n7) AS BIGINT) AS total,CAST(COALESCE((SELECT MAX(exceeded) FROM n7),0) AS BIGINT) AS exceeded FROM (SELECT 1 AS singleton) one LEFT JOIN paged p ON 1=1 ORDER BY p.ordinal",
            ctes.join(",")
        ),
        scope: Scope {
            predicate: String::new(),
            values: scope.values,
        },
    }
}

#[cfg(any(test, feature = "test-support"))]
impl crate::statistics::StatisticsRepository {
    pub async fn operations_fact_rank_probe_with_metric(
        database: &crate::runtime::DatabaseRuntime,
        query: StatisticsOperationsQuery,
        grouping: StatisticsGrouping,
        metric: FactRankMetric,
    ) -> Result<(i64, Vec<StatisticsGroup>), PersistenceError> {
        use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
        query.validate()?;
        let page = query_grouped(&query, grouping, metric)?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let rows = diesel_async::RunQueryDsl::load::<RankRow>(
                            super::scan::bind(page),
                            &mut **conn,
                        )
                        .await?;
                        let total = rows.first().map_or(0, |row| row.total);
                        let mut groups = Vec::new();
                        for row in rows {
                            if row.exceeded != 0 {
                                return Err(integrity("native exact rank overflow"));
                            }
                            match (row.kind, row.id) {
                                (Some(kind), Some(id)) => groups.push(group_for_admin(&kind, id)?),
                                (None, None) => (),
                                _ => return Err(integrity("native partial rank identity")),
                            }
                        }
                        Ok((total, groups))
                    })
                })
            })
            .await
    }
    pub async fn operations_fact_rank_probe(
        database: &crate::runtime::DatabaseRuntime,
        query: StatisticsOperationsQuery,
    ) -> Result<(i64, Vec<OperationsGroup>), PersistenceError> {
        use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
        let page = self::query(
            &query,
            matches!(
                database.backend(),
                crate::runtime::DatabaseBackendKind::Postgres
            ),
        )?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let rows = diesel_async::RunQueryDsl::load::<RankRow>(
                            super::scan::bind(page),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let total = rows.first().map_or(0, |r| r.total);
                        let mut groups = Vec::new();
                        for row in rows {
                            if row.exceeded != 0 {
                                return Err(integrity("exact rank cardinality or negative value"));
                            }
                            if let (Some(kind), Some(id)) = (row.kind, row.id) {
                                groups.push(group(&kind, id)?);
                            }
                        }
                        Ok((total, groups))
                    })
                })
            })
            .await
    }
}
