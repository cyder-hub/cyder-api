//! Current29 User wallet persistence. No Source28 projections or account IDs.
mod adjustment;
mod rebuild;
mod rows;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
};
pub use adjustment::WalletAdjustmentInputV2;
use cyder_domain::credit::v2::{CreditAdjustmentReceiptV2, CreditErrorV2, CreditWalletV2};
use diesel::{OptionalExtension, sql_types::BigInt};
use diesel_async::{AsyncConnection, RunQueryDsl};
pub use rows::{ReceiptRowV2, TransactionRowV2, WalletRowV2};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WalletRepositoryErrorV2 {
    #[error(transparent)]
    Domain(#[from] CreditErrorV2),
    #[error(transparent)]
    Database(#[from] diesel::result::Error),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("User wallet {0} does not exist")]
    NotFound(i64),
}
type Error = WalletRepositoryErrorV2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletAdjustmentResultV2 {
    pub receipt: CreditAdjustmentReceiptV2,
    /// Resolved from the actual associated ledger, never persisted in a receipt.
    pub applied_delta_picos: i64,
    pub created: bool,
}
#[derive(Clone, Debug)]
pub struct AuditedWalletAdjustmentV2 {
    pub adjustment: WalletAdjustmentResultV2,
    pub committed_audit: Option<crate::operation_audit::DatabaseMutationAudit>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletReconciliationV2 {
    pub stored: CreditWalletV2,
    pub authoritative: CreditWalletV2,
    pub transaction_count: usize,
    pub request_count: usize,
    pub changed: bool,
}

pub struct WalletRepositoryV2;

// An immediate SQLite transaction reserves the writer before any read. All
// PostgreSQL writers serialize on the actual wallet row, including rebuilds.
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
        diesel::sql_query(format!("SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM credit_account WHERE user_id=$1{suffix}"))
            .bind::<BigInt,_>($user).get_result::<WalletRowV2>(&mut *$conn).await.optional()?
            .ok_or(Error::NotFound($user))?.decode()?
    }};
}
pub(crate) use load_wallet;

impl WalletRepositoryV2 {
    pub async fn get(database: &DatabaseRuntime, user_id: i64) -> Result<CreditWalletV2, Error> {
        if user_id <= 0 {
            return Err(CreditErrorV2::Invalid("User identity").into());
        }
        // All seven columns come from one committed SQL row. This ordinary
        // read needs no SQLite writer reservation or PostgreSQL row lock.
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let query=diesel::sql_query("SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM credit_account WHERE user_id=$1").bind::<BigInt,_>(user_id);
            let row=match connection {
                RuntimeConnection::Postgres(conn)=>query.get_result::<WalletRowV2>(conn).await,
                RuntimeConnection::Sqlite(conn)=>query.get_result::<WalletRowV2>(conn).await,
            }.optional()?.ok_or(Error::NotFound(user_id))?;
            Ok(row.decode()?)
        })).await
    }
}

impl WalletRepositoryV2 {
    /// A bounded User-PK page; does not load Users, Keys, plans or request JSON.
    pub async fn list_after(
        database: &DatabaseRuntime,
        after_user_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CreditWalletV2>, WalletRepositoryErrorV2> {
        if after_user_id.is_some_and(|id| id < 0) || !(1..=500).contains(&limit) {
            return Err(CreditErrorV2::Invalid("wallet page").into());
        }
        let after = after_user_id.unwrap_or(0);
        let limit = i64::try_from(limit).map_err(|_| CreditErrorV2::Overflow)?;
        database.run_domain_error(DatabaseWorkload::Background,move |connection| Box::pin(async move{
            let query=diesel::sql_query("SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM credit_account WHERE user_id>$1 ORDER BY user_id LIMIT $2").bind::<BigInt,_>(after).bind::<BigInt,_>(limit);
            let rows=match connection{RuntimeConnection::Postgres(conn)=>query.load::<WalletRowV2>(conn).await,RuntimeConnection::Sqlite(conn)=>query.load::<WalletRowV2>(conn).await}?;
            rows.into_iter().map(|row|row.decode().map_err(Error::from)).collect()
        })).await
    }
}
