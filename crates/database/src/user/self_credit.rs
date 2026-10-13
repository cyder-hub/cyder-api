//! Bounded reads of the current User wallet. No retired Key-account DTO or
//! adjustment reason enters these projections.

use super::*;
use crate::{
    credit::{_postgres_model, _sqlite_model},
    credit_replenishment::{CreditReplenishmentPlanSnapshot, decode_plan},
    runtime::RuntimeConnection,
};
use cyder_domain::credit::CreditLedgerEntry;
#[cfg(any(test, feature = "test-support"))]
use std::sync::Arc;

pub struct UserSelfCreditRepository;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSelfCreditSummary {
    pub currency: AccountCurrency,
    pub balance_picos: i64,
    pub plan: Option<CreditReplenishmentPlanSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserSelfCreditPosition {
    pub created_at: i64,
    pub id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSelfCreditCycle {
    pub local_cycle_key: String,
    pub scheduled_at: i64,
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

#[derive(QueryableByName)]
struct WalletReadRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    currency_code: String,
    #[diesel(sql_type = BigInt)]
    available_amount_picos: i64,
}

#[derive(QueryableByName)]
struct TransactionReadRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    kind: String,
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    // Source IDs validate the domain shape but are never public fields.
    #[diesel(sql_type = Nullable<Text>)]
    manager_operation_id: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    request_record_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    replenishment_cycle_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    request_id: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    local_cycle_key: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    scheduled_at: Option<i64>,
}

fn integrity() -> PersistenceError {
    PersistenceError::InternalServerError(Some("invalid User credit projection".into()))
}

const WALLET: &str = "SELECT a.id,a.currency_code,b.available_amount_picos FROM users u JOIN credit_account a ON a.user_id=u.id JOIN credit_balance_projection b ON b.credit_account_id=a.id WHERE u.id=$1";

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
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, {
                use diesel_async::AsyncConnection;
                conn.transaction::<UserSelfCreditSummary, PersistenceError, _>(async move |conn| {
                    if postgres {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn).await?;
                    }
                    let wallet = diesel_async::RunQueryDsl::get_result::<WalletReadRow>(diesel::sql_query(WALLET).bind::<BigInt,_>(user_id), &mut *conn).await.optional()?.ok_or(PersistenceError::NotFound(None))?;
                    let currency = wallet.currency_code.parse().map_err(|_| integrity())?;
                    hook.after_first_read().await;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let header = diesel_async::RunQueryDsl::first::<CreditReplenishmentPlanRowDb>(
                        credit_replenishment_plan::table.filter(credit_replenishment_plan::dsl::credit_account_id.eq(wallet.id)).select(CreditReplenishmentPlanRowDb::as_select()), &mut *conn,
                    ).await.optional()?;
                    let plan = if let Some(header) = header {
                        let header = header.from_db();
                        crate::runtime::query_read::before_statement(conn).await?;
                        let version = diesel_async::RunQueryDsl::first::<CreditReplenishmentPlanVersionRowDb>(
                            credit_replenishment_plan_version::table.filter(credit_replenishment_plan_version::dsl::plan_id.eq(header.id)).order(credit_replenishment_plan_version::dsl::version_no.desc()).select(CreditReplenishmentPlanVersionRowDb::as_select()), &mut *conn,
                        ).await?;
                        Some(decode_plan(header, version.from_db()).map_err(|_| integrity())?)
                    } else { None };
                    Ok(UserSelfCreditSummary { currency, balance_picos: wallet.available_amount_picos, plan })
                }).await
            })
        })).await
    }

    /// Position-only cursors can never replace the mandatory User predicate.
    /// The first page fixes an admission-time cutoff; new pages keep that cutoff.
    pub async fn transactions(
        database: &DatabaseRuntime,
        user_id: i64,
        snapshot_at: i64,
        after: Option<UserSelfCreditPosition>,
        limit: i64,
    ) -> Result<UserSelfCreditPage, PersistenceError> {
        if user_id <= 0
            || snapshot_at < 0
            || !(1..=100).contains(&limit)
            || after.is_some_and(|value| {
                value.id <= 0 || value.created_at < 0 || value.created_at > snapshot_at
            })
        {
            return Err(PersistenceError::ParamInvalid(None));
        }
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<UserSelfCreditPage, PersistenceError, _>(async move |conn| {
                    if postgres {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn).await?;
                    }
                    let wallet = diesel_async::RunQueryDsl::get_result::<WalletReadRow>(diesel::sql_query(WALLET).bind::<BigInt,_>(user_id), &mut *conn).await.optional()?.ok_or(PersistenceError::NotFound(None))?;
                    let currency = wallet.currency_code.parse().map_err(|_| integrity())?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let mut rows = diesel_async::RunQueryDsl::load::<TransactionReadRow>(diesel::sql_query(
                        "SELECT t.id,t.kind,t.amount_picos,t.created_at,t.manager_operation_id,t.request_record_id,t.replenishment_cycle_id,r.request_id,c.local_cycle_key,c.scheduled_at
                         FROM users u JOIN credit_account a ON a.user_id=u.id JOIN credit_transaction t ON t.credit_account_id=a.id
                         LEFT JOIN request_record r ON r.record_id=t.request_record_id AND r.user_id=u.id
                           AND EXISTS(SELECT 1 FROM api_key k WHERE k.id=r.api_key_id AND k.user_id=u.id)
                         LEFT JOIN credit_replenishment_cycle c ON c.id=t.replenishment_cycle_id AND c.credit_account_id=a.id
                         WHERE u.id=$1 AND a.id=$2 AND t.created_at<=$3
                           AND ($4 IS NULL OR t.created_at<$4 OR (t.created_at=$4 AND t.id<$5))
                         ORDER BY t.created_at DESC,t.id DESC LIMIT $6")
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(wallet.id).bind::<BigInt,_>(snapshot_at)
                        .bind::<Nullable<BigInt>,_>(after.map(|value| value.created_at)).bind::<Nullable<BigInt>,_>(after.map(|value| value.id)).bind::<BigInt,_>(limit+1), &mut *conn,
                    ).await?;
                    let more = rows.len() > limit as usize; rows.truncate(limit as usize);
                    let next = if more { rows.last().map(|row| UserSelfCreditPosition { created_at: row.created_at, id: row.id }) } else { None };
                    let items = rows.into_iter().map(|row| {
                        let kind = serde_json::from_value(serde_json::Value::String(row.kind)).map_err(|_| integrity())?;
                        CreditLedgerEntry { kind, amount_picos: row.amount_picos, manager_operation_id: row.manager_operation_id.map(|value| value.parse()).transpose().map_err(|_| integrity())?, request_record_id: row.request_record_id, replenishment_cycle_id: row.replenishment_cycle_id, created_at: row.created_at }.validate().map_err(|_| integrity())?;
                        let cycle = match (row.local_cycle_key, row.scheduled_at) {
                            (Some(local_cycle_key), Some(scheduled_at)) => Some(UserSelfCreditCycle { local_cycle_key, scheduled_at }),
                            (None, None) => None,
                            _ => return Err(integrity()),
                        };
                        Ok(UserSelfCreditTransaction { id: row.id, kind, amount_picos: row.amount_picos, created_at: row.created_at, request_id: row.request_id, cycle })
                    }).collect::<Result<Vec<_>, PersistenceError>>()?;
                    Ok(UserSelfCreditPage { currency, items, next })
                }).await
            })
        })).await
    }
}
