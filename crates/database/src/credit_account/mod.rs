use diesel::prelude::*;
use serde::Serialize;
use thiserror::Error;
use uuid::Uuid;

use super::{
    credit::{
        _postgres_model, _sqlite_model, CreditAccountRow, CreditAdjustmentReceiptRow,
        CreditBalanceProjectionRow, CreditSettlementRow, CreditTransactionRow,
    },
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection,
        db_execute as async_db_execute,
    },
};
use {
    crate::schema::db_enum::{DbAccountCurrency, DbBillingMode},
    cyder_domain::credit::{
        AccountCurrency, CreditAdjustmentOperation, CreditAmountError, CreditBalanceProjection,
        CreditLedgerError, CreditSettlementDraft, ManagerAmountMicros,
    },
    cyder_domain::enums::{
        BillingMode, CreditAccountStatus, CreditSettlementStatus, CreditTransactionKind,
    },
};

/// Account and current balance projection are loaded in two fixed statements.
pub const CREDIT_ACCOUNT_SNAPSHOT_QUERY_COUNT: usize = 2;
/// Downstream identity and its settled account balance are read in one SQL snapshot.
pub const ACCOUNT_BALANCE_SNAPSHOT_QUERY_COUNT: usize = 1;
/// A page loads its bounded ledger rows and, when needed, manager reasons in one batched lookup.
/// An exact cursor adds one lookup; pages without Manager rows skip the reason query.
pub const CREDIT_TRANSACTION_FIRST_PAGE_MAX_QUERY_COUNT: usize = 2;
pub const CREDIT_TRANSACTION_CURSOR_PAGE_MAX_QUERY_COUNT: usize = 3;
/// A projection audit reads account, transactions, receipts, settlements, and projection once.
pub const CREDIT_PROJECTION_AUDIT_QUERY_COUNT: usize = 5;
/// A rebuild locks the account and projection, reads each immutable source once, then replaces it.
pub const CREDIT_PROJECTION_REBUILD_SQLITE_STATEMENT_COUNT: usize = 7;
pub const CREDIT_PROJECTION_REBUILD_POSTGRES_STATEMENT_COUNT: usize = 8;
/// Runtime reconciliation deliberately bounds each account-ID keyset page.
pub const CREDIT_RUNTIME_RECONCILIATION_PAGE_LIMIT: usize = 500;

const MAX_PAGE_LIMIT: usize = 200;
const OPERATION_LOCK_NAMESPACE: i64 = 0x4352_4544_4f50_0000;
#[cfg(test)]
const CYCLE_LOCK_NAMESPACE: i64 = 0x4352_4544_4359_0000;
const REQUEST_LOCK_NAMESPACE: i64 = 0x4352_4544_5251_0000;
const ACCOUNT_LOCK_NAMESPACE: i64 = 0x4352_4544_4143_0000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditProjectionSnapshot {
    pub credit_account_id: i64,
    pub revision: i64,
    pub available_amount_picos: i64,
    pub consumed_amount_picos: i64,
    pub unknown_exposure_count: u64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditAccountSnapshot {
    pub id: i64,
    pub api_key_id: i64,
    pub currency: AccountCurrency,
    pub status: CreditAccountStatus,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub closed_at: Option<i64>,
    pub projection: CreditProjectionSnapshot,
}

/// Read-only identity and monetary snapshot used by the public self-balance endpoint.
///
/// `account` is absent when an otherwise recognized credential has a missing or
/// inconsistent account/projection aggregate. Callers must fail closed rather
/// than treating that state as a zero balance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiKeyAccountBalanceSnapshot {
    pub api_key_id: i64,
    pub name: String,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub is_deleted: bool,
    pub account: Option<AccountBalanceSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountBalanceSnapshot {
    pub currency: AccountCurrency,
    pub available_amount_picos: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedCreditTransaction {
    pub id: i64,
    pub credit_account_id: i64,
    pub kind: CreditTransactionKind,
    pub amount_picos: i64,
    pub manager_operation_id: Option<String>,
    pub reason: Option<String>,
    pub request_record_id: Option<i64>,
    pub replenishment_cycle_id: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedCreditAdjustmentReceipt {
    pub operation_id: String,
    pub credit_account_id: i64,
    pub operation: CreditAdjustmentOperation,
    pub requested_amount_picos: i64,
    pub applied_delta_picos: i64,
    pub resulting_available_amount_picos: i64,
    pub balance_revision: i64,
    pub reason: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedCreditSettlement {
    pub request_record_id: i64,
    pub schema_version: i16,
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub fx_rate_fact_id: i64,
    pub status: CreditSettlementStatus,
    pub account_currency: AccountCurrency,
    pub converted_amount_picos: Option<i64>,
    pub failure_reason: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateCreditAccountInput {
    pub account_id: i64,
    pub api_key_id: i64,
    pub currency: AccountCurrency,
    pub opening_amount_picos: i64,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagerAdjustmentInput {
    pub account_id: i64,
    pub operation_id: Uuid,
    pub operation: CreditAdjustmentOperation,
    pub amount: ManagerAmountMicros,
    pub reason: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagerAdjustmentResult {
    pub receipt: PersistedCreditAdjustmentReceipt,
    pub transaction: Option<PersistedCreditTransaction>,
    pub projection: CreditProjectionSnapshot,
    pub created: bool,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodicGrantInput {
    pub account_id: i64,
    pub replenishment_cycle_id: i64,
    pub amount_picos: i64,
    pub created_at: i64,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppendTransactionResult {
    pub transaction: PersistedCreditTransaction,
    pub projection: CreditProjectionSnapshot,
    pub created: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditSettlementInput {
    pub request_record_id: i64,
    pub settlement: CreditSettlementDraft,
    /// Account lifecycle revision observed by the successful request admission.
    pub admitted_account_revision: i64,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppendSettlementResult {
    pub settlement: PersistedCreditSettlement,
    pub transaction: Option<PersistedCreditTransaction>,
    pub projection: CreditProjectionSnapshot,
    pub created: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreditTransactionCursor {
    pub created_at: i64,
    pub id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditTransactionPage {
    pub items: Vec<PersistedCreditTransaction>,
    pub next_cursor: Option<CreditTransactionCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditProjectionAudit {
    pub stored: CreditProjectionSnapshot,
    pub expected: CreditProjectionSnapshot,
    pub transaction_count: usize,
    pub settlement_count: usize,
    pub consistent: bool,
}

#[derive(Debug, Error)]
pub enum CreditAccountRepositoryError {
    #[error("credit account {0} does not exist")]
    AccountNotFound(i64),
    #[error("API key {0} does not exist")]
    ApiKeyNotFound(i64),
    #[error("API key {0} already has a credit account")]
    AccountAlreadyExists(i64),
    #[error("credit account {0} is closed")]
    AccountClosed(i64),
    #[error("credit operation {0} was already used with a different canonical payload")]
    OperationConflict(Uuid),
    #[error("credit replenishment cycle {0} was already used with a different payload")]
    CycleConflict(i64),
    #[error("request {0} or its CostFact already has a different settlement")]
    SettlementConflict(i64),
    #[error("transaction cursor does not exist in this account")]
    CursorNotFound,
    #[error("credit account currency does not match the settlement account currency")]
    CurrencyMismatch,
    #[error("credit account revision conflict; expected {expected}, actual {actual}")]
    AccountRevisionConflict { expected: i64, actual: i64 },
    #[error("credit account currency cannot change after monetary facts or an active plan exist")]
    CurrencyChangeBlocked,
    #[error("credit account operation is invalid: {0}")]
    InvalidInput(&'static str),
    #[error("persisted credit aggregate integrity violation: {0}")]
    Integrity(String),
    #[error(transparent)]
    Amount(#[from] CreditAmountError),
    #[error(transparent)]
    Ledger(#[from] CreditLedgerError),
    #[error("credit account database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[cfg(any(test, feature = "test-support"))]
    #[error("injected credit repository transaction failure")]
    InjectedFailure,
}

impl From<diesel::result::Error> for CreditAccountRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

fn db_error(
    operation: &'static str,
    source: diesel::result::Error,
) -> CreditAccountRepositoryError {
    CreditAccountRepositoryError::Database { operation, source }
}

fn integrity(message: impl Into<String>) -> CreditAccountRepositoryError {
    CreditAccountRepositoryError::Integrity(message.into())
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CreditRepositoryFailpoint {
    None,
    AfterTransactionInsert,
    AfterSettlementInsert,
    BeforeProjectionReplace,
}

#[cfg(not(test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CreditRepositoryFailpoint {
    None,
}

pub struct CreditAccountRepository;

#[derive(QueryableByName)]
struct IdLockRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    id: i64,
}

macro_rules! acquire_scope_lock {
    ($conn:expr, $backend:expr, $key:expr) => {{
        match $backend {
            DatabaseBackendKind::Postgres => {
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query(format!("SELECT pg_advisory_xact_lock({})", $key)),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("acquire PostgreSQL credit advisory lock", source))?;
            }
            DatabaseBackendKind::Sqlite => {
                diesel_async::RunQueryDsl::execute(
                    diesel::update(
                        credit_account::table.filter(credit_account::dsl::id.eq(i64::MIN)),
                    )
                    .set(credit_account::dsl::updated_at.eq(credit_account::dsl::updated_at)),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("acquire SQLite credit writer lock", source))?;
            }
        }
    }};
}

macro_rules! load_locked_account {
    ($conn:expr, $backend:expr, $account_id:expr) => {{
        if $backend == DatabaseBackendKind::Postgres {
            let locked = diesel_async::RunQueryDsl::get_result::<IdLockRow>(
                diesel::sql_query(format!(
                    "SELECT id FROM credit_account WHERE id = {} FOR UPDATE",
                    $account_id
                )),
                &mut *$conn,
            )
            .await
            .optional()
            .map_err(|source| db_error("lock PostgreSQL CreditAccount", source))?;
            if locked.as_ref().map(|row| row.id) != Some($account_id) {
                return Err(CreditAccountRepositoryError::AccountNotFound($account_id));
            }
        }
        let row = diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
            credit_account::table
                .filter(credit_account::dsl::id.eq($account_id))
                .select(CreditAccountRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load locked CreditAccount", source))?
        .map(|row| row.from_db());
        row.ok_or(CreditAccountRepositoryError::AccountNotFound($account_id))?
    }};
}

macro_rules! load_projection_row {
    ($conn:expr, $account_id:expr) => {{
        diesel_async::RunQueryDsl::first::<CreditBalanceProjectionRowDb>(
            credit_balance_projection::table
                .filter(credit_balance_projection::dsl::credit_account_id.eq($account_id))
                .select(CreditBalanceProjectionRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load CreditBalanceProjection", source))?
        .map(|row| row.from_db())
        .ok_or_else(|| integrity("CreditAccount is missing its balance projection"))?
    }};
}

macro_rules! load_locked_projection_row {
    ($conn:expr, $backend:expr, $account_id:expr) => {{
        if $backend == DatabaseBackendKind::Postgres {
            let locked = diesel_async::RunQueryDsl::get_result::<IdLockRow>(
                diesel::sql_query(format!(
                    "SELECT credit_account_id AS id FROM credit_balance_projection WHERE credit_account_id = {} FOR UPDATE",
                    $account_id
                )),
                &mut *$conn,
            )
            .await
            .optional()
            .map_err(|source| db_error("lock PostgreSQL CreditBalanceProjection", source))?;
            if locked.as_ref().map(|row| row.id) != Some($account_id) {
                return Err(integrity("CreditAccount is missing its balance projection"));
            }
        }
        load_projection_row!($conn, $account_id)
    }};
}

macro_rules! replace_projection {
    ($conn:expr, $projection:expr) => {{
        let projection = $projection;
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::update(credit_balance_projection::table.filter(
                credit_balance_projection::dsl::credit_account_id.eq(projection.credit_account_id),
            ))
            .set((
                credit_balance_projection::dsl::revision.eq(projection.revision),
                credit_balance_projection::dsl::available_amount_picos
                    .eq(projection.available_amount_picos),
                credit_balance_projection::dsl::consumed_amount_picos
                    .eq(projection.consumed_amount_picos),
                credit_balance_projection::dsl::unknown_exposure_count
                    .eq(projection.unknown_exposure_count),
                credit_balance_projection::dsl::updated_at.eq(projection.updated_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("replace CreditBalanceProjection", source))?;
        if affected != 1 {
            return Err(integrity(
                "CreditBalanceProjection replacement affected no row",
            ));
        }
    }};
}

macro_rules! credit_snapshot_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use crate::_postgres_schema::*;
                #[allow(unused_imports)]
                use _postgres_model::*;
                (&mut **$conn)
                    .build_transaction()
                    .repeatable_read()
                    .read_only()
                    .run(async move |$conn| $block)
                    .await
            }
            RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use crate::_sqlite_schema::*;
                #[allow(unused_imports)]
                use _sqlite_model::*;
                use diesel_async::AsyncConnection;
                (&mut **$conn).transaction(async move |$conn| $block).await
            }
        }
    }};
}

mod account;
mod adjustment;
mod consumption;
mod mapping;
mod projection;
mod settlement;

use mapping::*;

pub use consumption::{
    CREDIT_CONSUMPTION_BATCH_SIZE, CreditConsumptionAccount, CreditConsumptionBatch,
    CreditConsumptionSettlement, CreditConsumptionTransaction,
};

#[cfg(test)]
mod tests;
