//! Database group membership, exact rank and pagination over retained facts.
//! SUM sees 16-bit limbs only after a per-group cardinality bound proves that
//! its signed integer accumulator cannot overflow on SQLite or PostgreSQL.
use super::{
    PersistenceError, integrity,
    scan::StatementPage,
    selection::{JOINS, Scope, SourceSelection},
};
use crate::statistics::{StatisticsOperationsOrder, StatisticsOperationsQuery};
use cyder_domain::statistics::operations::*;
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
pub(in crate::statistics) fn query(
    query: &StatisticsOperationsQuery,
    postgres: bool,
) -> Result<StatementPage, PersistenceError> {
    let selection = query.plan.selection;
    let source = SourceSelection::new(selection)?;
    let scope = source.scope;
    let current = query.plan.current;
    let period = format!(
        "CASE WHEN r.received_at>={} AND r.received_at<{} THEN 0 ELSE 1 END",
        current.start_ms, current.end_ms
    );
    let ranges = std::iter::once(current)
        .chain(query.plan.previous)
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
        scope.predicate
    );
    let from = format!(
        "FROM selected_requests s JOIN request_record r ON r.record_id=s.record_id {JOINS}"
    );
    let detailed_output = selection.view == OperationsView::Component
        && query.order == StatisticsOperationsOrder::OutputTokens;
    let mut ctes = vec![format!("selected_requests AS ({selected})")];
    if detailed_output {
        // Output is one explicit quantity selection. The broad disclosed total
        // wins over TEXT/IMAGE and DETAIL never becomes an additive quantity.
        let scalar = |key: &str| {
            if postgres {
                format!("q.value->>'{key}'")
            } else {
                format!("json_extract(q.value,'$.{key}')")
            }
        };
        let quantity = scalar("quantity");
        let modality = scalar("modality");
        let source = scalar("source");
        let purpose = scalar("purpose");
        let predicate = format!(
            "{}='TOKEN' AND {}='OUTPUT' AND COALESCE({},'')<>'DETAIL' AND {quantity} IS NOT NULL",
            scalar("measure"),
            scalar("direction"),
            scalar("accounting_role")
        );
        let owners=[(1,"$.usage","d.billing_json::jsonb->'usage'"),(0,"$.tool.usage","d.billing_json::jsonb->'tool'->'usage'")].into_iter().map(|(primary,path,body)|{
            let (join,ordinal)=if postgres {(format!("CROSS JOIN LATERAL jsonb_array_elements(COALESCE({body},'[]'::jsonb)) WITH ORDINALITY AS q(value,idx)"),"q.idx")}else{(format!("JOIN json_each(d.billing_json,'{path}') q"),"q.key")};
            format!("SELECT r.record_id,{primary} AS is_primary,{modality} AS modality,CAST({quantity} AS BIGINT) AS quantity,CASE WHEN {source} IN ('PROVIDER_REPORTED','CONTRACT_GUARANTEED') THEN 1 ELSE 0 END AS reported,CASE WHEN {purpose}='PROVIDER_TOTAL' THEN 1 ELSE 0 END AS provider_total,{ordinal} AS ordinal {from} {join} WHERE {predicate}")
        }).collect::<Vec<_>>().join(" UNION ALL ");
        ctes.push(format!("output_observed AS ({owners})"));
        ctes.push("output_ordered AS (SELECT *,ROW_NUMBER() OVER(PARTITION BY record_id,is_primary,modality ORDER BY reported DESC,provider_total DESC,ordinal) AS choice FROM output_observed)".into());
        ctes.push("owner_output AS (SELECT record_id,is_primary,CAST(COALESCE(MAX(CASE WHEN modality='ALL' THEN quantity END),SUM(CASE WHEN modality IN ('TEXT','IMAGE') THEN quantity END)) AS BIGINT) AS quantity FROM output_ordered WHERE choice=1 GROUP BY record_id,is_primary)".into());
    }
    let membership = |primary: bool| {
        let model = if primary {
            "r.model_id"
        } else {
            "tmv.model_id"
        };
        let (kind, id) = match selection.grouping {
            OperationsGrouping::Physical => (
                format!("CASE WHEN {model} IS NULL THEN 'UNKNOWN' ELSE 'PHYSICAL' END"),
                format!("COALESCE({model},0)"),
            ),
            OperationsGrouping::Logical => (
                format!(
                    "CASE WHEN r.logical_model_id IS NOT NULL THEN 'LOGICAL' WHEN {model} IS NOT NULL THEN 'PHYSICAL_DIRECT' ELSE 'UNKNOWN' END"
                ),
                "COALESCE(r.logical_model_id,0)".into(),
            ),
        };
        let value = match query.order {
            StatisticsOperationsOrder::Requests => "CAST(0 AS BIGINT)".into(),
            StatisticsOperationsOrder::OutputTokens => {
                if detailed_output {
                    "ou.quantity".into()
                } else {
                    "d.known_output_tokens".into()
                }
            }
            StatisticsOperationsOrder::Money => {
                let (total, tool, status, excluded, unknown) = match selection.money_metric {
                    OperationsMoneyMetric::Valuation => (
                        "d.pricing_usd_amount_picos",
                        "t.tool_pricing_usd_amount_picos",
                        "t.primary_pricing_status",
                        "NOT_BILLABLE",
                        "'UNRATED','RATING_FAILED'",
                    ),
                    OperationsMoneyMetric::Cost => (
                        "d.cost_usd_amount_picos",
                        "t.tool_cost_usd_amount_picos",
                        "t.primary_cost_status",
                        "NOT_BILLABLE",
                        "'UNRATED','RATING_FAILED'",
                    ),
                    OperationsMoneyMetric::WalletDebit => (
                        "d.wallet_usd_amount_picos",
                        "t.tool_wallet_usd_amount_picos",
                        "t.primary_wallet_settlement_status",
                        "NOT_REQUIRED",
                        "'UNSETTLED'",
                    ),
                };
                if selection.view == OperationsView::Request {
                    total.into()
                } else if !primary {
                    tool.into()
                } else {
                    format!(
                        "CASE WHEN t.request_record_id IS NULL THEN {total} WHEN {status}='{excluded}' THEN 0 WHEN {status} IN ({unknown}) THEN NULL ELSE {total}-COALESCE({tool},0) END"
                    )
                }
            }
        };
        let output_join = if detailed_output {
            format!(
                "LEFT JOIN owner_output ou ON ou.record_id=r.record_id AND ou.is_primary={}",
                i32::from(primary)
            )
        } else {
            String::new()
        };
        let predicate = if selection.view == OperationsView::Request {
            "1=1"
        } else if primary {
            &source.primary
        } else {
            &source.tool
        };
        format!(
            "SELECT r.record_id,s.period,{kind} AS kind,{id} AS id,{} AS is_primary,{value} AS value {from} {output_join} WHERE {predicate}",
            i32::from(primary)
        )
    };
    let raw = if selection.view == OperationsView::Request {
        membership(true)
    } else {
        format!("{} UNION ALL {}", membership(true), membership(false))
    };
    ctes.push(format!("raw AS ({raw})"));
    Ok(exact_page(
        ctes,
        scope,
        query.order == StatisticsOperationsOrder::Requests,
        query.page.limit,
        query.page.offset,
    ))
}

/// Both rank owners supply one raw membership relation, then share integer
/// limb accumulation, stable ties, unknown ordering and post-rank pagination.
pub(super) fn exact_page(
    mut ctes: Vec<String>,
    scope: Scope,
    by_requests: bool,
    limit: i64,
    offset: i64,
) -> StatementPage {
    const SAFE_ROWS: i64 = i64::MAX / 65_535;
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
    let order = (0..8)
        .rev()
        .map(|i| format!("p{i} DESC"))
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
