//! Preserved management interfaces backed only by retained facts.
use super::{FactReadPlan, FactSnapshot, PersistenceError, StatisticsFacts, integrity};
use crate::{
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
    source27_query_v2::{ProviderRuntimeV2, RequestStatV2},
    source28_statistics::StatisticsRepository,
};
use cyder_domain::{
    statistics::{StatisticsRange, operations::*},
    usage::v2::{UsageFactCompleteness, UsageFactFinality, UsageQuantityKey, UsageQuantityValue},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable},
};
use diesel_async::AsyncConnection;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct FactManagementOverview {
    #[diesel(sql_type=BigInt)]
    pub provider_count: i64,
    #[diesel(sql_type=BigInt)]
    pub enabled_provider_count: i64,
    #[diesel(sql_type=BigInt)]
    pub model_count: i64,
    #[diesel(sql_type=BigInt)]
    pub enabled_model_count: i64,
    #[diesel(sql_type=BigInt)]
    pub provider_credential_count: i64,
    #[diesel(sql_type=BigInt)]
    pub enabled_provider_credential_count: i64,
    #[diesel(sql_type=BigInt)]
    pub user_count: i64,
    #[diesel(sql_type=BigInt)]
    pub enabled_user_count: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactDashboard {
    pub overview: FactManagementOverview,
    pub today: RequestStatV2,
    pub provider_runtime: Vec<ProviderRuntimeV2>,
}
#[derive(QueryableByName)]
struct Counts {
    #[diesel(sql_type=BigInt)]
    request_count: i64,
    #[diesel(sql_type=BigInt)]
    success_count: i64,
    #[diesel(sql_type=BigInt)]
    error_count: i64,
    #[diesel(sql_type=BigInt)]
    cancelled_count: i64,
}
impl From<Counts> for RequestStatV2 {
    fn from(v: Counts) -> Self {
        Self {
            request_count: v.request_count,
            success_count: v.success_count,
            error_count: v.error_count,
            cancelled_count: v.cancelled_count,
        }
    }
}
#[derive(QueryableByName)]
struct Provider {
    #[diesel(sql_type=BigInt)]
    provider_id: i64,
    #[diesel(embed)]
    counts: Counts,
    #[diesel(sql_type=Nullable<BigInt>)]
    last_request_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    last_error_at: Option<i64>,
}
impl From<Provider> for ProviderRuntimeV2 {
    fn from(v: Provider) -> Self {
        Self {
            provider_id: v.provider_id,
            request_count: v.counts.request_count,
            success_count: v.counts.success_count,
            error_count: v.counts.error_count,
            cancelled_count: v.counts.cancelled_count,
            last_request_at: v.last_request_at,
            last_error_at: v.last_error_at,
        }
    }
}
const OVERVIEW: &str = "SELECT (SELECT COUNT(*) FROM provider WHERE deleted_at IS NULL) AS provider_count,(SELECT COUNT(*) FROM provider p JOIN provider_version v ON v.id=p.current_version_id WHERE p.deleted_at IS NULL AND v.is_enabled=TRUE) AS enabled_provider_count,(SELECT COUNT(*) FROM model WHERE deleted_at IS NULL) AS model_count,(SELECT COUNT(*) FROM model m JOIN model_version v ON v.id=m.current_version_id WHERE m.deleted_at IS NULL AND v.is_enabled=TRUE) AS enabled_model_count,(SELECT COUNT(*) FROM provider_credential WHERE deleted_at IS NULL) AS provider_credential_count,(SELECT COUNT(*) FROM provider_credential WHERE deleted_at IS NULL AND is_enabled=TRUE) AS enabled_provider_credential_count,(SELECT COUNT(*) FROM users) AS user_count,(SELECT COUNT(*) FROM users WHERE is_enabled=TRUE) AS enabled_user_count";
const COUNTS: &str = "SELECT COUNT(*) AS request_count,COUNT(CASE WHEN status='SUCCESS' THEN 1 END) AS success_count,COUNT(CASE WHEN status='ERROR' THEN 1 END) AS error_count,COUNT(CASE WHEN status='CANCELLED' THEN 1 END) AS cancelled_count FROM request_record WHERE received_at >= $1 AND received_at < $2";
const PROVIDERS: &str = "SELECT c.provider_id,COUNT(DISTINCT r.record_id) AS request_count,COUNT(DISTINCT CASE WHEN r.status='SUCCESS' THEN r.record_id END) AS success_count,COUNT(DISTINCT CASE WHEN r.status='ERROR' THEN r.record_id END) AS error_count,COUNT(DISTINCT CASE WHEN r.status='CANCELLED' THEN r.record_id END) AS cancelled_count,MAX(r.received_at) AS last_request_at,MAX(CASE WHEN r.status='ERROR' THEN r.received_at END) AS last_error_at FROM request_record r JOIN request_execution_component c ON c.request_record_id=r.record_id AND c.component_role='PRIMARY' WHERE r.received_at >= $1 AND r.received_at < $2 GROUP BY c.provider_id ORDER BY c.provider_id";

pub fn validate_management_range(from: i64, to: i64) -> Result<(), PersistenceError> {
    if from < 0 || to < from {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid management fact range".into(),
        )));
    }
    Ok(())
}
pub fn validate_management_usage_range(from: i64, to: i64) -> Result<(), PersistenceError> {
    validate_management_range(from, to)?;
    if from == to
        || (from > 0
            && to - from > cyder_domain::statistics::MAX_STATISTICS_RANGE_DAYS * 86_400_000)
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid usage metric range".into(),
        )));
    }
    Ok(())
}
impl StatisticsRepository {
    pub async fn management_facts_overview(
        database: &DatabaseRuntime,
    ) -> Result<FactManagementOverview, PersistenceError> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result(
                            diesel::sql_query(OVERVIEW),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }
    pub async fn management_facts_dashboard(
        database: &DatabaseRuntime,
        from: i64,
        to: i64,
    ) -> Result<FactDashboard, PersistenceError> {
        validate_management_range(from, to)?;
        let budget = database.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
                    async_db_execute!(connection as conn, no_models, {
                        conn.transaction::<_, PersistenceError, _>(async move |conn| {
                            if postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(
                                        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            }
                            let overview = diesel_async::RunQueryDsl::get_result(
                                diesel::sql_query(OVERVIEW),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            crate::runtime::query_read::QueryReadScope::check_current(&budget)?;
                            crate::runtime::query_read::before_statement(conn).await?;
                            let today = diesel_async::RunQueryDsl::get_result::<Counts>(
                                diesel::sql_query(COUNTS)
                                    .bind::<BigInt, _>(from)
                                    .bind::<BigInt, _>(to),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?
                            .into();
                            crate::runtime::query_read::QueryReadScope::check_current(&budget)?;
                            crate::runtime::query_read::before_statement(conn).await?;
                            let provider_runtime = diesel_async::RunQueryDsl::load::<Provider>(
                                diesel::sql_query(PROVIDERS)
                                    .bind::<BigInt, _>(from)
                                    .bind::<BigInt, _>(to),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?
                            .into_iter()
                            .map(Into::into)
                            .collect();
                            Ok(FactDashboard {
                                overview,
                                today,
                                provider_runtime,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
    pub async fn management_facts_requests(
        database: &DatabaseRuntime,
        from: i64,
        to: i64,
    ) -> Result<RequestStatV2, PersistenceError> {
        validate_management_range(from, to)?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        Ok(diesel_async::RunQueryDsl::get_result::<Counts>(
                            diesel::sql_query(COUNTS)
                                .bind::<BigInt, _>(from)
                                .bind::<BigInt, _>(to),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?
                        .into())
                    })
                })
            })
            .await
    }
    pub async fn management_facts_providers(
        database: &DatabaseRuntime,
        from: i64,
        to: i64,
    ) -> Result<Vec<ProviderRuntimeV2>, PersistenceError> {
        validate_management_range(from, to)?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        Ok(diesel_async::RunQueryDsl::load::<Provider>(
                            diesel::sql_query(PROVIDERS)
                                .bind::<BigInt, _>(from)
                                .bind::<BigInt, _>(to),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?
                        .into_iter()
                        .map(Into::into)
                        .collect())
                    })
                })
            })
            .await
    }
}

/// Exact decimal text replaces a SQL integer SUM; count columns retain their
/// existing meaning, including quantities with non-chargeable roles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FactUsageMetric {
    pub measure: String,
    pub direction: String,
    pub modality: String,
    pub cache_kind: String,
    pub purpose: String,
    pub accounting_scope: String,
    pub known_quantity_sum: String,
    pub known_count: u64,
    pub unknown_count: u64,
    pub partial_fact_count: u64,
    pub non_final_fact_count: u64,
}
#[derive(Default)]
struct UsageTotal {
    sum: u128,
    known: u64,
    unknown: u64,
    partial: u64,
    non_final: u64,
}
fn add(target: &mut u64, value: u64) -> Result<(), PersistenceError> {
    *target = target
        .checked_add(value)
        .ok_or_else(|| integrity("legacy usage count overflow"))?;
    Ok(())
}
fn fold_usage(
    totals: &mut BTreeMap<UsageQuantityKey, UsageTotal>,
    source: FactSnapshot,
) -> Result<(), PersistenceError> {
    // Closed key enums contain at most 2*3*3*5*6*2=1080 combinations;
    // validate() reduces that set further. No identities enter this map.
    let mut seen = BTreeSet::new();
    for quantity in source
        .request
        .components()
        .iter()
        .flat_map(|c| &c.identity().quantities)
    {
        let total = totals.entry(quantity.key).or_default();
        match quantity.value {
            UsageQuantityValue::Known { quantity, .. } => {
                total.sum = total
                    .sum
                    .checked_add(u128::from(quantity))
                    .ok_or_else(|| integrity("legacy usage sum overflow"))?;
                add(&mut total.known, 1)?;
            }
            UsageQuantityValue::Unknown { .. } => add(&mut total.unknown, 1)?,
            UsageQuantityValue::NotApplicable => {}
        }
        if seen.insert(quantity.key) {
            add(
                &mut total.partial,
                u64::from(source.usage_completeness == Some(UsageFactCompleteness::Partial)),
            )?;
            add(
                &mut total.non_final,
                u64::from(source.usage_finality == Some(UsageFactFinality::NonFinal)),
            )?;
        }
    }
    Ok(())
}
fn wire(value: impl Serialize) -> Result<String, PersistenceError> {
    serde_json::to_value(value)
        .map_err(integrity)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| integrity("invalid legacy usage dimension"))
}
impl StatisticsRepository {
    pub async fn management_facts_usage(
        database: &DatabaseRuntime,
        from: i64,
        to: i64,
    ) -> Result<Vec<FactUsageMetric>, PersistenceError> {
        validate_management_usage_range(from, to)?;
        let selection = OperationsSelection {
            view: OperationsView::Request,
            grouping: OperationsGrouping::Physical,
            money_metric: OperationsMoneyMetric::Valuation,
            filters: OperationsFilters::default(),
        };
        // The preserved legacy endpoint explicitly supports an all-history
        // query from epoch zero; regular bounded range plans stay unchanged.
        let plan = if from == 0 {
            FactReadPlan::lifetime_until(selection, to)?
        } else {
            FactReadPlan::ranges(
                selection,
                vec![StatisticsRange {
                    start_ms: from,
                    end_ms: to,
                }],
            )?
        };
        let mut items = StatisticsFacts::fold(database, plan, BTreeMap::new(), fold_usage)
            .await?
            .into_iter()
            .map(|(key, v)| {
                Ok(FactUsageMetric {
                    measure: wire(key.measure)?,
                    direction: wire(key.direction)?,
                    modality: wire(key.modality)?,
                    cache_kind: wire(key.cache)?,
                    purpose: wire(key.purpose)?,
                    accounting_scope: wire(key.scope)?,
                    known_quantity_sum: v.sum.to_string(),
                    known_count: v.known,
                    unknown_count: v.unknown,
                    partial_fact_count: v.partial,
                    non_final_fact_count: v.non_final,
                })
            })
            .collect::<Result<Vec<_>, PersistenceError>>()?;
        items.sort_by(|a, b| {
            (
                &a.measure,
                &a.direction,
                &a.modality,
                &a.cache_kind,
                &a.purpose,
                &a.accounting_scope,
            )
                .cmp(&(
                    &b.measure,
                    &b.direction,
                    &b.modality,
                    &b.cache_kind,
                    &b.purpose,
                    &b.accounting_scope,
                ))
        });
        Ok(items)
    }
}
