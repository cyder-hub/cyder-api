//! User-owned wallet facts, immutable adjustment receipts and ledger entries.
mod adjustment;
mod rows;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
};
pub use adjustment::WalletAdjustmentInput;
use cyder_domain::credit::wallet::{CreditAdjustmentReceipt, CreditError, CreditWallet};
use diesel::{OptionalExtension, sql_types::BigInt};
use diesel_async::{AsyncConnection, RunQueryDsl};
pub use rows::{ReceiptRow, TransactionRow, WalletRow};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WalletRepositoryError {
    #[error(transparent)]
    Domain(#[from] CreditError),
    #[error(transparent)]
    Database(#[from] diesel::result::Error),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("User wallet {0} does not exist")]
    NotFound(i64),
}
type Error = WalletRepositoryError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletAdjustmentResult {
    pub receipt: CreditAdjustmentReceipt,
    /// Resolved from the actual associated ledger, never persisted in a receipt.
    pub applied_delta_picos: i64,
    pub transaction_id: Option<i64>,
    pub created: bool,
}

pub struct WalletRepository;

// An immediate SQLite transaction reserves the writer before any read. All
// PostgreSQL writers serialize on the actual wallet row, including request and cycle postings.
macro_rules! wallet_transaction {
    ($connection:ident as $conn:ident, $body:expr) => {{
        match $connection {
            RuntimeConnection::Postgres($conn) => $conn.transaction::<_, Error, _>($body).await,
            RuntimeConnection::Sqlite($conn) => {
                $conn.immediate_transaction::<_, Error, _>($body).await
            }
        }
    }};
}
pub(crate) use wallet_transaction;

macro_rules! load_wallet {
    ($conn:expr, $backend:expr, $user:expr, $write:expr) => {{
        let suffix = match ($backend, $write) {
            (DatabaseBackendKind::Postgres, true) => " FOR UPDATE",
            (DatabaseBackendKind::Postgres, false) => " FOR SHARE",
            _ => "",
        };
        diesel::sql_query(format!("SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,revision,updated_at FROM credit_account WHERE user_id=$1{suffix}"))
            .bind::<BigInt,_>($user).get_result::<WalletRow>(&mut *$conn).await.optional()?
            .ok_or(Error::NotFound($user))?.decode()?
    }};
}
pub(crate) use load_wallet;

impl WalletRepository {
    pub async fn get(database: &DatabaseRuntime, user_id: i64) -> Result<CreditWallet, Error> {
        if user_id <= 0 {
            return Err(CreditError::Invalid("User identity").into());
        }
        // All six columns come from one committed SQL row. This ordinary
        // read needs no SQLite writer reservation or PostgreSQL row lock.
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let query=diesel::sql_query("SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,revision,updated_at FROM credit_account WHERE user_id=$1").bind::<BigInt,_>(user_id);
            let row=match connection {
                RuntimeConnection::Postgres(conn)=>query.get_result::<WalletRow>(conn).await,
                RuntimeConnection::Sqlite(conn)=>query.get_result::<WalletRow>(conn).await,
            }.optional()?.ok_or(Error::NotFound(user_id))?;
            Ok(row.decode()?)
        })).await
    }
}

impl WalletRepository {
    /// A bounded User-PK page; does not load Users, Keys, plans or request JSON.
    pub async fn list_after(
        database: &DatabaseRuntime,
        after_user_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CreditWallet>, WalletRepositoryError> {
        if after_user_id.is_some_and(|id| id < 0) || !(1..=500).contains(&limit) {
            return Err(CreditError::Invalid("wallet page").into());
        }
        let after = after_user_id.unwrap_or(0);
        let limit = i64::try_from(limit).map_err(|_| CreditError::Overflow)?;
        database.run_domain_error(DatabaseWorkload::Background,move |connection| Box::pin(async move{
            let query=diesel::sql_query("SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,revision,updated_at FROM credit_account WHERE user_id>$1 ORDER BY user_id LIMIT $2").bind::<BigInt,_>(after).bind::<BigInt,_>(limit);
            let rows=match connection{RuntimeConnection::Postgres(conn)=>query.load::<WalletRow>(conn).await,RuntimeConnection::Sqlite(conn)=>query.load::<WalletRow>(conn).await}?;
            rows.into_iter().map(|row|row.decode().map_err(Error::from)).collect()
        })).await
    }
}
