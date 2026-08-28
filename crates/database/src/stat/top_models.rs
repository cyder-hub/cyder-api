use super::usage::start_of_today_timestamp_ms;
use super::*;

pub async fn get_dashboard_top_models(
    database: &DatabaseRuntime,
    limit: usize,
    timezone: Option<&str>,
) -> DbResult<Vec<DashboardTopModelItem>> {
    let start_of_today = start_of_today_timestamp_ms(timezone)?;
    load_dashboard_top_models_runtime(database, start_of_today, limit).await
}

async fn load_dashboard_top_models_runtime(
    database: &DatabaseRuntime,
    start_of_today: i64,
    limit: usize,
) -> DbResult<Vec<DashboardTopModelItem>> {
    let usage_select = usage_aggregate_select_sql("uf");
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let base_rows = match connection {
                    RuntimeConnection::Postgres(conn) => {
                        let base_query = sql_query(format!(
                            "SELECT
                                rr.provider_id AS provider_id,
                                COALESCE(p.provider_key, rr.provider_key) AS provider_key,
                                rr.model_id AS model_id,
                                COALESCE(m.model_name, rr.model_name) AS model_name,
                                COALESCE(m.real_model_name, rr.real_model_name) AS real_model_name,
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                {usage_select}
                             FROM request_record rr
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             LEFT JOIN provider p ON p.id = rr.provider_id
                             LEFT JOIN model m ON m.id = rr.model_id
                             WHERE rr.received_at >= $1
                               AND rr.upstream_request_sent_after_ms IS NOT NULL
                               AND rr.provider_id IS NOT NULL
                               AND rr.model_id IS NOT NULL
                             GROUP BY rr.provider_id, p.provider_key, rr.provider_key,
                                      rr.model_id, m.model_name, rr.model_name,
                                      m.real_model_name, rr.real_model_name
                             ORDER BY request_count DESC, rr.provider_id ASC, rr.model_id ASC"
                        ))
                        .bind::<BigInt, _>(start_of_today);
                        diesel_async::RunQueryDsl::load::<DashboardTopModelBaseRow>(
                            base_query,
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load dashboard top model rows: {}",
                                error
                            )))
                        })?
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        let base_query = sql_query(format!(
                            "SELECT
                                rr.provider_id AS provider_id,
                                COALESCE(p.provider_key, rr.provider_key) AS provider_key,
                                rr.model_id AS model_id,
                                COALESCE(m.model_name, rr.model_name) AS model_name,
                                COALESCE(m.real_model_name, rr.real_model_name) AS real_model_name,
                                CAST(COUNT(*) AS BIGINT) AS request_count,
                                {usage_select}
                             FROM request_record rr
                             LEFT JOIN usage_fact uf ON uf.request_record_id = rr.record_id
                             LEFT JOIN provider p ON p.id = rr.provider_id
                             LEFT JOIN model m ON m.id = rr.model_id
                             WHERE rr.received_at >= ?
                               AND rr.upstream_request_sent_after_ms IS NOT NULL
                               AND rr.provider_id IS NOT NULL
                               AND rr.model_id IS NOT NULL
                             GROUP BY rr.provider_id, p.provider_key, rr.provider_key,
                                      rr.model_id, m.model_name, rr.model_name,
                                      m.real_model_name, rr.real_model_name
                             ORDER BY request_count DESC, rr.provider_id ASC, rr.model_id ASC"
                        ))
                        .bind::<BigInt, _>(start_of_today);
                        diesel_async::RunQueryDsl::load::<DashboardTopModelBaseRow>(
                            base_query,
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load dashboard top model rows: {}",
                                error
                            )))
                        })?
                    }
                };
                let mut result = aggregate_dashboard_top_model_rows(base_rows)?;
                result.sort_by(|left, right| {
                    right
                        .request_count
                        .cmp(&left.request_count)
                        .then_with(|| left.provider_id.cmp(&right.provider_id))
                        .then_with(|| left.model_id.cmp(&right.model_id))
                });
                result.truncate(limit);
                Ok(result)
            })
        })
        .await
}

fn aggregate_dashboard_top_model_rows(
    rows: Vec<DashboardTopModelBaseRow>,
) -> DbResult<Vec<DashboardTopModelItem>> {
    let mut aggregated = BTreeMap::<(i64, i64), DashboardTopModelItem>::new();
    for row in rows {
        let key = (row.provider_id, row.model_id);
        match aggregated.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(DashboardTopModelItem {
                    provider_id: row.provider_id,
                    provider_key: row.provider_key.unwrap_or_default(),
                    model_id: row.model_id,
                    model_name: row.model_name.unwrap_or_default(),
                    real_model_name: row.real_model_name,
                    request_count: row.request_count,
                    usage: row.usage.try_into_domain()?,
                });
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let aggregate = entry.get_mut();
                aggregate.request_count += row.request_count;
                aggregate
                    .usage
                    .checked_add_assign(&row.usage.try_into_domain()?)?;
                if aggregate.provider_key.is_empty() {
                    aggregate.provider_key = row.provider_key.unwrap_or_default();
                }
                if aggregate.model_name.is_empty() {
                    aggregate.model_name = row.model_name.unwrap_or_default();
                }
                if aggregate.real_model_name.is_none() {
                    aggregate.real_model_name = row.real_model_name;
                }
            }
        }
    }
    Ok(aggregated.into_values().collect())
}
