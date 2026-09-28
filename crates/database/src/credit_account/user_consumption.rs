//! Candidate User-owned consumption read. One account can serve many Keys, so
//! the account is selected by User and every request remains attributed to its
//! immutable Key and User without multiplying settlement or debit rows.

use std::collections::BTreeSet;

use cyder_domain::cost::analysis::{CostAnalysisTimeRange, MAX_ANALYSIS_RANGE_MS};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

use crate::{
    error::PersistenceError,
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
};

use super::CreditAccountRepository;

pub const USER_CONSUMPTION_BATCH_SIZE: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub struct UserConsumptionAccount {
    #[diesel(sql_type = BigInt)]
    pub user_id: i64,
    #[diesel(sql_type = BigInt)]
    pub account_id: i64,
    #[diesel(sql_type = Text)]
    pub currency_code: String,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub struct UserConsumptionSettlement {
    #[diesel(sql_type = BigInt)]
    pub user_id: i64,
    #[diesel(sql_type = BigInt)]
    pub api_key_id: i64,
    #[diesel(sql_type = BigInt)]
    pub account_id: i64,
    #[diesel(sql_type = BigInt)]
    pub request_record_id: i64,
    #[diesel(sql_type = BigInt)]
    pub received_at: i64,
    #[diesel(sql_type = Text)]
    pub status: String,
    #[diesel(sql_type = Text)]
    pub currency_code: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub converted_amount_picos: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub struct UserConsumptionDebit {
    #[diesel(sql_type = BigInt)]
    pub user_id: i64,
    #[diesel(sql_type = BigInt)]
    pub api_key_id: i64,
    #[diesel(sql_type = BigInt)]
    pub account_id: i64,
    #[diesel(sql_type = BigInt)]
    pub request_record_id: i64,
    #[diesel(sql_type = BigInt)]
    pub received_at: i64,
    #[diesel(sql_type = BigInt)]
    pub amount_picos: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserConsumptionBatch {
    pub accounts: Vec<UserConsumptionAccount>,
    pub settlements: Vec<UserConsumptionSettlement>,
    pub debits: Vec<UserConsumptionDebit>,
}

impl CreditAccountRepository {
    pub async fn load_user_consumption_batch(
        database: &DatabaseRuntime,
        user_ids: &[i64],
        range: CostAnalysisTimeRange,
        workload: DatabaseWorkload,
    ) -> Result<UserConsumptionBatch, PersistenceError> {
        if user_ids.is_empty()
            || user_ids.len() > USER_CONSUMPTION_BATCH_SIZE
            || user_ids.iter().any(|id| *id <= 0)
            || user_ids.iter().copied().collect::<BTreeSet<_>>().len() != user_ids.len()
            || range.start_time < 0
            || range.end_time <= range.start_time
            || range.span_ms() > MAX_ANALYSIS_RANGE_MS
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid User consumption batch".into(),
            )));
        }
        let ids = user_ids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        database.run_db(workload, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<UserConsumptionBatch, PersistenceError, _>(async move |conn| {
                    if postgres {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn).await.map_err(PersistenceError::from)?;
                    }
                    let accounts = diesel_async::RunQueryDsl::load::<UserConsumptionAccount>(
                        diesel::sql_query(format!("SELECT user_id,id AS account_id,currency_code FROM credit_account WHERE user_id IN ({ids}) ORDER BY user_id")), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    let settlements = diesel_async::RunQueryDsl::load::<UserConsumptionSettlement>(
                        diesel::sql_query(format!("SELECT r.user_id,r.api_key_id,s.credit_account_id AS account_id,s.request_record_id,r.received_at,s.status,s.account_currency_code AS currency_code,s.converted_amount_picos FROM request_record r JOIN credit_settlement s ON s.request_record_id=r.record_id JOIN credit_account a ON a.id=s.credit_account_id AND a.user_id=r.user_id WHERE r.user_id IN ({ids}) AND r.received_at>=$1 AND r.received_at<$2 ORDER BY r.received_at,r.record_id"))
                            .bind::<BigInt,_>(range.start_time).bind::<BigInt,_>(range.end_time), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    let debits = diesel_async::RunQueryDsl::load::<UserConsumptionDebit>(
                        diesel::sql_query(format!("SELECT r.user_id,r.api_key_id,t.credit_account_id AS account_id,r.record_id AS request_record_id,r.received_at,t.amount_picos FROM request_record r JOIN credit_transaction t ON t.request_record_id=r.record_id AND t.kind='COST_DEBIT' JOIN credit_account a ON a.id=t.credit_account_id AND a.user_id=r.user_id WHERE r.user_id IN ({ids}) AND r.received_at>=$1 AND r.received_at<$2 ORDER BY r.received_at,r.record_id"))
                            .bind::<BigInt,_>(range.start_time).bind::<BigInt,_>(range.end_time), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    Ok(UserConsumptionBatch { accounts, settlements, debits })
                }).await
            })
        })).await
    }
}
