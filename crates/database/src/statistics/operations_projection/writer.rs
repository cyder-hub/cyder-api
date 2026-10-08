//! These functions run inside the existing marker transaction. Only REQUEST
//! owns participation/quality; USD refreshes replace only MONEY contributions.

use super::{OperationsProjectionSource, PersistenceError, integrity, numeric, storage};
use cyder_domain::statistics::{operations::*, quality::QualityMetric};
use diesel::{
    backend::DieselReserveSpecialization,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Nullable, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};

pub(in crate::statistics) async fn write_request<C>(
    conn: &mut C,
    source: &OperationsProjectionSource,
    now: i64,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Option<i64>: ToSql<Nullable<BigInt>, C::Backend>,
    Option<String>: ToSql<Nullable<Text>, C::Backend>,
{
    for row in storage::rows(source)? {
        let key = numeric::write_key(conn, &row, now).await?;
        numeric::apply(
            conn,
            "statistics_operations_request",
            &[("row_key", key.clone())],
            &storage::REQUEST_COUNTS,
            &["output_rate_tokens", "output_rate_interval_ms"],
            &storage::request_values(&row, source.invalid_timing)?,
            false,
        )
        .await?;
        if row.key.text[0] == "REQUEST" {
            for (metric, value) in [
                ("TOTAL_DURATION", &row.cell.request.quality.total_duration),
                ("FIRST_RESPONSE", &row.cell.request.quality.first_response),
                ("TTFT", &row.cell.request.quality.ttft),
            ] {
                quality(conn, &key, metric, value).await?;
            }
        }
    }
    Ok(())
}

async fn quality<C>(
    conn: &mut C,
    key: &str,
    metric: &str,
    value: &QualityMetric,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Option<i64>: ToSql<Nullable<BigInt>, C::Backend>,
{
    let snapshot = value.histogram.snapshot();
    let counts = storage::counts([
        snapshot.count,
        value.missing_samples,
        value.not_applicable_samples,
    ])?;
    if counts.iter().all(|v| *v == 0) {
        return Ok(());
    }
    let count_names = ["sample_count", "missing_count", "na_count"];
    let columns = numeric::columns(&count_names, &["sum_ms"]);
    let updates = count_names
        .iter()
        .map(|c| format!("{c}=statistics_operations_quality.{c}+EXCLUDED.{c}"))
        .chain(super::super::wide::update_columns(
            "statistics_operations_quality",
            "sum_ms",
            false,
        ))
        .collect::<Vec<_>>()
        .join(",");
    let extrema = ["min_ms","max_ms"].into_iter().map(|c| {
        let comparison = if c=="min_ms" {"<"} else {">"};
        format!("{c}=CASE WHEN statistics_operations_quality.{c} IS NULL THEN EXCLUDED.{c} WHEN EXCLUDED.{c} IS NULL THEN statistics_operations_quality.{c} WHEN EXCLUDED.{c}{comparison}statistics_operations_quality.{c} THEN EXCLUDED.{c} ELSE statistics_operations_quality.{c} END")
    }).collect::<Vec<_>>().join(",");
    let slots = (3..=15)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "INSERT INTO statistics_operations_quality(row_key,metric,definition_version,histogram_version,{},min_ms,max_ms) VALUES($1,$2,1,1,{slots}) ON CONFLICT(row_key,metric) DO UPDATE SET {updates},{extrema}",
        columns.join(",")
    );
    let mut query = super::statement::Statement::<C::Backend>::new(sql)
        .bind::<Text, _>(key.to_owned())
        .bind::<Text, _>(metric.to_owned());
    for v in counts
        .into_iter()
        .chain(super::super::wide::limbs(snapshot.sum_ms))
    {
        query = query.bind::<BigInt, _>(v);
    }
    for v in [snapshot.min_ms, snapshot.max_ms] {
        query = query.bind::<Nullable<BigInt>, _>(
            v.map(i64::try_from)
                .transpose()
                .map_err(|_| integrity("quality extrema overflow"))?,
        );
    }
    query.execute(conn).await.map_err(PersistenceError::from)?;
    for (bucket, count) in &snapshot.buckets {
        super::statement::Statement::<C::Backend>::new("INSERT INTO statistics_operations_histogram(row_key,metric,bucket_id,sample_count) VALUES($1,$2,$3,$4) ON CONFLICT(row_key,metric,bucket_id) DO UPDATE SET sample_count=statistics_operations_histogram.sample_count+EXCLUDED.sample_count".into())
            .bind::<Text,_>(key.to_owned()).bind::<Text,_>(metric.to_owned()).bind::<BigInt,_>(i64::from(*bucket))
            .bind::<BigInt,_>(i64::try_from(*count).map_err(|_|integrity("histogram count overflow"))?).execute(conn).await.map_err(PersistenceError::from)?;
    }
    Ok(())
}

pub(in crate::statistics) async fn write_usage<C>(
    conn: &mut C,
    source: &OperationsProjectionSource,
    now: i64,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Option<String>: ToSql<Nullable<Text>, C::Backend>,
{
    for row in storage::rows(source)? {
        let key = numeric::write_key(conn, &row, now).await?;
        numeric::apply(
            conn,
            "statistics_operations_usage",
            &[("row_key", key.clone())],
            &storage::USAGE_COUNTS,
            &storage::USAGE_WIDE,
            &storage::usage_values(&row)?,
            false,
        )
        .await?;
        for (quantity, value) in &row.cell.usage.usage.quantities {
            let mut keys = vec![("row_key", key.clone())];
            for (name, v) in [
                ("measure", serde_json::to_value(quantity.measure)),
                ("direction", serde_json::to_value(quantity.direction)),
                ("modality", serde_json::to_value(quantity.modality)),
                ("cache_kind", serde_json::to_value(quantity.cache)),
                ("purpose", serde_json::to_value(quantity.purpose)),
                ("observation_scope", serde_json::to_value(quantity.scope)),
            ] {
                keys.push((
                    name,
                    v.map_err(integrity)?
                        .as_str()
                        .ok_or_else(|| integrity("quantity enum"))?
                        .to_owned(),
                ));
            }
            let mut values = storage::counts([value.known_samples, value.unknown_samples])?;
            values.extend(super::super::wide::limbs(value.known_sum));
            numeric::apply(
                conn,
                "statistics_operations_quantity",
                &keys,
                &["known_count", "unknown_count"],
                &["quantity_sum"],
                &values,
                false,
            )
            .await?;
        }
    }
    Ok(())
}

pub(super) const MONEY_COUNTS: [&str; 25] = [
    "known_source_count",
    "known_usd_count",
    "unknown_amount_count",
    "excluded_count",
    "affected_request_count",
    "affected_component_count",
    "wallet_known_count",
    "wallet_unknown_count",
    "wallet_pending_count",
    "wallet_partial_count",
    "wallet_excluded_count",
    "request_unpriced",
    "request_unknown_usage",
    "request_missing_fx",
    "request_pending_settlement",
    "request_uncertain_settlement",
    "request_pending_projection",
    "request_unclassified_policy",
    "component_unpriced",
    "component_unknown_usage",
    "component_missing_fx",
    "component_pending_settlement",
    "component_uncertain_settlement",
    "component_pending_projection",
    "component_unclassified_policy",
];

fn gaps(g: OperationsGapCounts) -> [u64; 7] {
    [
        g.unpriced,
        g.unknown_usage,
        g.missing_fx,
        g.pending_settlement,
        g.uncertain_settlement,
        g.pending_projection,
        g.unclassified_policy,
    ]
}

pub(in crate::statistics) async fn write_money<C>(
    conn: &mut C,
    source: &OperationsProjectionSource,
    now: i64,
    subtract: bool,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Option<String>: ToSql<Nullable<Text>, C::Backend>,
{
    for row in storage::rows(source)? {
        let key = numeric::write_key(conn, &row, now).await?;
        let money = &row.cell.money;
        let mut metrics = vec![
            ("VALUATION", &money.valuation, None),
            ("COST", &money.cost, None),
        ];
        if let (Some(usd), Some(wallet)) = (&money.wallet_usd, &money.wallet) {
            metrics.push(("WALLET_DEBIT", usd, Some(wallet)));
        }
        for (metric, total, wallet) in metrics {
            let mut values = storage::counts([
                total.known_source_components,
                total.known_usd_components,
                total.unknown_amount_components,
                total.excluded_components,
                total.affected_requests,
                total.affected_components,
                wallet.map_or(0, |w| w.currencies.values().map(|v| v.known_requests).sum()),
                wallet.map_or(0, |w| w.unknown_requests),
                wallet.map_or(0, |w| w.pending_requests),
                wallet.map_or(0, |w| {
                    w.currencies.values().map(|v| v.partial_requests).sum()
                }),
                wallet.map_or(0, |w| w.excluded_requests),
            ])?;
            values.extend(storage::counts(gaps(total.request_gaps))?);
            values.extend(storage::counts(gaps(total.component_gaps))?);
            values.extend(super::super::wide::limbs(0));
            values.extend(super::super::wide::limbs(
                u128::try_from(total.known_usd_picos).map_err(|_| integrity("negative USD"))?,
            ));
            numeric::apply(
                conn,
                "statistics_operations_money",
                &[
                    ("row_key", key.clone()),
                    ("metric", metric.into()),
                    ("currency_code", String::new()),
                ],
                &MONEY_COUNTS,
                &["source_picos", "usd_picos"],
                &values,
                subtract,
            )
            .await?;
            // Currency rows own original amounts; common coverage is stored once.
            let amounts = if let Some(wallet) = wallet {
                wallet
                    .currencies
                    .iter()
                    .map(|(c, v)| (c.clone(), v.known_debit_picos))
                    .collect()
            } else {
                total.source_picos.clone()
            };
            for (currency, amount) in amounts {
                let mut values = vec![0; MONEY_COUNTS.len()];
                values.extend(super::super::wide::limbs(
                    u128::try_from(amount).map_err(|_| integrity("negative source amount"))?,
                ));
                values.extend(super::super::wide::limbs(0));
                // A verified zero debit still needs its known currency row.
                if metric == "WALLET_DEBIT" {
                    let w = &wallet.expect("wallet metric").currencies[&currency];
                    values[6] = i64::try_from(w.known_requests).map_err(integrity)?;
                    values[9] = i64::try_from(w.partial_requests).map_err(integrity)?;
                }
                numeric::apply(
                    conn,
                    "statistics_operations_money",
                    &[
                        ("row_key", key.clone()),
                        ("metric", metric.into()),
                        ("currency_code", currency.as_str().to_owned()),
                    ],
                    &MONEY_COUNTS,
                    &["source_picos", "usd_picos"],
                    &values,
                    subtract,
                )
                .await?;
            }
        }
    }
    Ok(())
}
