//! User-PK wallet reads. Each page uses two bounded queries in one snapshot;
//! rule and cycle metadata are joined directly, never loaded once per row.
use super::*;
use crate::{
    credit_account::v2::{TransactionRowV2, WalletRowV2},
    credit_replenishment::v2::{
        PlanSnapshotV2,
        rows::{PLAN_SELECT, PlanRowV2},
    },
    runtime::RuntimeConnection,
};
use chrono::{TimeZone, Utc};
use cyder_domain::credit::{cycle_containing, next_cycle, v2::*};
#[cfg(any(test, feature = "test-support"))]
use std::sync::Arc;

pub struct UserSelfCreditRepository;
mod changes;
pub use changes::{UserSelfCreditChange, UserSelfCreditChangesPage};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSelfCreditSummary {
    pub currency: AccountCurrency,
    pub balance_picos: i64,
    pub plan: Option<PlanSnapshotV2>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserSelfCreditPosition {
    pub created_at: i64,
    pub id: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserSelfCreditCyclePosition {
    pub executed_at: i64,
    pub id: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSelfCreditCycle {
    pub local_cycle_key: String,
    pub timezone: String,
    pub starts_at: i64,
    pub ends_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSelfCreditTransaction {
    pub id: i64,
    pub kind: CreditTransactionKind,
    pub amount_picos: i64,
    pub created_at: i64,
    pub request_id: Option<String>,
    pub cycle: Option<UserSelfCreditCycle>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSelfCreditPage {
    pub currency: AccountCurrency,
    pub items: Vec<UserSelfCreditTransaction>,
    pub next: Option<UserSelfCreditPosition>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSelfCreditCycleEntry {
    pub id: i64,
    pub plan_version_id: i64,
    pub balance_before_picos: i64,
    pub cycle: UserSelfCreditCycle,
    pub amount_picos: i64,
    pub execution_reason: CreditCycleReasonV2,
    pub executed_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSelfCreditCyclesPage {
    pub currency: AccountCurrency,
    pub items: Vec<UserSelfCreditCycleEntry>,
    pub next: Option<UserSelfCreditCyclePosition>,
}
#[derive(QueryableByName)]
struct TransactionReadRow {
    #[diesel(embed)]
    transaction: TransactionRowV2,
    #[diesel(sql_type=Nullable<Text>)]
    request_id: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    local_cycle_key: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    timezone: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    executed_at: Option<i64>,
}
#[derive(QueryableByName)]
struct CycleReadRow {
    #[diesel(embed)]
    transaction: TransactionRowV2,
    #[diesel(sql_type=BigInt)]
    cycle_id: i64,
    #[diesel(sql_type=BigInt)]
    plan_version_id: i64,
    #[diesel(sql_type=Text)]
    local_cycle_key: String,
    #[diesel(sql_type=BigInt)]
    balance_before_picos: i64,
    #[diesel(sql_type=Text)]
    execution_reason: String,
    #[diesel(sql_type=BigInt)]
    executed_at: i64,
    #[diesel(sql_type=Text)]
    mode: String,
    #[diesel(sql_type=BigInt)]
    rule_amount_picos: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    cap_amount_picos: Option<i64>,
    #[diesel(sql_type=Text)]
    interval_kind: String,
    #[diesel(sql_type=Text)]
    timezone: String,
    #[diesel(sql_type=BigInt)]
    version_created_at: i64,
}
fn integrity() -> PersistenceError {
    PersistenceError::InternalServerError(Some("invalid User credit projection".into()))
}
const WALLET: &str = "SELECT a.user_id,a.currency_code,a.available_amount_picos,a.consumed_amount_picos,a.unknown_exposure_count,a.revision,a.updated_at FROM users u JOIN credit_account a ON a.user_id=u.id WHERE u.id=$1";
fn cycle_view(
    key: String,
    timezone: String,
    executed_at: i64,
) -> Result<UserSelfCreditCycle, PersistenceError> {
    let parsed: CreditCycleKeyV2 = key.parse().map_err(|_| integrity())?;
    let tz = timezone.parse().map_err(|_| integrity())?;
    let instant = Utc
        .timestamp_millis_opt(executed_at)
        .single()
        .ok_or_else(integrity)?;
    let start = cycle_containing(parsed.interval(), tz, instant).map_err(|_| integrity())?;
    let end = next_cycle(&start).map_err(|_| integrity())?;
    if start.local_cycle_key != key {
        return Err(integrity());
    }
    Ok(UserSelfCreditCycle {
        local_cycle_key: key,
        timezone,
        starts_at: start.scheduled_at_ms,
        ends_at: end.scheduled_at_ms,
    })
}
fn validate_page(
    user_id: i64,
    snapshot_at: i64,
    after: Option<(i64, i64)>,
    limit: i64,
) -> Result<(), PersistenceError> {
    if user_id <= 0
        || snapshot_at < 0
        || !(1..=100).contains(&limit)
        || after.is_some_and(|(time, id)| id <= 0 || time < 0 || time > snapshot_at)
    {
        return Err(PersistenceError::ParamInvalid(None));
    }
    Ok(())
}
#[derive(Default)]
struct ReadHook {
    #[cfg(any(test, feature = "test-support"))]
    barrier: Option<UserSelfCreditReadBarrier>,
}

impl ReadHook {
    async fn after_first_read(&self) {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(barrier) = &self.barrier {
            barrier.entered.notify_one();
            barrier.release.notified().await;
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Default)]
pub struct UserSelfCreditReadBarrier {
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

#[cfg(any(test, feature = "test-support"))]
impl UserSelfCreditReadBarrier {
    pub async fn entered(&self) {
        self.entered.notified().await;
    }
    pub fn release(&self) {
        self.release.notify_one();
    }
}

impl UserSelfCreditRepository {
    pub async fn summary(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<UserSelfCreditSummary, PersistenceError> {
        Self::summary_inner(database, user_id, ReadHook::default()).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn summary_with_barrier_for_test(
        database: &DatabaseRuntime,
        user_id: i64,
        barrier: UserSelfCreditReadBarrier,
    ) -> Result<UserSelfCreditSummary, PersistenceError> {
        Self::summary_inner(
            database,
            user_id,
            ReadHook {
                barrier: Some(barrier),
            },
        )
        .await
    }
    async fn summary_inner(
        database: &DatabaseRuntime,
        user_id: i64,
        hook: ReadHook,
    ) -> Result<UserSelfCreditSummary, PersistenceError> {
        if user_id <= 0 {
            return Err(PersistenceError::ParamInvalid(None));
        }
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction::<_, PersistenceError, _>(async move |conn| {
                            if postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(
                                        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                    ),
                                    &mut *conn,
                                )
                                .await?;
                            }
                            let wallet = diesel_async::RunQueryDsl::get_result::<WalletRowV2>(
                                diesel::sql_query(WALLET).bind::<BigInt, _>(user_id),
                                &mut *conn,
                            )
                            .await
                            .optional()?
                            .ok_or(PersistenceError::NotFound(None))?
                            .decode()
                            .map_err(|_| integrity())?;
                            hook.after_first_read().await;
                            crate::runtime::query_read::before_statement(conn).await?;
                            // LEFT JOIN makes a broken current-version reference fail closed.
                            let plan = diesel_async::RunQueryDsl::get_result::<PlanRowV2>(
                                diesel::sql_query(PLAN_SELECT.replace(
                                    " JOIN credit_replenishment_plan_version",
                                    " LEFT JOIN credit_replenishment_plan_version",
                                ))
                                .bind::<BigInt, _>(user_id),
                                &mut *conn,
                            )
                            .await
                            .optional()?
                            .map(|row| row.decode().map_err(|_| integrity()))
                            .transpose()?;
                            Ok(UserSelfCreditSummary {
                                currency: wallet.currency(),
                                balance_picos: wallet.amounts().available(),
                                plan,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
    /// Cursors contain only position; ownership is always the session User.
    pub async fn transactions(
        database: &DatabaseRuntime,
        user_id: i64,
        snapshot_at: i64,
        after: Option<UserSelfCreditPosition>,
        limit: i64,
    ) -> Result<UserSelfCreditPage, PersistenceError> {
        validate_page(
            user_id,
            snapshot_at,
            after.map(|p| (p.created_at, p.id)),
            limit,
        )?;
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            let postgres=matches!(&*connection,RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,{
                use diesel_async::AsyncConnection;
                conn.transaction::<_,PersistenceError,_>(async move|conn|{
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let wallet=diesel_async::RunQueryDsl::get_result::<WalletRowV2>(diesel::sql_query(WALLET).bind::<BigInt,_>(user_id),&mut *conn).await.optional()?.ok_or(PersistenceError::NotFound(None))?.decode().map_err(|_|integrity())?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let mut rows=diesel_async::RunQueryDsl::load::<TransactionReadRow>(diesel::sql_query(
                        "SELECT t.id,t.user_id,t.kind,t.amount_picos,t.adjustment_operation_id,t.request_record_id,t.replenishment_cycle_id,t.created_at,r.request_id,c.local_cycle_key,v.timezone,c.executed_at
                         FROM credit_transaction t
                         LEFT JOIN request_record r ON r.record_id=t.request_record_id AND r.user_id=t.user_id
                           AND EXISTS(SELECT 1 FROM api_key k WHERE k.id=r.api_key_id AND k.user_id=t.user_id)
                         LEFT JOIN credit_replenishment_cycle c ON c.id=t.replenishment_cycle_id AND c.user_id=t.user_id
                         LEFT JOIN credit_replenishment_plan_version v ON v.id=c.plan_version_id AND v.user_id=t.user_id
                         WHERE t.user_id=$1 AND t.created_at<=$2
                           AND ($3 IS NULL OR t.created_at<$3 OR (t.created_at=$3 AND t.id<$4))
                         ORDER BY t.created_at DESC,t.id DESC LIMIT $5")
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(snapshot_at).bind::<Nullable<BigInt>,_>(after.map(|p|p.created_at)).bind::<Nullable<BigInt>,_>(after.map(|p|p.id)).bind::<BigInt,_>(limit+1),&mut *conn).await?;
                    let more=rows.len()>limit as usize; rows.truncate(limit as usize);
                    let next=if more{rows.last().map(|r|UserSelfCreditPosition{created_at:r.transaction.created_at,id:r.transaction.id})}else{None};
                    let items=rows.into_iter().map(|r|{
                        let transaction=r.transaction.decode().map_err(|_|integrity())?;
                        let entry=transaction.entry();
                        if entry.user_id()!=user_id{return Err(integrity());}
                        let cycle=match(r.local_cycle_key,r.timezone,r.executed_at){
                            (Some(key),Some(tz),Some(at)) if matches!(entry.source(),CreditSourceV2::Cycle(_))=>Some(cycle_view(key,tz,at)?),
                            (None,None,None) if !matches!(entry.source(),CreditSourceV2::Cycle(_))=>None,
                            _=>return Err(integrity())
                        };
                        Ok(UserSelfCreditTransaction{id:transaction.id(),kind:entry.kind(),amount_picos:entry.amount_picos(),created_at:entry.created_at(),request_id:r.request_id,cycle})
                    }).collect::<Result<Vec<_>,PersistenceError>>()?;
                    Ok(UserSelfCreditPage{currency:wallet.currency(),items,next})
                }).await
            })
        })).await
    }
    /// Independent (executed_at,id) cursor; never shares ledger positions.
    pub async fn cycles(
        database: &DatabaseRuntime,
        user_id: i64,
        snapshot_at: i64,
        after: Option<UserSelfCreditCyclePosition>,
        limit: i64,
    ) -> Result<UserSelfCreditCyclesPage, PersistenceError> {
        validate_page(
            user_id,
            snapshot_at,
            after.map(|p| (p.executed_at, p.id)),
            limit,
        )?;
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            let postgres=matches!(&*connection,RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,{
                use diesel_async::AsyncConnection;
                conn.transaction::<_,PersistenceError,_>(async move|conn|{
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let wallet=diesel_async::RunQueryDsl::get_result::<WalletRowV2>(diesel::sql_query(WALLET).bind::<BigInt,_>(user_id),&mut *conn).await.optional()?.ok_or(PersistenceError::NotFound(None))?.decode().map_err(|_|integrity())?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let mut rows=diesel_async::RunQueryDsl::load::<CycleReadRow>(diesel::sql_query(
                        "SELECT t.id,t.user_id,t.kind,t.amount_picos,t.adjustment_operation_id,t.request_record_id,t.replenishment_cycle_id,t.created_at,c.id AS cycle_id,c.plan_version_id,c.local_cycle_key,c.balance_before_picos,c.execution_reason,c.executed_at,v.mode,v.amount_picos AS rule_amount_picos,v.cap_amount_picos,v.interval_kind,v.timezone,v.created_at AS version_created_at
                         FROM credit_replenishment_cycle c
                         LEFT JOIN credit_replenishment_plan_version v ON v.id=c.plan_version_id AND v.user_id=c.user_id
                         LEFT JOIN credit_transaction t ON t.replenishment_cycle_id=c.id AND t.user_id=c.user_id
                         WHERE c.user_id=$1 AND c.executed_at<=$2
                           AND ($3 IS NULL OR c.executed_at<$3 OR(c.executed_at=$3 AND c.id<$4))
                         ORDER BY c.executed_at DESC,c.id DESC LIMIT $5")
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(snapshot_at).bind::<Nullable<BigInt>,_>(after.map(|p|p.executed_at)).bind::<Nullable<BigInt>,_>(after.map(|p|p.id)).bind::<BigInt,_>(limit+1),&mut *conn).await?;
                    let more=rows.len()>limit as usize;rows.truncate(limit as usize);
                    let next=if more{rows.last().map(|r|UserSelfCreditCyclePosition{executed_at:r.executed_at,id:r.cycle_id})}else{None};
                    let items=rows.into_iter().map(|r|{
                        let mode=serde_json::from_value(serde_json::Value::String(r.mode)).map_err(|_|integrity())?;
                        let interval=serde_json::from_value(serde_json::Value::String(r.interval_kind)).map_err(|_|integrity())?;
                        let terms=CreditTermsV2::try_new(mode,r.rule_amount_picos,r.cap_amount_picos).map_err(|_|integrity())?;
                        let rules=CreditPlanRulesV2::new(terms,interval,r.timezone.parse().map_err(|_|integrity())?);
                        let version=CreditPlanVersionV2::try_new(r.plan_version_id,user_id,rules,r.version_created_at).map_err(|_|integrity())?;
                        let reason=match r.execution_reason.as_str(){"SCHEDULED"=>CreditCycleReasonV2::Scheduled,"PLAN_ENABLED"=>CreditCycleReasonV2::PlanEnabled,"USER_ENABLED"=>CreditCycleReasonV2::UserEnabled,_=>return Err(integrity())};
                        let fact=CreditCycleFactV2::from_storage(r.cycle_id,&version,r.local_cycle_key.parse().map_err(|_|integrity())?,r.balance_before_picos,reason,r.executed_at).map_err(|_|integrity())?;
                        let transaction=r.transaction.decode().map_err(|_|integrity())?;
                        let amount_picos=fact.posted_amount(&version,&transaction).map_err(|_|integrity())?;
                        Ok(UserSelfCreditCycleEntry{id:r.cycle_id,plan_version_id:r.plan_version_id,balance_before_picos:r.balance_before_picos,cycle:cycle_view(r.local_cycle_key,r.timezone,r.executed_at)?,amount_picos,execution_reason:reason,executed_at:r.executed_at})
                    }).collect::<Result<Vec<_>,PersistenceError>>()?;
                    Ok(UserSelfCreditCyclesPage{currency:wallet.currency(),items,next})
                }).await
            })
        })).await
    }
}
