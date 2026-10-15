//! Database group membership, exact rank and pagination over retained facts.
//! SUM sees 16-bit limbs only after a per-group cardinality bound proves that
//! its signed integer accumulator cannot overflow on SQLite or PostgreSQL.
use super::{
    PersistenceError, integrity,
    scan::StatementPage,
    selection::{JOINS, Scope, SourceSelection},
};
use crate::source27_statistics::{StatisticsOperationsOrder, StatisticsOperationsQuery};
use cyder_domain::statistics::operations::*;
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

#[derive(QueryableByName)]
pub(in crate::source27_statistics) struct RankRow {
    #[diesel(sql_type=Nullable<Text>)]
    pub kind: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pub total: i64,
    #[diesel(sql_type=BigInt)]
    pub exceeded: i64,
}
pub(in crate::source27_statistics) fn group(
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
pub(in crate::source27_statistics) fn query(
    query: &StatisticsOperationsQuery,
) -> Result<StatementPage, PersistenceError> {
    let selection = query.plan.selection;
    let source = SourceSelection::new(selection)?;
    let scope = source.scope;
    let current = query.plan.current;
    let previous = query.plan.previous;
    let period = format!(
        "CASE WHEN r.received_at>={} AND r.received_at<{} THEN 0 ELSE 1 END",
        current.start_ms, current.end_ms
    );
    let ranges = std::iter::once(current)
        .chain(previous)
        .map(|r| {
            format!(
                "(r.received_at>={} AND r.received_at<{})",
                r.start_ms, r.end_ms
            )
        })
        .collect::<Vec<_>>()
        .join(" OR ");
    let selected = format!(
        "SELECT r.record_id,r.logical_model_id,{period} AS period FROM request_record r {JOINS} WHERE ({}) AND ({ranges})",
        scope.predicate
    );
    let (join, model) = if selection.view == OperationsView::Request {
        ("LEFT JOIN request_execution_component p ON p.request_record_id=r.record_id AND p.component_role='PRIMARY' LEFT JOIN request_execution_component e ON e.request_record_id=r.record_id".to_owned(),"p.model_id")
    } else {
        (
            format!("JOIN request_execution_component e ON {}", source.component),
            "e.model_id",
        )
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
    let membership = format!(
        "SELECT r.record_id,r.period,{kind} AS kind,{id} AS id,e.component_ordinal FROM selected_requests r {join}"
    );
    let (joins,value)=match query.order {
        StatisticsOperationsOrder::Requests=>(String::new(),"0".to_owned()),
        StatisticsOperationsOrder::OutputTokens=>(
            "LEFT JOIN request_usage_quantity q ON q.request_record_id=m.record_id AND q.component_ordinal=m.component_ordinal AND q.measure='TOKEN' AND q.direction='OUTPUT' AND q.modality='TEXT' AND q.cache_kind='NOT_APPLICABLE' AND q.purpose='STANDARD' AND q.observation_scope='COMPONENT' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') AND q.availability='KNOWN'".to_owned(),"COALESCE(q.quantity,0)".into()),
        StatisticsOperationsOrder::Money=>match selection.money_metric {
            OperationsMoneyMetric::Valuation|OperationsMoneyMetric::Cost => {
                let permitted=if selection.money_metric==OperationsMoneyMetric::Cost {"c.billing_mode IN ('COST_ONLY','WALLET_AND_COST')"} else {"c.billing_mode<>'FREE'"};
                ("LEFT JOIN cost_component c ON c.request_record_id=m.record_id AND c.component_ordinal=m.component_ordinal LEFT JOIN cost_usd_component u ON u.request_record_id=m.record_id AND u.component_ordinal=m.component_ordinal AND u.amount_kind='VALUATION'".into(),
                    format!("CASE WHEN {permitted} THEN CASE WHEN c.currency_code='USD' THEN COALESCE(c.adjusted_subtotal_picos,0) ELSE COALESCE(u.usd_amount_picos,0) END ELSE 0 END"))
            }
            OperationsMoneyMetric::WalletDebit => (
                "LEFT JOIN credit_settlement s ON s.request_record_id=m.record_id LEFT JOIN credit_transaction t ON t.request_record_id=m.record_id AND t.kind='COST_DEBIT' LEFT JOIN credit_settlement_component a ON a.request_record_id=m.record_id AND a.component_ordinal=m.component_ordinal LEFT JOIN cost_usd_component u ON u.request_record_id=m.record_id AND u.component_ordinal=m.component_ordinal AND u.amount_kind='WALLET_DEBIT'".into(),
                "CASE WHEN t.amount_picos<0 OR (s.status='SETTLED' AND s.converted_amount_picos=0) THEN CASE WHEN s.account_currency_code='USD' OR a.converted_amount_picos=0 THEN COALESCE(a.converted_amount_picos,0) ELSE COALESCE(u.usd_amount_picos,0) END ELSE 0 END".into()),
        },
    };
    let raw = format!(
        "SELECT m.kind,m.id,m.record_id,m.period,CASE WHEN m.period=0 THEN {value} ELSE 0 END AS value FROM membership m {joins}"
    );
    // A COUNT result itself is signed BIGINT, while a raw nonnegative value is
    // at most i64::MAX. Each limb is <=65535. Guard inside each SUM argument,
    // not outside SUM: the latter would detect overflow after it happened.
    const SAFE_ROWS: i64 = i64::MAX / 65_535;
    let counts = "SELECT kind,id,CAST(COUNT(*) AS BIGINT) AS n,CAST(COUNT(DISTINCT CASE WHEN period=0 THEN record_id ELSE NULL END) AS BIGINT) AS requests FROM raw GROUP BY kind,id";
    let sums=(0..8).map(|i|if query.order==StatisticsOperationsOrder::Requests {
        if i<4 {format!("((c.requests >> {}) & 65535) AS p{i}",16*i)} else {format!("CAST(0 AS BIGINT) AS p{i}")}
    } else if i<4 {
        format!("CAST(SUM(CASE WHEN c.n<={SAFE_ROWS} AND r.value>=0 THEN ((r.value >> {}) & 65535) ELSE 0 END) AS BIGINT) AS p{i}",16*i)
    } else {format!("CAST(0 AS BIGINT) AS p{i}")}).collect::<Vec<_>>().join(",");
    let values = if query.order == StatisticsOperationsOrder::Requests {
        format!("SELECT c.kind,c.id,{sums},CAST(0 AS BIGINT) AS exceeded FROM counts c")
    } else {
        format!(
            "SELECT c.kind,c.id,{sums},MAX(CASE WHEN c.n>{SAFE_ROWS} OR r.value<0 THEN 1 ELSE 0 END) AS exceeded FROM counts c JOIN raw r ON r.kind=c.kind AND r.id=c.id GROUP BY c.kind,c.id,c.n"
        )
    };
    let mut ctes = vec![
        format!("selected_requests AS ({selected})"),
        format!("membership AS ({membership})"),
        format!("raw AS ({raw})"),
        format!("counts AS ({counts})"),
        format!("n0 AS ({values})"),
    ];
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
            "n{limb} AS (SELECT kind,id,{fields},exceeded FROM n{})",
            limb - 1
        ));
    }
    let order = (0..8)
        .rev()
        .map(|i| format!("p{i} DESC"))
        .collect::<Vec<_>>()
        .join(",");
    ctes.push(format!("paged AS (SELECT kind,id,ROW_NUMBER() OVER(ORDER BY {order},kind,id) AS ordinal FROM n7 ORDER BY {order},kind,id LIMIT {} OFFSET {})",query.page.limit,query.page.offset));
    Ok(StatementPage {
        sql: format!(
            "WITH {} SELECT p.kind,p.id,CAST((SELECT COUNT(*) FROM n7) AS BIGINT) AS total,CAST(COALESCE((SELECT MAX(exceeded) FROM n7),0) AS BIGINT) AS exceeded FROM (SELECT 1 AS singleton) one LEFT JOIN paged p ON 1=1 ORDER BY p.ordinal",
            ctes.join(",")
        ),
        scope: Scope {
            predicate: String::new(),
            values: scope.values,
        },
    })
}

#[cfg(any(test, feature = "test-support"))]
impl crate::source27_statistics::StatisticsRepository {
    pub async fn operations_fact_rank_probe(
        database: &crate::runtime::DatabaseRuntime,
        query: StatisticsOperationsQuery,
    ) -> Result<(i64, Vec<OperationsGroup>), PersistenceError> {
        use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
        let page = self::query(&query)?;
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
