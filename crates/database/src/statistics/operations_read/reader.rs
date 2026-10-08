use super::{
    PersistenceError, StatisticsOperationsQuery, StatisticsOperationsTotals, grouping, integrity,
    money::{self, MoneyAggregate},
    numeric::{self, NumericAggregate},
    quality::{self, HistogramAggregate, QualityAggregate},
    quantity::{self, QuantityAggregate},
    scope::{Bind, Scope},
    segments::Segments,
};
use cyder_domain::statistics::operations::*;
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::{FromSql, FromSqlRow},
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Text, Untyped},
};
use diesel_async::{AsyncConnection, RunQueryDsl, TransactionManager};
use std::collections::BTreeMap;

#[derive(QueryableByName)]
pub(super) struct Coordinates {
    #[diesel(sql_type=BigInt)]
    pub period: i64,
    #[diesel(sql_type=BigInt)]
    pub bucket: i64,
    #[diesel(sql_type=Text)]
    result_group_kind: String,
    #[diesel(sql_type=BigInt)]
    result_group_id: i64,
}
impl Coordinates {
    fn key(&self) -> Result<CellKey, PersistenceError> {
        let group = if self.result_group_kind == "TOTAL" && self.result_group_id == 0 {
            None
        } else {
            Some(grouping::decode(
                &self.result_group_kind,
                self.result_group_id,
            )?)
        };
        Ok((self.period, self.bucket, group))
    }
}
#[derive(QueryableByName)]
pub(super) struct NumericRow {
    #[diesel(embed)]
    coordinates: Coordinates,
    #[diesel(embed)]
    values: NumericAggregate,
}
#[derive(QueryableByName)]
pub(super) struct MoneyRow {
    #[diesel(embed)]
    coordinates: Coordinates,
    #[diesel(embed)]
    values: MoneyAggregate,
}
#[derive(QueryableByName)]
pub(super) struct QuantityRow {
    #[diesel(embed)]
    coordinates: Coordinates,
    #[diesel(embed)]
    values: QuantityAggregate,
}
#[derive(QueryableByName)]
pub(super) struct QualityRow {
    #[diesel(embed)]
    coordinates: Coordinates,
    #[diesel(embed)]
    values: QualityAggregate,
}
#[derive(QueryableByName)]
pub(super) struct HistogramRow {
    #[diesel(embed)]
    coordinates: Coordinates,
    #[diesel(embed)]
    values: HistogramAggregate,
}

pub(super) fn sql(template: &str, fields: &str, joins: &str, extra: &str, group: &str) -> String {
    template
        .replace("{fields}", fields)
        .replace("{joins}", joins)
        .replace("{extra}", extra)
        .replace("{group}", group)
}

pub(super) type CellKey = (i64, i64, Option<OperationsGroup>);
pub(super) type Cells = BTreeMap<CellKey, StatisticsOperationsTotals>;

pub(super) fn merge_period_totals(
    cells: &mut Cells,
    view: OperationsView,
) -> Result<(), PersistenceError> {
    for period in [0, 1] {
        let mut total = StatisticsOperationsTotals::empty(view);
        let mut present = false;
        for ((p, bucket, group), cell) in cells.iter() {
            if *p == period && *bucket >= 0 && group.is_none() {
                total.merge(cell)?;
                present = true;
            }
        }
        cells.remove(&(period, -1, None));
        if present {
            cells.insert((period, -1, None), total);
        }
    }
    Ok(())
}

pub(super) fn bind<DB>(
    sql: String,
    scope: &Scope,
) -> diesel::query_builder::BoxedSqlQuery<'static, DB, diesel::query_builder::SqlQuery>
where
    DB: diesel::backend::Backend,
    i64: ToSql<BigInt, DB> + Send + 'static,
    String: ToSql<Text, DB> + Send + 'static,
{
    let mut query = diesel::sql_query(sql).into_boxed::<DB>();
    for value in &scope.values {
        query = match value {
            Bind::Number(v) => query.bind::<BigInt, _>(*v),
            Bind::Text(v) => query.bind::<Text, _>(v.clone()),
        };
    }
    query
}

async fn load_aggregate<C, R>(
    conn: &mut C,
    packed_sql: String,
    fallback_sql: String,
    scope: &Scope,
) -> Result<Vec<R>, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend> + FromSql<Text, C::Backend>,
    R: FromSqlRow<Untyped, C::Backend> + Send + 'static,
{
    // PostgreSQL aborts a transaction after integer overflow. A savepoint
    // restores it before the exact limb retry; SQLite uses the same path.
    C::TransactionManager::begin_transaction(conn)
        .await
        .map_err(PersistenceError::from)?;
    let result = bind::<C::Backend>(packed_sql, scope).load::<R>(conn).await;
    if result.is_ok() {
        C::TransactionManager::commit_transaction(conn)
            .await
            .map_err(PersistenceError::from)?;
    } else {
        C::TransactionManager::rollback_transaction(conn)
            .await
            .map_err(PersistenceError::from)?;
    }

    match result {
        Ok(rows) => Ok(rows),
        Err(diesel::result::Error::DatabaseError(_, ref info))
            if matches!(
                info.message(),
                "integer overflow" | "bigint out of range" | "value out of range: overflow"
            ) =>
        {
            bind::<C::Backend>(fallback_sql, scope)
                .load::<R>(conn)
                .await
                .map_err(PersistenceError::from)
        }
        Err(error) => Err(PersistenceError::from(error)),
    }
}

pub(super) async fn complete_buckets<C>(
    conn: &mut C,
    query: &StatisticsOperationsQuery,
    groups: Option<&[OperationsGroup]>,
    all_groups: bool,
    include_quality: bool,
) -> Result<Cells, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend> + FromSql<Text, C::Backend>,
    NumericRow: FromSqlRow<Untyped, C::Backend>,
    MoneyRow: FromSqlRow<Untyped, C::Backend>,
    QuantityRow: FromSqlRow<Untyped, C::Backend>,
    QualityRow: FromSqlRow<Untyped, C::Backend>,
    HistogramRow: FromSqlRow<Untyped, C::Backend>,
{
    let view = query.plan.selection.view;
    let segments = if groups.is_some() {
        Segments::heads(query)
    } else {
        Segments::query(query)
    };
    let mut result = Cells::new();
    if segments.is_empty() || groups.is_some_and(|g| g.is_empty()) {
        return Ok(result);
    }
    let (mut template, scope) = segments.sql(query.plan.selection, groups.is_some())?;
    let expressions = grouping::expressions(query.plan.selection);
    let coordinate_fields = if let Some(groups) = groups {
        // Page membership was read in this same snapshot. If the page contains
        // every group, its scope already selects exactly that complete set.
        if !all_groups {
            let predicate = grouping::predicate(query.plan.selection, groups)?;
            template = template.replace("{extra}", &format!("AND ({predicate}) {{extra}}"));
        }
        format!(
            "s.period,s.bucket,{} AS result_group_kind,{} AS result_group_id",
            expressions.kind, expressions.id
        )
    } else {
        "s.period,s.bucket,'TOTAL' AS result_group_kind,CAST(0 AS BIGINT) AS result_group_id".into()
    };
    let coordinate_group = if groups.is_some() {
        format!("s.period,s.bucket,{},{}", expressions.kind, expressions.id)
    } else {
        "s.period,s.bucket".into()
    };
    let numeric_sql = |packed| {
        sql(
            &template,
            &format!(
                "{coordinate_fields},{}",
                numeric::fields_mode(query.plan.selection.filters.status.is_some(), packed)
            ),
            "LEFT JOIN statistics_operations_request r USING(row_key) LEFT JOIN statistics_operations_usage u USING(row_key)",
            "",
            &coordinate_group,
        )
    };
    for row in
        load_aggregate::<C, NumericRow>(conn, numeric_sql(true), numeric_sql(false), &scope).await?
    {
        let value = row.values.totals()?;
        let mut total = StatisticsOperationsTotals::empty(view);
        total.totals.requests = value.requests;
        total.totals.component_count = value.component_count;
        total.totals.tokens = value.tokens;
        if view == OperationsView::Request {
            total.quality.requests = value.requests;
            total.quality.output_rate = value.output_rate;
        }
        total.invalid_timing_count = value.invalid_timing_count;
        total.upstream_429_count = value.upstream_429_count;
        total.upstream_availability_failure_count = value.upstream_availability_failure_count;
        result.insert(row.coordinates.key()?, total);
    }
    let quantity_sql = |packed| {
        sql(
            &template,
            &format!("{coordinate_fields},{}", quantity::fields_mode(packed)),
            "JOIN statistics_operations_quantity v USING(row_key)",
            "",
            &format!(
                "{coordinate_group},{}",
                quantity::KEYS.map(|k| format!("v.{k}")).join(",")
            ),
        )
    };
    for row in
        load_aggregate::<C, QuantityRow>(conn, quantity_sql(true), quantity_sql(false), &scope)
            .await?
    {
        row.values.apply(
            result
                .entry(row.coordinates.key()?)
                .or_insert_with(|| StatisticsOperationsTotals::empty(view)),
        )?;
    }
    let money_sql = |packed| {
        sql(
            &template,
            &format!(
                "{coordinate_fields},m.metric,m.currency_code,{}",
                money::fields_mode(packed)
            ),
            "JOIN statistics_operations_money m USING(row_key)",
            "",
            &format!("{coordinate_group},m.metric,m.currency_code"),
        )
    };
    for row in
        load_aggregate::<C, MoneyRow>(conn, money_sql(true), money_sql(false), &scope).await?
    {
        row.values.apply(
            result
                .entry(row.coordinates.key()?)
                .or_insert_with(|| StatisticsOperationsTotals::empty(view)),
        )?;
    }
    if view == OperationsView::Request && include_quality {
        let extra = if query.plan.selection.filters.status.is_some() {
            ""
        } else {
            "AND k.status='SUCCESS'"
        };
        let hist_sql = |packed| {
            sql(
                &template,
                &format!(
                    "{coordinate_fields},h.metric,h.bucket_id,{}",
                    super::decode::count_fields_mode("h", &["sample_count"], packed)
                ),
                "JOIN statistics_operations_histogram h USING(row_key)",
                extra,
                &format!("{coordinate_group},h.metric,h.bucket_id"),
            )
        };
        let mut histograms = BTreeMap::<(CellKey, String), BTreeMap<u16, u64>>::new();
        for row in
            load_aggregate::<C, HistogramRow>(conn, hist_sql(true), hist_sql(false), &scope).await?
        {
            let key = (row.coordinates.key()?, row.values.metric.clone());
            let (bucket, count) = row.values.value()?;
            histograms.entry(key).or_default().insert(bucket, count);
        }
        let quality_sql = |packed| {
            sql(
                &template,
                &format!(
                    "{coordinate_fields},q.metric,{}",
                    quality::fields_mode(packed)
                ),
                "JOIN statistics_operations_quality q USING(row_key)",
                extra,
                &format!("{coordinate_group},q.metric"),
            )
        };
        for row in
            load_aggregate::<C, QualityRow>(conn, quality_sql(true), quality_sql(false), &scope)
                .await?
        {
            let histogram = histograms
                .remove(&(row.coordinates.key()?, row.values.metric.clone()))
                .unwrap_or_default();
            row.values.apply(
                histogram,
                result
                    .entry(row.coordinates.key()?)
                    .or_insert_with(|| StatisticsOperationsTotals::empty(view)),
            )?;
        }
        if !histograms.is_empty() {
            return Err(integrity("histogram without quality moments"));
        }
    }
    Ok(result)
}

/// PostgreSQL request rows use the same scope for global and model totals.
/// GROUPING SETS keeps the returned shape bounded to trend buckets plus the
/// selected model heads while reading quality and histogram rows only once.
pub(super) async fn complete_request_quality<C>(
    conn: &mut C,
    query: &StatisticsOperationsQuery,
    groups: &[OperationsGroup],
) -> Result<Cells, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend> + FromSql<Text, C::Backend>,
    QualityRow: FromSqlRow<Untyped, C::Backend>,
    HistogramRow: FromSqlRow<Untyped, C::Backend>,
{
    if query.plan.selection.view != OperationsView::Request {
        return Err(integrity("combined quality requires request scope"));
    }
    let segments = Segments::query(query);
    let mut result = Cells::new();
    if segments.is_empty() {
        return Ok(result);
    }
    let (template, scope) = segments.sql(query.plan.selection, false)?;
    let expressions = grouping::expressions(query.plan.selection);
    let membership = grouping::predicate(query.plan.selection, groups)?;
    let template = template.replace(
        "GROUP BY {group}",
        &format!(
            "GROUP BY GROUPING SETS ((s.period,s.bucket,{{group}}),(s.period,{},{},{{group}})) HAVING GROUPING(s.bucket)=0 OR ({membership})",
            expressions.kind, expressions.id,
        ),
    );
    let coordinates = format!(
        "s.period,CASE WHEN GROUPING(s.bucket)=0 THEN s.bucket ELSE CAST(-1 AS BIGINT) END AS bucket,CASE WHEN GROUPING(s.bucket)=0 THEN 'TOTAL' ELSE {} END AS result_group_kind,CASE WHEN GROUPING(s.bucket)=0 THEN CAST(0 AS BIGINT) ELSE {} END AS result_group_id",
        expressions.kind, expressions.id,
    );
    let extra = if query.plan.selection.filters.status.is_some() {
        ""
    } else {
        "AND k.status='SUCCESS'"
    };
    let histogram_sql = |packed| {
        sql(
            &template,
            &format!(
                "{coordinates},h.metric,h.bucket_id,{}",
                super::decode::count_fields_mode("h", &["sample_count"], packed),
            ),
            "JOIN statistics_operations_histogram h USING(row_key)",
            extra,
            "h.metric,h.bucket_id",
        )
    };
    let mut histograms = BTreeMap::<(CellKey, String), BTreeMap<u16, u64>>::new();
    for row in
        load_aggregate::<C, HistogramRow>(conn, histogram_sql(true), histogram_sql(false), &scope)
            .await?
    {
        let key = (row.coordinates.key()?, row.values.metric.clone());
        let (bucket, count) = row.values.value()?;
        histograms.entry(key).or_default().insert(bucket, count);
    }
    let quality_sql = |packed| {
        sql(
            &template,
            &format!("{coordinates},q.metric,{}", quality::fields_mode(packed)),
            "JOIN statistics_operations_quality q USING(row_key)",
            extra,
            "q.metric",
        )
    };
    for row in
        load_aggregate::<C, QualityRow>(conn, quality_sql(true), quality_sql(false), &scope).await?
    {
        let coordinate = row.coordinates.key()?;
        let histogram = histograms
            .remove(&(coordinate, row.values.metric.clone()))
            .unwrap_or_default();
        row.values.apply(
            histogram,
            result
                .entry(coordinate)
                .or_insert_with(|| StatisticsOperationsTotals::empty(OperationsView::Request)),
        )?;
    }
    if !histograms.is_empty() {
        return Err(integrity("histogram without quality moments"));
    }
    Ok(result)
}
