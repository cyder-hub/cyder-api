//! Page membership and ranking stay in the database. Limb carry is normalized
//! before ORDER BY so amounts above i64 and low-limb overflow sort exactly.
use super::{
    PersistenceError, StatisticsOperationsOrder, StatisticsOperationsQuery, grouping, scope::Scope,
    segments::Segments,
};
use cyder_domain::statistics::operations::OperationsMoneyMetric;
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

#[derive(QueryableByName)]
pub(super) struct PageRow {
    #[diesel(sql_type=Nullable<Text>)]
    pub group_kind: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub group_id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pub total: i64,
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn query(
    query: &StatisticsOperationsQuery,
) -> Result<Option<(String, Scope)>, PersistenceError> {
    with_edges(query, &super::reader::Cells::new())
}

pub(super) fn with_edges(
    query: &StatisticsOperationsQuery,
    edges: &super::reader::Cells,
) -> Result<Option<(String, Scope)>, PersistenceError> {
    let segments = Segments::heads(query);
    if segments.is_empty() && edges.is_empty() {
        return Ok(None);
    }
    let (template, scope) = if segments.is_empty() {
        (
            None,
            Scope {
                predicate: String::new(),
                values: vec![],
            },
        )
    } else {
        let (template, scope) = segments.sql(query.plan.selection, true)?;
        (Some(template), scope)
    };
    let expressions = grouping::expressions(query.plan.selection);
    let (joins,values) = match query.order {
        StatisticsOperationsOrder::Requests => (
            "LEFT JOIN statistics_operations_request r USING(row_key)".to_owned(),
            (0..8).map(|limb|if limb<4 {format!("((r.success_count >> {}) & 65535)+((r.error_count >> {}) & 65535)+((r.cancelled_count >> {}) & 65535)",limb*16,limb*16,limb*16)} else {"0".into()}).collect::<Vec<_>>()
        ),
        StatisticsOperationsOrder::OutputTokens => (
            "LEFT JOIN statistics_operations_usage u USING(row_key)".to_owned(),
            (0..8).map(|limb|format!("u.output_sum_{limb}")).collect(),
        ),
        StatisticsOperationsOrder::Money => {
            let metric=match query.plan.selection.money_metric {OperationsMoneyMetric::Valuation=>"VALUATION",OperationsMoneyMetric::Cost=>"COST",OperationsMoneyMetric::WalletDebit=>"WALLET_DEBIT"};
            (format!("LEFT JOIN statistics_operations_money m ON m.row_key=k.row_key AND m.metric='{metric}' AND m.currency_code=''"),
             (0..8).map(|limb|format!("m.usd_picos_{limb}")).collect())
        },
    };
    let sums = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            format!(
                "COALESCE(CAST(SUM(CASE WHEN s.period=0 THEN {v} ELSE 0 END) AS BIGINT),0) AS p{i}"
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut sources = Vec::new();
    if let Some(template) = template {
        sources.push(
            template
                .replace(
                    "{fields}",
                    &format!(
                        "{} AS group_kind,{} AS group_id,{sums}",
                        expressions.kind, expressions.id
                    ),
                )
                .replace("{joins}", &joins)
                .replace("{extra}", "")
                .replace(
                    "{group}",
                    &format!("{},{}", expressions.kind, expressions.id),
                ),
        );
    }
    if !edges.is_empty() {
        let mut rows = Vec::new();
        for ((period, bucket, group), cell) in edges {
            if *bucket != -1 {
                return Err(super::integrity("ranking edge has a trend coordinate"));
            }
            let group = group.ok_or_else(|| super::integrity("ranking edge lacks a group"))?;
            let (kind, id) = grouping::encode(group);
            grouping::decode(kind, id)?;
            let amount = if *period == 0 {
                match query.order {
                    StatisticsOperationsOrder::Requests => {
                        u128::from(cell.totals.requests.total().map_err(super::integrity)?)
                    }
                    StatisticsOperationsOrder::OutputTokens => cell.totals.tokens.output.known_sum,
                    StatisticsOperationsOrder::Money => {
                        u128::try_from(match query.plan.selection.money_metric {
                            OperationsMoneyMetric::Valuation => {
                                cell.totals.valuation.known_usd_picos
                            }
                            OperationsMoneyMetric::Cost => cell.totals.cost.known_usd_picos,
                            OperationsMoneyMetric::WalletDebit => {
                                cell.wallet_usd
                                    .as_ref()
                                    .ok_or_else(|| super::integrity("wallet ranking visibility"))?
                                    .known_usd_picos
                            }
                        })
                        .map_err(super::integrity)?
                    }
                }
            } else if *period == 1 {
                0
            } else {
                return Err(super::integrity("invalid ranking period"));
            };
            let parts = super::super::wide::limbs(amount)
                .iter()
                .map(|v| format!("CAST({v} AS BIGINT)"))
                .collect::<Vec<_>>()
                .join(",");
            rows.push(format!("('{kind}',CAST({id} AS BIGINT),{parts})"));
        }
        sources.push(format!("SELECT * FROM edge_rows"));
        let columns = (0..8)
            .map(|i| format!("p{i}"))
            .collect::<Vec<_>>()
            .join(",");
        // Edge values contain checked integers and closed group kinds only.
        let edge_cte = format!(
            "edge_rows(group_kind,group_id,{columns}) AS (VALUES {})",
            rows.join(",")
        );
        return finish(query, scope, sources, Some(edge_cte));
    }
    finish(query, scope, sources, None)
}

fn finish(
    query: &StatisticsOperationsQuery,
    scope: Scope,
    sources: Vec<String>,
    edge_cte: Option<String>,
) -> Result<Option<(String, Scope)>, PersistenceError> {
    let mut ctes = edge_cte.into_iter().collect::<Vec<_>>();
    let sums = (0..8)
        .map(|i| format!("CAST(SUM(p{i}) AS BIGINT) AS p{i}"))
        .collect::<Vec<_>>()
        .join(",");
    // Both periods contribute membership, only the current period contributes
    // rank values. Edge and rollup values are disjoint and normalize together.
    ctes.push(format!(
        "raw_values AS ({})",
        sources
            .into_iter()
            .map(|s| format!("SELECT * FROM ({s}) v"))
            .collect::<Vec<_>>()
            .join(" UNION ALL ")
    ));
    ctes.push(format!(
        "n0 AS (SELECT group_kind,group_id,{sums} FROM raw_values GROUP BY group_kind,group_id)"
    ));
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
            "n{limb} AS (SELECT group_kind,group_id,{fields} FROM n{})",
            limb - 1
        ));
    }
    let order = (0..8)
        .rev()
        .map(|i| format!("p{i} DESC"))
        .collect::<Vec<_>>()
        .join(",");
    ctes.push(format!("selected AS (SELECT group_kind,group_id,ROW_NUMBER() OVER (ORDER BY {order},group_kind,group_id) AS ordinal FROM n7 ORDER BY {order},group_kind,group_id LIMIT {} OFFSET {})",query.page.limit,query.page.offset));
    Ok(Some((
        format!(
            "WITH {} SELECT selected.group_kind,selected.group_id,CAST((SELECT COUNT(*) FROM n7) AS BIGINT) AS total FROM (SELECT 1 AS singleton) one LEFT JOIN selected ON 1=1 ORDER BY selected.ordinal",
            ctes.join(",")
        ),
        scope,
    )))
}

#[derive(QueryableByName)]
pub(super) struct LabelRow {
    #[diesel(sql_type=Text)]
    pub group_kind: String,
    #[diesel(sql_type=BigInt)]
    pub group_id: i64,
    #[diesel(sql_type=Nullable<Text>)]
    pub name: Option<String>,
    #[diesel(sql_type=BigInt)]
    pub label_received_at: i64,
    #[diesel(sql_type=BigInt)]
    pub label_record_id: i64,
}
pub(super) fn labels(
    query: &StatisticsOperationsQuery,
    groups: &[cyder_domain::statistics::operations::OperationsGroup],
    all_groups: bool,
) -> Result<Option<(String, Scope)>, PersistenceError> {
    if groups.is_empty() {
        return Ok(None);
    }
    let segments = Segments::heads(query);
    if segments.is_empty() {
        return Ok(None);
    }
    let (template, scope) = segments.sql(query.plan.selection, true)?;
    let e = grouping::expressions(query.plan.selection);
    let predicate = if all_groups {
        "1=1".to_owned()
    } else {
        grouping::predicate(query.plan.selection, groups)?
    };
    let raw=template.replace(" GROUP BY {group}","")
        .replace("{fields}",&format!("{} AS group_kind,{} AS group_id,{} AS name,k.label_received_at,k.label_record_id,ROW_NUMBER() OVER (PARTITION BY {},{} ORDER BY k.label_received_at DESC,k.label_record_id DESC,k.row_key DESC) AS ordinal",e.kind,e.id,e.name,e.kind,e.id))
        .replace("{joins}","").replace("{extra}",&format!("AND {} IS NOT NULL AND ({predicate})",e.name));
    Ok(Some((
        format!(
            "WITH labels AS ({raw}) SELECT group_kind,group_id,name,label_received_at,label_record_id FROM labels WHERE ordinal=1"
        ),
        scope,
    )))
}
