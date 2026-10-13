//! Current configuration and authoritative gap checks on the same bounded
//! Background read path as fact/quality pages. No Secret payload is selected.
use super::{
    OperationsCostFact, OperationsEvidenceRepository, OperationsReadBudget, budget,
    source::cost_predicate,
};
use crate::{
    error::PersistenceError,
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute},
};
use cyder_domain::{
    operations::{CostGapKind, MAX_SAMPLE_REQUESTS, NotificationSettings},
    request_evidence::RequestRecordId,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use diesel_async::AsyncConnection;

#[derive(Debug, Clone)]
pub struct OperationsCostSnapshot {
    pub count: u64,
    pub oldest_ms: Option<i64>,
    pub samples: Vec<OperationsCostFact>,
}
#[derive(QueryableByName)]
struct SettingsRow {
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=Text)]
    payload: String,
}
#[derive(QueryableByName)]
struct CostRow {
    #[diesel(sql_type=BigInt)]
    count: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    oldest_ms: Option<i64>,
}
fn invalid() -> PersistenceError {
    PersistenceError::DatabaseFatal(Some("invalid operations scan source".into()))
}
// Each backend arm uses its own connection type; fixed SET is only run for PG.
macro_rules! timeout_statement {
    ($conn:ident,$budget:ident,$backend:ident) => {{
        let remaining = $budget.remaining_ms($backend)?;
        if $backend == DatabaseBackendKind::Postgres {
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query(format!("SET LOCAL statement_timeout={remaining}")),
                &mut *$conn,
            )
            .await?;
        }
    }};
}
impl OperationsEvidenceRepository {
    pub async fn settings_with_budget(
        database: &DatabaseRuntime,
        budget: OperationsReadBudget,
    ) -> Result<NotificationSettings, PersistenceError> {
        let backend = database.backend();
        let guard = budget::sql_guard(database);
        let remaining = budget.remaining_ms(backend)?;
        let mut caller = budget.caller_guard();
        let owner = budget.owner_guard();
        let read=database.run_db(DatabaseWorkload::Background,move |connection|Box::pin(async move {
            let _owner=owner;let lease=budget::prepare(connection,&budget).await?;let completed=budget.clone();
            let result=db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move |conn| {
                    if backend==DatabaseBackendKind::Postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    timeout_statement!(conn,budget,backend);
                    let row=diesel_async::RunQueryDsl::get_result::<SettingsRow>(diesel::sql_query(format!("SELECT revision,settings_payload AS payload FROM operations_notification_settings WHERE id=1 AND {guard}")),&mut *conn).await?;
                    let settings:NotificationSettings=serde_json::from_str(&row.payload).map_err(|_|invalid())?;
                    settings.validate().map_err(|_|invalid())?;
                    if settings.revision.get()!=row.revision {return Err(invalid());}
                    Ok(settings)
                }).await
            });
            budget::restore(connection,lease).await?;completed.check(backend)?;result
        }));
        let result = tokio::time::timeout(std::time::Duration::from_millis(remaining), read)
            .await
            .unwrap_or(Err(PersistenceError::OperationDeadlineExceeded {
                backend,
                workload: DatabaseWorkload::Background,
            }));
        if result.is_ok() {
            caller.disarm();
        }
        result
    }
    /// Rechecks the whole current unresolved category in one read snapshot.
    /// Only counters and three current identities leave the database.
    pub async fn cost_snapshot_with_budget(
        database: &DatabaseRuntime,
        category: CostGapKind,
        now_ms: i64,
        budget: OperationsReadBudget,
    ) -> Result<OperationsCostSnapshot, PersistenceError> {
        if now_ms < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid operations scan time".into(),
            )));
        }
        let predicate = cost_predicate(category)?;
        let backend = database.backend();
        let guard = budget::sql_guard(database);
        let remaining = budget.remaining_ms(backend)?;
        let mut caller = budget.caller_guard();
        let owner = budget.owner_guard();
        let read=database.run_db(DatabaseWorkload::Background,move |connection|Box::pin(async move {
            let _owner=owner;let lease=budget::prepare(connection,&budget).await?;let completed=budget.clone();
            let result=db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move |conn| {
                    if backend==DatabaseBackendKind::Postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    timeout_statement!(conn,budget,backend);
                    let summary=diesel_async::RunQueryDsl::get_result::<CostRow>(diesel::sql_query(format!("SELECT COUNT(*) AS count,MIN(r.persisted_at) AS oldest_ms FROM request_record r WHERE r.persisted_at<=$1 AND CASE WHEN {guard} THEN ({predicate}) ELSE FALSE END")).bind::<BigInt,_>(now_ms),&mut *conn).await?;
                    timeout_statement!(conn,budget,backend);
                    let samples=diesel_async::RunQueryDsl::load::<OperationsCostFact>(diesel::sql_query(format!("SELECT r.record_id,r.request_id,r.persisted_at AS observed_at_ms FROM request_record r WHERE r.persisted_at<=$1 AND CASE WHEN {guard} THEN ({predicate}) ELSE FALSE END ORDER BY r.record_id LIMIT {MAX_SAMPLE_REQUESTS}")).bind::<BigInt,_>(now_ms),&mut *conn).await?;
                    if summary.count<0 || summary.oldest_ms.is_some_and(|t|t<0||t>now_ms) || (summary.count==0)!=summary.oldest_ms.is_none() || samples.len()!=usize::try_from(summary.count).unwrap_or(usize::MAX).min(MAX_SAMPLE_REQUESTS) || samples.iter().any(|fact|fact.record_id<=0||fact.observed_at_ms<0||fact.observed_at_ms>now_ms||RequestRecordId::parse(fact.request_id.clone()).is_err()) {return Err(invalid());}
                    Ok(OperationsCostSnapshot{count:summary.count as u64,oldest_ms:summary.oldest_ms,samples})
                }).await
            });
            budget::restore(connection,lease).await?;completed.check(backend)?;result
        }));
        let result = tokio::time::timeout(std::time::Duration::from_millis(remaining), read)
            .await
            .unwrap_or(Err(PersistenceError::OperationDeadlineExceeded {
                backend,
                workload: DatabaseWorkload::Background,
            }));
        if result.is_ok() {
            caller.disarm();
        }
        result
    }
}
