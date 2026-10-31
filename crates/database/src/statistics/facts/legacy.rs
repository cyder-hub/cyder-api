//! Preserved management interfaces backed only by retained facts.
use super::PersistenceError;
use crate::{
    query_v2::{ProviderRuntimeV2, RequestStatV2},
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
    statistics::StatisticsRepository,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable},
};
use diesel_async::AsyncConnection;
use serde::Serialize;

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
const PROVIDERS: &str = "SELECT r.provider_id,COUNT(*) AS request_count,COUNT(CASE WHEN r.status='SUCCESS' THEN 1 END) AS success_count,COUNT(CASE WHEN r.status='ERROR' THEN 1 END) AS error_count,COUNT(CASE WHEN r.status='CANCELLED' THEN 1 END) AS cancelled_count,MAX(r.received_at) AS last_request_at,MAX(CASE WHEN r.status='ERROR' THEN r.received_at END) AS last_error_at FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.provider_id IS NOT NULL AND r.upstream_request_sent_after_ms IS NOT NULL AND r.received_at >= $1 AND r.received_at < $2 GROUP BY r.provider_id ORDER BY r.provider_id";

pub fn validate_management_range(from: i64, to: i64) -> Result<(), PersistenceError> {
    if from < 0 || to < from {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid management fact range".into(),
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
