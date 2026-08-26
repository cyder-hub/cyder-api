use diesel::prelude::*;
use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

use super::{
    credit::{
        _postgres_model, _sqlite_model, CreditAccountRow, CreditBalanceProjectionRow,
        CreditOperationReceiptRow, CreditSettlementRow, CreditTransactionRow,
    },
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection,
        db_execute as async_db_execute,
    },
};
use crate::{
    credit::{
        AccountCurrency, CreditAdjustmentOperation, CreditAmountError, CreditBalanceProjection,
        ManagerAmountMicros,
    },
    schema::enum_def::{
        BillingMode, CreditAccountStatus, CreditSettlementStatus, CreditTransactionKind,
    },
    utils::ID_GENERATOR,
};

/// Account and current balance projection are loaded in two fixed statements.
pub const CREDIT_ACCOUNT_SNAPSHOT_QUERY_COUNT: usize = 2;
/// A first transaction page is one bounded query; an exact cursor adds one lookup.
pub const CREDIT_TRANSACTION_FIRST_PAGE_QUERY_COUNT: usize = 1;
pub const CREDIT_TRANSACTION_CURSOR_PAGE_QUERY_COUNT: usize = 2;
/// A projection audit reads account, transactions, settlements, and projection once each.
pub const CREDIT_PROJECTION_AUDIT_QUERY_COUNT: usize = 4;
/// A rebuild adds one replacement statement to the four locked source reads.
pub const CREDIT_PROJECTION_REBUILD_SQLITE_STATEMENT_COUNT: usize = 6;
pub const CREDIT_PROJECTION_REBUILD_POSTGRES_STATEMENT_COUNT: usize = 7;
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
    pub last_transaction_id: Option<i64>,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedCreditTransaction {
    pub id: i64,
    pub credit_account_id: i64,
    pub kind: CreditTransactionKind,
    pub amount_picos: i64,
    pub operation_id: Option<String>,
    pub reason: Option<String>,
    pub request_record_id: Option<i64>,
    pub replenishment_cycle_id: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedCreditOperationReceipt {
    pub operation_id: String,
    pub credit_account_id: i64,
    pub operation: CreditAdjustmentOperation,
    pub amount_micros: i64,
    pub reason: String,
    pub payload_fingerprint: String,
    pub credit_transaction_id: Option<i64>,
    pub resulting_available_amount_picos: i64,
    pub projection_revision: i64,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedCreditSettlement {
    pub id: i64,
    pub request_record_id: i64,
    pub cost_fact_id: i64,
    pub credit_account_id: i64,
    pub fx_rate_fact_id: i64,
    pub status: CreditSettlementStatus,
    pub source_currency: Option<String>,
    pub source_amount_picos: Option<i64>,
    pub account_currency: AccountCurrency,
    pub converted_amount_picos: Option<i64>,
    pub credit_transaction_id: Option<i64>,
    pub unknown_exposure_delta: u64,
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
    pub receipt: PersistedCreditOperationReceipt,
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
    pub cost_fact_id: i64,
    pub account_id: i64,
    pub fx_rate_fact_id: i64,
    pub status: CreditSettlementStatus,
    pub source_currency: Option<String>,
    pub source_amount_picos: Option<i64>,
    pub account_currency: AccountCurrency,
    pub converted_amount_picos: Option<i64>,
    pub unknown_exposure_delta: u64,
    pub failure_reason: Option<String>,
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
    #[error("credit account database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[cfg(test)]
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

fn validate_positive_id(
    value: i64,
    label: &'static str,
) -> Result<(), CreditAccountRepositoryError> {
    if value > 0 {
        Ok(())
    } else {
        Err(CreditAccountRepositoryError::InvalidInput(label))
    }
}

fn validate_timestamp(value: i64) -> Result<(), CreditAccountRepositoryError> {
    if value >= 0 {
        Ok(())
    } else {
        Err(CreditAccountRepositoryError::InvalidInput(
            "timestamp must be non-negative",
        ))
    }
}

fn canonical_reason(reason: &str) -> Result<String, CreditAccountRepositoryError> {
    let reason = reason.trim();
    if (1..=500).contains(&reason.chars().count()) {
        Ok(reason.to_string())
    } else {
        Err(CreditAccountRepositoryError::InvalidInput(
            "reason must contain 1 to 500 Unicode scalar values after trimming",
        ))
    }
}

fn adjustment_name(operation: CreditAdjustmentOperation) -> &'static str {
    match operation {
        CreditAdjustmentOperation::Add => "ADD",
        CreditAdjustmentOperation::Deduct => "DEDUCT",
        CreditAdjustmentOperation::SetTo => "SET_TO",
    }
}

fn adjustment_kind(operation: CreditAdjustmentOperation) -> CreditTransactionKind {
    match operation {
        CreditAdjustmentOperation::Add => CreditTransactionKind::ManualAdd,
        CreditAdjustmentOperation::Deduct => CreditTransactionKind::ManualDeduct,
        CreditAdjustmentOperation::SetTo => CreditTransactionKind::ManualSet,
    }
}

fn decode_adjustment(
    value: &str,
) -> Result<CreditAdjustmentOperation, CreditAccountRepositoryError> {
    match value {
        "ADD" => Ok(CreditAdjustmentOperation::Add),
        "DEDUCT" => Ok(CreditAdjustmentOperation::Deduct),
        "SET_TO" => Ok(CreditAdjustmentOperation::SetTo),
        _ => Err(integrity("unknown persisted manager adjustment operation")),
    }
}

fn operation_payload_fingerprint(
    account_id: i64,
    operation: CreditAdjustmentOperation,
    amount_micros: i64,
    reason: &str,
) -> String {
    let mut digest = Sha256::new();
    digest.update(b"cyder.credit-operation.v1\0");
    for field in [
        account_id.to_string(),
        adjustment_name(operation).to_string(),
        amount_micros.to_string(),
        reason.to_string(),
    ] {
        digest.update((field.len() as u64).to_be_bytes());
        digest.update(field.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

fn advisory_key(namespace: i64, identity: i64) -> i64 {
    namespace ^ identity.rotate_left(17)
}

fn operation_advisory_key(operation_id: Uuid) -> i64 {
    let bytes = operation_id.as_bytes();
    let mut first = [0_u8; 8];
    first.copy_from_slice(&bytes[..8]);
    OPERATION_LOCK_NAMESPACE ^ i64::from_be_bytes(first)
}

fn transaction_shape_is_valid(row: &CreditTransactionRow) -> bool {
    match row.kind {
        CreditTransactionKind::OpeningGrant => {
            row.amount_picos > 0
                && row.operation_id.is_none()
                && row.request_record_id.is_none()
                && row.replenishment_cycle_id.is_none()
        }
        CreditTransactionKind::PeriodicGrant => {
            row.amount_picos > 0
                && row.operation_id.is_none()
                && row.request_record_id.is_none()
                && row.replenishment_cycle_id.is_some()
        }
        CreditTransactionKind::ManualAdd => {
            row.amount_picos > 0 && manager_transaction_shape_is_valid(row)
        }
        CreditTransactionKind::ManualDeduct => {
            row.amount_picos < 0 && manager_transaction_shape_is_valid(row)
        }
        CreditTransactionKind::ManualSet => {
            row.amount_picos != 0 && manager_transaction_shape_is_valid(row)
        }
        CreditTransactionKind::CostDebit => {
            row.amount_picos < 0
                && row.operation_id.is_none()
                && row.request_record_id.is_some()
                && row.replenishment_cycle_id.is_none()
        }
    }
}

fn manager_transaction_shape_is_valid(row: &CreditTransactionRow) -> bool {
    row.operation_id
        .as_deref()
        .and_then(|value| Uuid::parse_str(value).ok())
        .is_some_and(|uuid| uuid.hyphenated().to_string() == row.operation_id.as_deref().unwrap())
        && row.reason.as_deref().is_some_and(|value| {
            value == value.trim() && (1..=500).contains(&value.chars().count())
        })
        && row.request_record_id.is_none()
        && row.replenishment_cycle_id.is_none()
}

fn decode_transaction(
    row: CreditTransactionRow,
) -> Result<PersistedCreditTransaction, CreditAccountRepositoryError> {
    if row.id <= 0
        || row.credit_account_id <= 0
        || row.created_at < 0
        || !transaction_shape_is_valid(&row)
    {
        return Err(integrity("invalid persisted CreditTransaction row"));
    }
    Ok(PersistedCreditTransaction {
        id: row.id,
        credit_account_id: row.credit_account_id,
        kind: row.kind,
        amount_picos: row.amount_picos,
        operation_id: row.operation_id,
        reason: row.reason,
        request_record_id: row.request_record_id,
        replenishment_cycle_id: row.replenishment_cycle_id,
        created_at: row.created_at,
    })
}

fn decode_projection(
    row: CreditBalanceProjectionRow,
) -> Result<CreditProjectionSnapshot, CreditAccountRepositoryError> {
    let unknown_exposure_count = u64::try_from(row.unknown_exposure_count)
        .map_err(|_| integrity("negative persisted unknown exposure count"))?;
    if row.credit_account_id <= 0
        || row.revision < 0
        || row.consumed_amount_picos < 0
        || row.updated_at < 0
        || (row.revision == 0 && row.last_transaction_id.is_some())
    {
        return Err(integrity("invalid persisted CreditBalanceProjection row"));
    }
    Ok(CreditProjectionSnapshot {
        credit_account_id: row.credit_account_id,
        revision: row.revision,
        available_amount_picos: row.available_amount_picos,
        consumed_amount_picos: row.consumed_amount_picos,
        unknown_exposure_count,
        last_transaction_id: row.last_transaction_id,
        updated_at: row.updated_at,
    })
}

fn decode_account(
    row: CreditAccountRow,
    projection: CreditBalanceProjectionRow,
) -> Result<CreditAccountSnapshot, CreditAccountRepositoryError> {
    if row.id <= 0
        || row.api_key_id <= 0
        || row.revision < 0
        || row.created_at < 0
        || row.updated_at < row.created_at
        || projection.credit_account_id != row.id
        || match row.status {
            CreditAccountStatus::Open => row.closed_at.is_some(),
            CreditAccountStatus::Closed => row.closed_at.is_none(),
        }
    {
        return Err(integrity("invalid persisted CreditAccount aggregate"));
    }
    Ok(CreditAccountSnapshot {
        id: row.id,
        api_key_id: row.api_key_id,
        currency: row.currency,
        status: row.status,
        revision: row.revision,
        created_at: row.created_at,
        updated_at: row.updated_at,
        closed_at: row.closed_at,
        projection: decode_projection(projection)?,
    })
}

fn decode_receipt(
    row: CreditOperationReceiptRow,
) -> Result<PersistedCreditOperationReceipt, CreditAccountRepositoryError> {
    let operation_id = Uuid::parse_str(&row.operation_id)
        .map_err(|_| integrity("invalid persisted manager operation UUID"))?;
    if operation_id.hyphenated().to_string() != row.operation_id
        || row.credit_account_id <= 0
        || row.amount_micros < 0
        || row.projection_revision < 0
        || row.created_at < 0
        || row.payload_fingerprint.len() != 64
        || !row
            .payload_fingerprint
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(integrity("invalid persisted CreditOperationReceipt row"));
    }
    let operation = decode_adjustment(&row.operation)?;
    let expected = operation_payload_fingerprint(
        row.credit_account_id,
        operation,
        row.amount_micros,
        &row.reason,
    );
    if expected != row.payload_fingerprint {
        return Err(integrity(
            "manager operation receipt canonical fingerprint mismatch",
        ));
    }
    Ok(PersistedCreditOperationReceipt {
        operation_id: operation_id.hyphenated().to_string(),
        credit_account_id: row.credit_account_id,
        operation,
        amount_micros: row.amount_micros,
        reason: row.reason,
        payload_fingerprint: row.payload_fingerprint,
        credit_transaction_id: row.credit_transaction_id,
        resulting_available_amount_picos: row.resulting_available_amount_picos,
        projection_revision: row.projection_revision,
        created_at: row.created_at,
    })
}

fn decode_settlement(
    row: CreditSettlementRow,
) -> Result<PersistedCreditSettlement, CreditAccountRepositoryError> {
    let unknown_exposure_delta = u64::try_from(row.unknown_exposure_delta)
        .map_err(|_| integrity("negative persisted settlement unknown exposure"))?;
    if row.id <= 0
        || row.request_record_id <= 0
        || row.cost_fact_id <= 0
        || row.credit_account_id <= 0
        || row.fx_rate_fact_id <= 0
        || row.created_at < 0
        || unknown_exposure_delta > 1
        || row.source_amount_picos.is_some_and(|value| value < 0)
        || row.converted_amount_picos.is_some_and(|value| value < 0)
    {
        return Err(integrity("invalid persisted CreditSettlement row"));
    }
    Ok(PersistedCreditSettlement {
        id: row.id,
        request_record_id: row.request_record_id,
        cost_fact_id: row.cost_fact_id,
        credit_account_id: row.credit_account_id,
        fx_rate_fact_id: row.fx_rate_fact_id,
        status: row.status,
        source_currency: row.source_currency,
        source_amount_picos: row.source_amount_picos,
        account_currency: row.account_currency,
        converted_amount_picos: row.converted_amount_picos,
        credit_transaction_id: row.credit_transaction_id,
        unknown_exposure_delta,
        failure_reason: row.failure_reason,
        created_at: row.created_at,
    })
}

fn validate_settlement_input(
    input: &CreditSettlementInput,
) -> Result<Option<String>, CreditAccountRepositoryError> {
    for (value, label) in [
        (
            input.request_record_id,
            "request_record_id must be positive",
        ),
        (input.cost_fact_id, "cost_fact_id must be positive"),
        (input.account_id, "account_id must be positive"),
        (input.fx_rate_fact_id, "fx_rate_fact_id must be positive"),
    ] {
        validate_positive_id(value, label)?;
    }
    validate_timestamp(input.created_at)?;
    if input.unknown_exposure_delta > 1
        || input.source_amount_picos.is_some_and(|value| value < 0)
        || input.converted_amount_picos.is_some_and(|value| value < 0)
        || input.source_currency.is_some() != input.source_amount_picos.is_some()
    {
        return Err(CreditAccountRepositoryError::InvalidInput(
            "settlement amount or unknown exposure shape is invalid",
        ));
    }
    if let Some(currency) = &input.source_currency {
        let parsed = crate::cost::rate_card::CurrencyCode::parse(currency).map_err(|_| {
            CreditAccountRepositoryError::InvalidInput("source currency is invalid")
        })?;
        if parsed.as_str() != currency {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "source currency must be canonical uppercase ISO code",
            ));
        }
    }
    let failure_reason = input
        .failure_reason
        .as_deref()
        .map(canonical_failure_reason)
        .transpose()?;
    let shape_is_valid = match input.status {
        CreditSettlementStatus::Settled => {
            input.source_amount_picos.is_some()
                && input.converted_amount_picos.is_some()
                && input.unknown_exposure_delta == 0
                && failure_reason.is_none()
        }
        CreditSettlementStatus::PartiallySettled => {
            input.source_amount_picos.is_some()
                && input.converted_amount_picos.is_some()
                && input.unknown_exposure_delta == 1
                && failure_reason.is_none()
        }
        CreditSettlementStatus::Unsettled => {
            input.converted_amount_picos.is_none()
                && input.unknown_exposure_delta == 1
                && failure_reason.is_some()
        }
    };
    if !shape_is_valid {
        return Err(CreditAccountRepositoryError::InvalidInput(
            "settlement status and amount shape disagree",
        ));
    }
    Ok(failure_reason)
}

fn canonical_failure_reason(reason: &str) -> Result<String, CreditAccountRepositoryError> {
    let reason = reason.trim();
    if (1..=64).contains(&reason.len())
        && reason
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    {
        Ok(reason.to_string())
    } else {
        Err(CreditAccountRepositoryError::InvalidInput(
            "settlement failure reason must be a controlled uppercase code",
        ))
    }
}

fn settlement_matches_input(
    settlement: &PersistedCreditSettlement,
    input: &CreditSettlementInput,
    failure_reason: &Option<String>,
) -> bool {
    settlement.request_record_id == input.request_record_id
        && settlement.cost_fact_id == input.cost_fact_id
        && settlement.credit_account_id == input.account_id
        && settlement.fx_rate_fact_id == input.fx_rate_fact_id
        && settlement.status == input.status
        && settlement.source_currency == input.source_currency
        && settlement.source_amount_picos == input.source_amount_picos
        && settlement.account_currency == input.account_currency
        && settlement.converted_amount_picos == input.converted_amount_picos
        && settlement.unknown_exposure_delta == input.unknown_exposure_delta
        && settlement.failure_reason == *failure_reason
}

fn projection_rows_equal(
    left: &CreditBalanceProjectionRow,
    right: &CreditBalanceProjectionRow,
) -> bool {
    left.credit_account_id == right.credit_account_id
        && left.revision == right.revision
        && left.available_amount_picos == right.available_amount_picos
        && left.consumed_amount_picos == right.consumed_amount_picos
        && left.unknown_exposure_count == right.unknown_exposure_count
        && left.last_transaction_id == right.last_transaction_id
        && left.updated_at == right.updated_at
}

fn ensure_open(account: &CreditAccountRow) -> Result<(), CreditAccountRepositoryError> {
    if account.status == CreditAccountStatus::Open {
        Ok(())
    } else {
        Err(CreditAccountRepositoryError::AccountClosed(account.id))
    }
}

fn apply_transaction_to_projection(
    stored: CreditBalanceProjectionRow,
    transaction: &CreditTransactionRow,
) -> Result<CreditBalanceProjectionRow, CreditAccountRepositoryError> {
    let snapshot = decode_projection(stored)?;
    let domain = CreditBalanceProjection {
        available_amount_picos: snapshot.available_amount_picos,
        consumed_amount_picos: snapshot.consumed_amount_picos,
        unknown_exposure_count: snapshot.unknown_exposure_count,
    }
    .apply_transaction(transaction.kind, transaction.amount_picos)?;
    let revision = snapshot
        .revision
        .checked_add(1)
        .ok_or(CreditAmountError::ArithmeticOverflow)?;
    Ok(CreditBalanceProjectionRow {
        credit_account_id: snapshot.credit_account_id,
        revision,
        available_amount_picos: domain.available_amount_picos,
        consumed_amount_picos: domain.consumed_amount_picos,
        unknown_exposure_count: i64::try_from(domain.unknown_exposure_count)
            .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
        last_transaction_id: Some(transaction.id),
        updated_at: snapshot.updated_at.max(transaction.created_at),
    })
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
                credit_balance_projection::dsl::last_transaction_id
                    .eq(projection.last_transaction_id),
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
                use crate::database::_postgres_schema::*;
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
                use crate::database::_sqlite_schema::*;
                #[allow(unused_imports)]
                use _sqlite_model::*;
                use diesel_async::AsyncConnection;
                (&mut **$conn).transaction(async move |$conn| $block).await
            }
        }
    }};
}

fn replay_projection(
    account: &CreditAccountRow,
    transactions: &[CreditTransactionRow],
    settlements: &[CreditSettlementRow],
) -> Result<CreditBalanceProjectionRow, CreditAccountRepositoryError> {
    use std::collections::HashMap;

    let mut available = 0_i128;
    let mut consumed = 0_i128;
    let mut unknown = 0_i128;
    let mut updated_at = account.created_at;
    let mut last_transaction_id = None;
    let mut previous_key = None;
    let mut transaction_by_id = HashMap::with_capacity(transactions.len());
    for transaction in transactions {
        if transaction.credit_account_id != account.id || !transaction_shape_is_valid(transaction) {
            return Err(integrity(
                "transaction does not belong to projection account or has invalid shape",
            ));
        }
        let key = (transaction.created_at, transaction.id);
        if previous_key.is_some_and(|previous| previous >= key) {
            return Err(integrity(
                "transactions are not in strict canonical replay order",
            ));
        }
        previous_key = Some(key);
        available = available
            .checked_add(i128::from(transaction.amount_picos))
            .ok_or(CreditAmountError::ArithmeticOverflow)?;
        if transaction.kind == CreditTransactionKind::CostDebit {
            consumed = consumed
                .checked_add(
                    i128::from(transaction.amount_picos)
                        .checked_abs()
                        .ok_or(CreditAmountError::ArithmeticOverflow)?,
                )
                .ok_or(CreditAmountError::ArithmeticOverflow)?;
        }
        updated_at = updated_at.max(transaction.created_at);
        last_transaction_id = Some(transaction.id);
        transaction_by_id.insert(transaction.id, transaction);
    }

    let mut debit_reference_count = HashMap::<i64, usize>::new();
    for settlement in settlements {
        let decoded = decode_settlement(settlement.clone())?;
        if decoded.credit_account_id != account.id {
            return Err(integrity(
                "settlement does not belong to projection account",
            ));
        }
        unknown = unknown
            .checked_add(i128::from(decoded.unknown_exposure_delta))
            .ok_or(CreditAmountError::ArithmeticOverflow)?;
        updated_at = updated_at.max(decoded.created_at);
        match decoded.converted_amount_picos {
            Some(amount) if amount > 0 => {
                let transaction_id = decoded.credit_transaction_id.ok_or_else(|| {
                    integrity("non-zero settlement is missing its COST_DEBIT reference")
                })?;
                let transaction = transaction_by_id.get(&transaction_id).ok_or_else(|| {
                    integrity("settlement references a transaction outside its account ledger")
                })?;
                if transaction.kind != CreditTransactionKind::CostDebit
                    || transaction.request_record_id != Some(decoded.request_record_id)
                    || transaction.amount_picos
                        != amount
                            .checked_neg()
                            .ok_or(CreditAmountError::ArithmeticOverflow)?
                {
                    return Err(integrity("settlement and COST_DEBIT identity disagree"));
                }
                *debit_reference_count.entry(transaction_id).or_default() += 1;
            }
            Some(0) | None => {
                if decoded.credit_transaction_id.is_some() {
                    return Err(integrity("zero or unknown settlement references a debit"));
                }
            }
            Some(_) => return Err(integrity("negative converted settlement amount")),
        }
    }
    for transaction in transactions
        .iter()
        .filter(|row| row.kind == CreditTransactionKind::CostDebit)
    {
        if debit_reference_count.get(&transaction.id) != Some(&1) {
            return Err(integrity("COST_DEBIT does not have exactly one settlement"));
        }
    }

    let projection_revision = transactions
        .len()
        .checked_add(
            settlements
                .iter()
                .filter(|settlement| settlement.credit_transaction_id.is_none())
                .count(),
        )
        .ok_or(CreditAmountError::ArithmeticOverflow)?;
    Ok(CreditBalanceProjectionRow {
        credit_account_id: account.id,
        revision: i64::try_from(projection_revision)
            .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
        available_amount_picos: i64::try_from(available)
            .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
        consumed_amount_picos: i64::try_from(consumed)
            .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
        unknown_exposure_count: i64::try_from(unknown)
            .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
        last_transaction_id,
        updated_at,
    })
}

impl CreditAccountRepository {
    pub async fn create(
        database: &DatabaseRuntime,
        input: CreateCreditAccountInput,
    ) -> Result<CreditAccountSnapshot, CreditAccountRepositoryError> {
        validate_positive_id(input.account_id, "account_id must be positive")?;
        validate_positive_id(input.api_key_id, "api_key_id must be positive")?;
        validate_timestamp(input.created_at)?;
        if input.opening_amount_picos < 0 {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "opening amount must be non-negative",
            ));
        }
        if input.opening_amount_picos > 0 {
            CreditBalanceProjection::default().apply_transaction(
                CreditTransactionKind::OpeningGrant,
                input.opening_amount_picos,
            )?;
        }

        let opening_transaction_id =
            (input.opening_amount_picos > 0).then(|| ID_GENERATOR.generate_id());
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(ACCOUNT_LOCK_NAMESPACE, input.api_key_id)
                            );
                            if backend == DatabaseBackendKind::Postgres {
                                let locked = diesel_async::RunQueryDsl::get_result::<IdLockRow>(
                                    diesel::sql_query(format!(
                                        "SELECT id FROM api_key WHERE id = {} FOR UPDATE",
                                        input.api_key_id
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("lock API key for CreditAccount create", source)
                                })?;
                                if locked.as_ref().map(|row| row.id) != Some(input.api_key_id) {
                                    return Err(CreditAccountRepositoryError::ApiKeyNotFound(
                                        input.api_key_id,
                                    ));
                                }
                            }
                            let api_key_exists = diesel_async::RunQueryDsl::first::<i64>(
                                api_key::table
                                    .filter(api_key::dsl::id.eq(input.api_key_id))
                                    .select(api_key::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| {
                                db_error("find API key for CreditAccount create", source)
                            })?
                            .is_some();
                            if !api_key_exists {
                                return Err(CreditAccountRepositoryError::ApiKeyNotFound(
                                    input.api_key_id,
                                ));
                            }
                            let existing = diesel_async::RunQueryDsl::first::<i64>(
                                credit_account::table
                                    .filter(credit_account::dsl::api_key_id.eq(input.api_key_id))
                                    .select(credit_account::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("find CreditAccount by API key", source))?;
                            if existing.is_some() {
                                return Err(CreditAccountRepositoryError::AccountAlreadyExists(
                                    input.api_key_id,
                                ));
                            }

                            let account = CreditAccountRow {
                                id: input.account_id,
                                api_key_id: input.api_key_id,
                                currency: input.currency,
                                status: CreditAccountStatus::Open,
                                revision: 0,
                                created_at: input.created_at,
                                updated_at: input.created_at,
                                closed_at: None,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_account::table)
                                    .values(CreditAccountRowDb::to_db(&account)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert CreditAccount", source))?;

                            if let Some(transaction_id) = opening_transaction_id {
                                let transaction = CreditTransactionRow {
                                    id: transaction_id,
                                    credit_account_id: input.account_id,
                                    kind: CreditTransactionKind::OpeningGrant,
                                    amount_picos: input.opening_amount_picos,
                                    operation_id: None,
                                    reason: None,
                                    request_record_id: None,
                                    replenishment_cycle_id: None,
                                    created_at: input.created_at,
                                };
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(credit_transaction::table)
                                        .values(CreditTransactionRowDb::to_db(&transaction)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("insert opening CreditTransaction", source)
                                })?;
                            }

                            let projection = CreditBalanceProjectionRow {
                                credit_account_id: input.account_id,
                                revision: i64::from(opening_transaction_id.is_some()),
                                available_amount_picos: input.opening_amount_picos,
                                consumed_amount_picos: 0,
                                unknown_exposure_count: 0,
                                last_transaction_id: opening_transaction_id,
                                updated_at: input.created_at,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_balance_projection::table)
                                    .values(CreditBalanceProjectionRowDb::to_db(&projection)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert CreditBalanceProjection", source))?;
                            decode_account(account, projection)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load(
        database: &DatabaseRuntime,
        account_id: i64,
    ) -> Result<Option<CreditAccountSnapshot>, CreditAccountRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let account = diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
                            credit_account::table
                                .filter(credit_account::dsl::id.eq(account_id))
                                .select(CreditAccountRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load CreditAccount", source))?
                        .map(|row| row.from_db());
                        let Some(account) = account else {
                            return Ok(None);
                        };
                        let projection =
                            diesel_async::RunQueryDsl::first::<CreditBalanceProjectionRowDb>(
                                credit_balance_projection::table
                                    .filter(
                                        credit_balance_projection::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .select(CreditBalanceProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("load CreditAccount projection", source))?
                            .map(|row| row.from_db())
                            .ok_or_else(|| integrity("CreditAccount is missing its projection"))?;
                        decode_account(account, projection).map(Some)
                    })
                })
            })
            .await
    }

    pub async fn load_by_api_key(
        database: &DatabaseRuntime,
        api_key_id: i64,
    ) -> Result<Option<CreditAccountSnapshot>, CreditAccountRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let account = diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
                            credit_account::table
                                .filter(credit_account::dsl::api_key_id.eq(api_key_id))
                                .select(CreditAccountRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load CreditAccount by API key", source))?
                        .map(|row| row.from_db());
                        let Some(account) = account else {
                            return Ok(None);
                        };
                        let account_id = account.id;
                        let projection =
                            diesel_async::RunQueryDsl::first::<CreditBalanceProjectionRowDb>(
                                credit_balance_projection::table
                                    .filter(
                                        credit_balance_projection::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .select(CreditBalanceProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("load API key credit projection", source))?
                            .map(|row| row.from_db())
                            .ok_or_else(|| integrity("CreditAccount is missing its projection"))?;
                        decode_account(account, projection).map(Some)
                    })
                })
            })
            .await
    }

    /// Reads authoritative account/projection facts in account-ID keyset order.
    ///
    /// Runtime reconciliation must never use cache state as a source of monetary
    /// facts, so this query joins only the persisted aggregate and its projection.
    pub async fn list_runtime_snapshots(
        database: &DatabaseRuntime,
        after_account_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CreditAccountSnapshot>, CreditAccountRepositoryError> {
        if !(1..=CREDIT_RUNTIME_RECONCILIATION_PAGE_LIMIT).contains(&limit) {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "runtime reconciliation page limit must be between 1 and 500",
            ));
        }
        if after_account_id.is_some_and(|value| value <= 0) {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "runtime reconciliation cursor must be positive",
            ));
        }
        let after_account_id = after_account_id.unwrap_or(0);
        let limit = i64::try_from(limit).map_err(|_| {
            CreditAccountRepositoryError::InvalidInput(
                "runtime reconciliation page limit is invalid",
            )
        })?;
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let rows = diesel_async::RunQueryDsl::load::<(
                            CreditAccountRowDb,
                            CreditBalanceProjectionRowDb,
                        )>(
                            credit_account::table
                                .inner_join(credit_balance_projection::table)
                                .filter(credit_account::dsl::id.gt(after_account_id))
                                .order(credit_account::dsl::id.asc())
                                .limit(limit)
                                .select((
                                    CreditAccountRowDb::as_select(),
                                    CreditBalanceProjectionRowDb::as_select(),
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("list CreditAccount runtime snapshots", source)
                        })?;
                        rows.into_iter()
                            .map(|(account, projection)| {
                                decode_account(account.from_db(), projection.from_db())
                            })
                            .collect()
                    })
                })
            })
            .await
    }

    pub async fn close(
        database: &DatabaseRuntime,
        account_id: i64,
        closed_at: i64,
    ) -> Result<CreditAccountSnapshot, CreditAccountRepositoryError> {
        validate_positive_id(account_id, "account_id must be positive")?;
        validate_timestamp(closed_at)?;
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(ACCOUNT_LOCK_NAMESPACE, account_id)
                            );
                            let mut account = load_locked_account!(conn, backend, account_id);
                            let projection = load_projection_row!(conn, account_id);
                            if account.status == CreditAccountStatus::Open {
                                if closed_at < account.created_at {
                                    return Err(CreditAccountRepositoryError::InvalidInput(
                                        "closed_at precedes account creation",
                                    ));
                                }
                                account.status = CreditAccountStatus::Closed;
                                account.revision = account
                                    .revision
                                    .checked_add(1)
                                    .ok_or(CreditAmountError::ArithmeticOverflow)?;
                                account.updated_at = account.updated_at.max(closed_at);
                                account.closed_at = Some(account.updated_at);
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        credit_account::table
                                            .filter(credit_account::dsl::id.eq(account_id)),
                                    )
                                    .set((
                                        credit_account::dsl::status.eq(account.status),
                                        credit_account::dsl::revision.eq(account.revision),
                                        credit_account::dsl::updated_at.eq(account.updated_at),
                                        credit_account::dsl::closed_at.eq(account.closed_at),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("close CreditAccount", source))?;
                                if affected != 1 {
                                    return Err(integrity("CreditAccount close affected no row"));
                                }
                            }
                            decode_account(account, projection)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn change_currency(
        database: &DatabaseRuntime,
        account_id: i64,
        currency: AccountCurrency,
        expected_revision: i64,
        changed_at: i64,
    ) -> Result<CreditAccountSnapshot, CreditAccountRepositoryError> {
        validate_positive_id(account_id, "account_id must be positive")?;
        validate_timestamp(changed_at)?;
        if expected_revision < 0 {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "expected_revision must be non-negative",
            ));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(ACCOUNT_LOCK_NAMESPACE, account_id)
                            );
                            let mut account = load_locked_account!(conn, backend, account_id);
                            ensure_open(&account)?;
                            if account.revision != expected_revision {
                                return Err(
                                    CreditAccountRepositoryError::AccountRevisionConflict {
                                        expected: expected_revision,
                                        actual: account.revision,
                                    },
                                );
                            }
                            let projection = load_projection_row!(conn, account_id);
                            let transaction_count = diesel_async::RunQueryDsl::first::<i64>(
                                credit_transaction::table
                                    .filter(
                                        credit_transaction::dsl::credit_account_id.eq(account_id),
                                    )
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count CreditTransactions for currency change", source)
                            })?;
                            let settlement_count = diesel_async::RunQueryDsl::first::<i64>(
                                credit_settlement::table
                                    .filter(
                                        credit_settlement::dsl::credit_account_id.eq(account_id),
                                    )
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count CreditSettlements for currency change", source)
                            })?;
                            let cycle_count = diesel_async::RunQueryDsl::first::<i64>(
                                credit_replenishment_cycle::table
                                    .inner_join(credit_replenishment_plan::table)
                                    .filter(
                                        credit_replenishment_plan::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count replenishment cycles for currency change", source)
                            })?;
                            let active_plan_count = diesel_async::RunQueryDsl::first::<i64>(
                                credit_replenishment_plan::table
                                    .filter(
                                        credit_replenishment_plan::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .filter(credit_replenishment_plan::dsl::enabled.eq(true))
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count active replenishment plans", source)
                            })?;
                            if transaction_count != 0
                                || settlement_count != 0
                                || cycle_count != 0
                                || active_plan_count != 0
                                || projection.revision != 0
                                || projection.available_amount_picos != 0
                                || projection.consumed_amount_picos != 0
                                || projection.unknown_exposure_count != 0
                                || projection.last_transaction_id.is_some()
                            {
                                return Err(CreditAccountRepositoryError::CurrencyChangeBlocked);
                            }
                            if account.currency != currency {
                                account.revision = account
                                    .revision
                                    .checked_add(1)
                                    .ok_or(CreditAmountError::ArithmeticOverflow)?;
                                account.currency = currency;
                                account.updated_at = account.updated_at.max(changed_at);
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        credit_account::table
                                            .filter(credit_account::dsl::id.eq(account_id))
                                            .filter(
                                                credit_account::dsl::revision.eq(expected_revision),
                                            ),
                                    )
                                    .set((
                                        credit_account::dsl::currency.eq(account.currency),
                                        credit_account::dsl::revision.eq(account.revision),
                                        credit_account::dsl::updated_at.eq(account.updated_at),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("change CreditAccount currency", source)
                                })?;
                                if affected != 1 {
                                    return Err(integrity(
                                        "CreditAccount currency update affected no row",
                                    ));
                                }
                            }
                            decode_account(account, projection)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn list_transactions(
        database: &DatabaseRuntime,
        account_id: i64,
        cursor: Option<CreditTransactionCursor>,
        limit: usize,
    ) -> Result<CreditTransactionPage, CreditAccountRepositoryError> {
        if !(1..=MAX_PAGE_LIMIT).contains(&limit) {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "transaction page limit must be between 1 and 200",
            ));
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        if let Some(cursor) = cursor {
                            let exact = diesel_async::RunQueryDsl::first::<(i64, i64)>(
                                credit_transaction::table
                                    .filter(
                                        credit_transaction::dsl::credit_account_id.eq(account_id),
                                    )
                                    .filter(credit_transaction::dsl::id.eq(cursor.id))
                                    .filter(
                                        credit_transaction::dsl::created_at.eq(cursor.created_at),
                                    )
                                    .select((
                                        credit_transaction::dsl::created_at,
                                        credit_transaction::dsl::id,
                                    )),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| {
                                db_error("validate CreditTransaction cursor", source)
                            })?;
                            if exact.is_none() {
                                return Err(CreditAccountRepositoryError::CursorNotFound);
                            }
                        }
                        let mut query = credit_transaction::table
                            .filter(credit_transaction::dsl::credit_account_id.eq(account_id))
                            .into_boxed();
                        if let Some(cursor) = cursor {
                            query = query.filter(
                                credit_transaction::dsl::created_at
                                    .lt(cursor.created_at)
                                    .or(credit_transaction::dsl::created_at
                                        .eq(cursor.created_at)
                                        .and(credit_transaction::dsl::id.lt(cursor.id))),
                            );
                        }
                        let fetch_limit = i64::try_from(limit + 1).map_err(|_| {
                            CreditAccountRepositoryError::InvalidInput("page limit")
                        })?;
                        let rows = diesel_async::RunQueryDsl::load::<CreditTransactionRowDb>(
                            query
                                .order((
                                    credit_transaction::dsl::created_at.desc(),
                                    credit_transaction::dsl::id.desc(),
                                ))
                                .limit(fetch_limit)
                                .select(CreditTransactionRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("list CreditTransactions", source))?;
                        let has_more = rows.len() > limit;
                        let mut items = rows
                            .into_iter()
                            .take(limit)
                            .map(|row| decode_transaction(row.from_db()))
                            .collect::<Result<Vec<_>, _>>()?;
                        let next_cursor = has_more.then(|| items.last()).flatten().map(|item| {
                            CreditTransactionCursor {
                                created_at: item.created_at,
                                id: item.id,
                            }
                        });
                        Ok(CreditTransactionPage {
                            items: std::mem::take(&mut items),
                            next_cursor,
                        })
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::{Duration, NaiveDate};
    use diesel::connection::SimpleConnection;
    use futures::future::join_all;

    use super::*;
    use crate::{
        config::DatabaseIoConfig,
        database::{TestDatabase, startup::StartupDatabaseBackend},
    };

    async fn sqlite_database(name: &str, pool_size: u32) -> TestDatabase {
        TestDatabase::new_sqlite(name, pool_size, DatabaseIoConfig::default()).await
    }

    async fn insert_api_key(database: &TestDatabase, id: i64) {
        database
            .execute_unbounded_fixture_batch(format!(
                "INSERT INTO api_key (
                    id, api_key_hash, key_prefix, key_last4, name, default_action,
                    is_enabled, created_at, updated_at
                 ) VALUES (
                    {id}, 'hash-{id}', 'cyde', 'last', 'credit-{id}', 'ALLOW',
                    TRUE, 100, 100
                 )"
            ))
            .await;
    }

    async fn create_account(
        database: &TestDatabase,
        account_id: i64,
        api_key_id: i64,
        currency: AccountCurrency,
        opening_amount_picos: i64,
    ) -> CreditAccountSnapshot {
        CreditAccountRepository::create(
            database.runtime().as_ref(),
            CreateCreditAccountInput {
                account_id,
                api_key_id,
                currency,
                opening_amount_picos,
                created_at: 100,
            },
        )
        .await
        .expect("credit account should create")
    }

    fn adjustment(
        account_id: i64,
        operation_id: u128,
        operation: CreditAdjustmentOperation,
        amount_micros: i64,
        created_at: i64,
    ) -> ManagerAdjustmentInput {
        ManagerAdjustmentInput {
            account_id,
            operation_id: Uuid::from_u128(operation_id),
            operation,
            amount: ManagerAmountMicros::try_new(amount_micros).unwrap(),
            reason: " repository test adjustment ".to_string(),
            created_at,
        }
    }

    async fn insert_plan_cycle(
        database: &TestDatabase,
        account_id: i64,
        plan_id: i64,
        version_id: i64,
        cycle_id: i64,
        grant: i64,
    ) {
        database
            .execute_unbounded_fixture_batch(format!(
                "INSERT INTO credit_replenishment_plan (
                    id, credit_account_id, revision, enabled, next_scheduled_at,
                    created_at, updated_at
                 ) VALUES ({plan_id}, {account_id}, 1, TRUE, 200, 100, 100);
                 INSERT INTO credit_replenishment_plan_version (
                    id, plan_id, version, mode, amount_picos, cap_amount_picos,
                    interval_kind, timezone, effective_from, created_at
                 ) VALUES (
                    {version_id}, {plan_id}, 1, 'FIXED_GRANT', {grant}, {grant},
                    'DAILY', 'UTC', 100, 100
                 );
                 INSERT INTO credit_replenishment_cycle (
                    id, plan_id, plan_version_id, local_cycle_key, scheduled_at,
                    balance_before_picos, balance_after_picos,
                    granted_amount_picos, created_at
                 ) VALUES (
                    {cycle_id}, {plan_id}, {version_id}, 'DAILY:2026-08-25', 200,
                    20000000, {after}, {grant}, 200
                 )",
                after = 20_000_000_i64.checked_add(grant).unwrap()
            ))
            .await;
    }

    async fn insert_settlement_sources(
        database: &TestDatabase,
        request_record_id: i64,
        cost_fact_id: i64,
        source_amount_picos: i64,
        rating_status: &str,
        fx_observation_id: i64,
        fx_fact_id: i64,
    ) {
        database
            .insert_request_record_fixture(request_record_id)
            .await;
        let (calculated_currency, calculated_amount, known_currency, known_amount) =
            match rating_status {
                "RATED" => (
                    "'USD'",
                    source_amount_picos.to_string(),
                    "NULL",
                    "NULL".into(),
                ),
                "PARTIALLY_RATED" => (
                    "NULL",
                    "NULL".into(),
                    "'USD'",
                    source_amount_picos.to_string(),
                ),
                _ => ("NULL", "NULL".into(), "NULL", "NULL".into()),
            };
        database
            .execute_unbounded_fixture_batch(format!(
                "INSERT INTO cost_fact (
                    id, request_record_id, billing_mode, status, pricing_at,
                    schema_version, engine_version, input_fingerprint,
                    version_currency_code, calculated_currency_code,
                    calculated_amount_picos, known_subtotal_currency_code,
                    known_subtotal_amount_picos, created_at
                 ) VALUES (
                    {cost_fact_id}, {request_record_id}, 'METERED', '{rating_status}', 150,
                    2, 1, '{cost_fact_id:064x}', 'USD', {calculated_currency},
                    {calculated_amount}, {known_currency}, {known_amount}, 160
                 );
                 INSERT INTO fx_rate_observation (
                    id, kind, provider, provider_date, published_at, fetched_at,
                    effective_at, server_local_date, fingerprint, raw_sha256,
                    manual_reason, created_at
                 ) VALUES (
                    {fx_observation_id}, 'AUTOMATIC', 'ECB', '2026-08-25', 120, 120,
                    120, '2026-08-25', '{fx_observation_id:064x}', NULL, NULL, 120
                 );
                 INSERT INTO fx_rate_fact (
                    id, observation_id, base_currency, quote_currency,
                    rate_numerator, rate_denominator, derivation,
                    parent_fact_id_a, parent_fact_id_b, provider_date,
                    published_at, effective_at, fingerprint, created_at
                 ) VALUES (
                    {fx_fact_id}, {fx_observation_id}, 'USD', 'CNY', 7, 1, 'DIRECT',
                    NULL, NULL, '2026-08-25', 120, 120, '{fx_fact_id:064x}', 120
                 )"
            ))
            .await;
    }

    fn settled_input(
        request_record_id: i64,
        cost_fact_id: i64,
        account_id: i64,
        fx_fact_id: i64,
        source_amount_picos: i64,
        converted_amount_picos: i64,
        created_at: i64,
    ) -> CreditSettlementInput {
        CreditSettlementInput {
            request_record_id,
            cost_fact_id,
            account_id,
            fx_rate_fact_id: fx_fact_id,
            status: CreditSettlementStatus::Settled,
            source_currency: Some("USD".to_string()),
            source_amount_picos: Some(source_amount_picos),
            account_currency: AccountCurrency::Cny,
            converted_amount_picos: Some(converted_amount_picos),
            unknown_exposure_delta: 0,
            failure_reason: None,
            created_at,
        }
    }

    fn execute_startup(database: &TestDatabase, sql: &str) -> Result<(), diesel::result::Error> {
        let mut connection = database.startup_connection();
        match connection.backend_mut() {
            StartupDatabaseBackend::Postgres(connection) => connection.batch_execute(sql),
            StartupDatabaseBackend::Sqlite(connection) => connection.batch_execute(sql),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sqlite_account_adjustment_noop_close_overflow_and_keyset_matrix() {
        let database = sqlite_database("credit-adjustment.sqlite", 8).await;
        insert_api_key(&database, 1).await;
        insert_api_key(&database, 2).await;
        let account = create_account(&database, 10, 1, AccountCurrency::Usd, 5_000_000).await;
        assert_eq!(account.projection.revision, 1);
        assert_eq!(account.projection.available_amount_picos, 5_000_000);
        let second = create_account(&database, 20, 2, AccountCurrency::Usd, 0).await;
        assert_eq!(second.projection.revision, 0);
        assert!(second.projection.last_transaction_id.is_none());

        let add = adjustment(10, 1, CreditAdjustmentOperation::Add, 1, 200);
        let added = CreditAccountRepository::adjust(database.runtime().as_ref(), add.clone())
            .await
            .unwrap();
        assert!(added.created);
        assert_eq!(added.projection.available_amount_picos, 6_000_000);
        assert_eq!(added.projection.revision, 2);
        let replay = CreditAccountRepository::adjust(database.runtime().as_ref(), add.clone())
            .await
            .unwrap();
        assert!(!replay.created);
        assert_eq!(replay.receipt, added.receipt);
        assert_eq!(replay.transaction, added.transaction);

        let conflict = CreditAccountRepository::adjust(
            database.runtime().as_ref(),
            adjustment(20, 1, CreditAdjustmentOperation::Add, 1, 200),
        )
        .await
        .unwrap_err();
        assert!(matches!(
            conflict,
            CreditAccountRepositoryError::OperationConflict(_)
        ));

        let deducted = CreditAccountRepository::adjust(
            database.runtime().as_ref(),
            adjustment(10, 2, CreditAdjustmentOperation::Deduct, 8, 201),
        )
        .await
        .unwrap();
        assert_eq!(deducted.projection.available_amount_picos, -2_000_000);
        assert_eq!(deducted.projection.consumed_amount_picos, 0);
        let set_zero = CreditAccountRepository::adjust(
            database.runtime().as_ref(),
            adjustment(10, 3, CreditAdjustmentOperation::SetTo, 0, 202),
        )
        .await
        .unwrap();
        assert_eq!(set_zero.transaction.unwrap().amount_picos, 2_000_000);
        let noop = CreditAccountRepository::adjust(
            database.runtime().as_ref(),
            adjustment(10, 4, CreditAdjustmentOperation::SetTo, 0, 203),
        )
        .await
        .unwrap();
        assert!(noop.transaction.is_none());
        assert_eq!(noop.receipt.projection_revision, 4);

        let first_page =
            CreditAccountRepository::list_transactions(database.runtime().as_ref(), 10, None, 2)
                .await
                .unwrap();
        assert_eq!(first_page.items.len(), 2);
        let second_page = CreditAccountRepository::list_transactions(
            database.runtime().as_ref(),
            10,
            first_page.next_cursor,
            2,
        )
        .await
        .unwrap();
        assert_eq!(second_page.items.len(), 2);
        assert!(matches!(
            CreditAccountRepository::list_transactions(
                database.runtime().as_ref(),
                10,
                Some(CreditTransactionCursor {
                    created_at: 999,
                    id: 999,
                }),
                10,
            )
            .await,
            Err(CreditAccountRepositoryError::CursorNotFound)
        ));

        let closed = CreditAccountRepository::close(database.runtime().as_ref(), 10, 300)
            .await
            .unwrap();
        assert_eq!(closed.status, CreditAccountStatus::Closed);
        assert!(matches!(
            CreditAccountRepository::adjust(
                database.runtime().as_ref(),
                adjustment(10, 5, CreditAdjustmentOperation::Add, 1, 301),
            )
            .await,
            Err(CreditAccountRepositoryError::AccountClosed(10))
        ));

        insert_api_key(&database, 3).await;
        create_account(&database, 30, 3, AccountCurrency::Usd, i64::MAX).await;
        assert!(matches!(
            CreditAccountRepository::adjust(
                database.runtime().as_ref(),
                adjustment(30, 6, CreditAdjustmentOperation::Add, 1, 200),
            )
            .await,
            Err(CreditAccountRepositoryError::Amount(
                CreditAmountError::ArithmeticOverflow
            ))
        ));
        assert_eq!(
            CreditAccountRepository::load(database.runtime().as_ref(), 30)
                .await
                .unwrap()
                .unwrap()
                .projection
                .revision,
            1
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sqlite_periodic_and_settlement_idempotency_currency_and_rollback_matrix() {
        let database = sqlite_database("credit-settlement.sqlite", 12).await;
        insert_api_key(&database, 1).await;
        create_account(&database, 10, 1, AccountCurrency::Cny, 20_000_000).await;
        insert_plan_cycle(&database, 10, 20, 21, 22, 5_000_000).await;
        let periodic = PeriodicGrantInput {
            account_id: 10,
            replenishment_cycle_id: 22,
            amount_picos: 5_000_000,
            created_at: 200,
        };
        assert!(
            CreditAccountRepository::append_periodic_grant_for_test(
                database.runtime().as_ref(),
                periodic.clone(),
            )
            .await
            .unwrap()
            .created
        );
        assert!(
            !CreditAccountRepository::append_periodic_grant_for_test(
                database.runtime().as_ref(),
                periodic.clone(),
            )
            .await
            .unwrap()
            .created
        );
        let mut conflicting_periodic = periodic;
        conflicting_periodic.amount_picos = 4_000_000;
        assert!(matches!(
            CreditAccountRepository::append_periodic_grant_for_test(
                database.runtime().as_ref(),
                conflicting_periodic,
            )
            .await,
            Err(CreditAccountRepositoryError::CycleConflict(22))
        ));

        insert_settlement_sources(&database, 31, 32, 4_000_000, "RATED", 33, 34).await;
        let settlement = settled_input(31, 32, 10, 34, 4_000_000, 3_000_000, 300);
        let rolled_back = CreditAccountRepository::settle_with_failpoint(
            database.runtime().as_ref(),
            settlement.clone(),
            CreditRepositoryFailpoint::AfterTransactionInsert,
        )
        .await;
        assert!(matches!(
            rolled_back,
            Err(CreditAccountRepositoryError::InjectedFailure)
        ));
        let rolled_back = CreditAccountRepository::settle_with_failpoint(
            database.runtime().as_ref(),
            settlement.clone(),
            CreditRepositoryFailpoint::AfterSettlementInsert,
        )
        .await;
        assert!(matches!(
            rolled_back,
            Err(CreditAccountRepositoryError::InjectedFailure)
        ));
        assert!(
            CreditAccountRepository::load_settlement_by_request(database.runtime().as_ref(), 31,)
                .await
                .unwrap()
                .is_none()
        );

        let settled =
            CreditAccountRepository::settle(database.runtime().as_ref(), settlement.clone())
                .await
                .unwrap();
        assert!(settled.created);
        assert_eq!(settled.transaction.unwrap().amount_picos, -3_000_000);
        assert_eq!(settled.projection.available_amount_picos, 22_000_000);
        assert_eq!(settled.projection.consumed_amount_picos, 3_000_000);
        assert!(
            execute_startup(
                &database,
                &format!(
                    "UPDATE credit_settlement SET failure_reason = 'CORRUPT' WHERE id = {}",
                    settled.settlement.id
                ),
            )
            .is_err()
        );
        assert!(
            execute_startup(
                &database,
                &format!(
                    "DELETE FROM credit_settlement WHERE id = {}",
                    settled.settlement.id
                ),
            )
            .is_err()
        );
        let replay =
            CreditAccountRepository::settle(database.runtime().as_ref(), settlement.clone())
                .await
                .unwrap();
        assert!(!replay.created);
        assert_eq!(replay.settlement, settled.settlement);
        let mut conflict = settlement.clone();
        conflict.converted_amount_picos = Some(2_000_000);
        assert!(matches!(
            CreditAccountRepository::settle(database.runtime().as_ref(), conflict).await,
            Err(CreditAccountRepositoryError::SettlementConflict(31))
        ));
        let mut mismatch = settlement;
        mismatch.request_record_id = 41;
        mismatch.cost_fact_id = 42;
        mismatch.account_currency = AccountCurrency::Usd;
        assert!(matches!(
            CreditAccountRepository::settle(database.runtime().as_ref(), mismatch).await,
            Err(CreditAccountRepositoryError::CurrencyMismatch)
        ));

        insert_settlement_sources(&database, 41, 42, 0, "RATED", 43, 44).await;
        let zero = settled_input(41, 42, 10, 44, 0, 0, 301);
        let zero = CreditAccountRepository::settle(database.runtime().as_ref(), zero)
            .await
            .unwrap();
        assert!(zero.transaction.is_none());
        assert_eq!(
            zero.projection.revision,
            settled.projection.revision + 1,
            "a zero-debit settlement advances the projection revision without inventing a transaction"
        );

        insert_settlement_sources(&database, 51, 52, 2_000_000, "PARTIALLY_RATED", 53, 54).await;
        let partial = CreditSettlementInput {
            status: CreditSettlementStatus::PartiallySettled,
            unknown_exposure_delta: 1,
            ..settled_input(51, 52, 10, 54, 2_000_000, 1_000_000, 302)
        };
        let partial = CreditAccountRepository::settle(database.runtime().as_ref(), partial)
            .await
            .unwrap();
        assert_eq!(partial.projection.unknown_exposure_count, 1);
        assert_eq!(partial.projection.consumed_amount_picos, 4_000_000);
    }

    async fn insert_scale_ledger(
        database: &TestDatabase,
        account_id: i64,
        plan_id: i64,
        version_id: i64,
        count: usize,
        id_base: i64,
    ) {
        let mut sql = format!(
            "INSERT INTO credit_replenishment_plan (
                id, credit_account_id, revision, enabled, created_at, updated_at
             ) VALUES ({plan_id}, {account_id}, 1, TRUE, 100, 100);
             INSERT INTO credit_replenishment_plan_version (
                id, plan_id, version, mode, amount_picos, cap_amount_picos,
                interval_kind, timezone, effective_from, created_at
             ) VALUES (
                {version_id}, {plan_id}, 1, 'FIXED_GRANT', 1, 1,
                'DAILY', 'UTC', 100, 100
             );"
        );
        let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        for ordinal in 0..count {
            let cycle_id = id_base + i64::try_from(ordinal).unwrap() * 2;
            let transaction_id = cycle_id + 1;
            let date = start + Duration::days(i64::try_from(ordinal).unwrap());
            let created_at = 200 + i64::try_from(ordinal).unwrap();
            let balance_before = i64::try_from(ordinal).unwrap();
            let balance_after = balance_before + 1;
            sql.push_str(&format!(
                "INSERT INTO credit_replenishment_cycle (
                    id, plan_id, plan_version_id, local_cycle_key, scheduled_at,
                    balance_before_picos, balance_after_picos,
                    granted_amount_picos, created_at
                 ) VALUES (
                    {cycle_id}, {plan_id}, {version_id}, 'DAILY:{date}',
                    {created_at}, {balance_before}, {balance_after}, 1, {created_at}
                 );
                 INSERT INTO credit_transaction (
                    id, credit_account_id, kind, amount_picos,
                    replenishment_cycle_id, created_at
                 ) VALUES (
                    {transaction_id}, {account_id}, 'PERIODIC_GRANT', 1,
                    {cycle_id}, {created_at}
                 );"
            ));
        }
        database.execute_unbounded_fixture_batch(sql).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sqlite_rebuild_100_and_1000_repairs_corruption_missing_tail_and_is_byte_stable() {
        let database = sqlite_database("credit-rebuild.sqlite", 8).await;
        insert_api_key(&database, 1).await;
        insert_api_key(&database, 2).await;
        create_account(&database, 10, 1, AccountCurrency::Usd, 0).await;
        create_account(&database, 20, 2, AccountCurrency::Usd, 0).await;
        insert_scale_ledger(&database, 10, 30, 31, 100, 1_000).await;
        insert_scale_ledger(&database, 20, 40, 41, 1_000, 10_000).await;

        for (account_id, expected_count) in [(10, 100_i64), (20, 1_000_i64)] {
            let missing_tail =
                CreditAccountRepository::audit_projection(database.runtime().as_ref(), account_id)
                    .await
                    .unwrap();
            assert!(!missing_tail.consistent);
            assert_eq!(missing_tail.expected.revision, expected_count);
            let rebuild_started = std::time::Instant::now();
            let rebuilt = CreditAccountRepository::rebuild_projection(
                database.runtime().as_ref(),
                account_id,
            )
            .await
            .unwrap();
            assert!(!rebuilt.consistent);
            assert_eq!(rebuilt.expected.available_amount_picos, expected_count);
            if expected_count == 1_000 {
                eprintln!(
                    "R7.6 performance: fixture=1000 credit transactions rebuild; elapsed_ms={}; query_count={}; peak_rss_kib={}",
                    rebuild_started.elapsed().as_millis(),
                    CREDIT_PROJECTION_REBUILD_SQLITE_STATEMENT_COUNT,
                    crate::database::test_support::process_peak_resident_kib().unwrap_or(0),
                );
            }
            let audit =
                CreditAccountRepository::audit_projection(database.runtime().as_ref(), account_id)
                    .await
                    .unwrap();
            assert!(audit.consistent);
            assert_eq!(audit.stored, rebuilt.expected);

            execute_startup(
                &database,
                &format!(
                    "UPDATE credit_balance_projection
                     SET available_amount_picos = available_amount_picos + 7
                     WHERE credit_account_id = {account_id}"
                ),
            )
            .unwrap();
            assert!(
                !CreditAccountRepository::audit_projection(
                    database.runtime().as_ref(),
                    account_id,
                )
                .await
                .unwrap()
                .consistent
            );
            assert!(matches!(
                CreditAccountRepository::rebuild_projection_with_failpoint(
                    database.runtime().as_ref(),
                    account_id,
                    CreditRepositoryFailpoint::BeforeProjectionReplace,
                )
                .await,
                Err(CreditAccountRepositoryError::InjectedFailure)
            ));
            let repaired = CreditAccountRepository::rebuild_projection(
                database.runtime().as_ref(),
                account_id,
            )
            .await
            .unwrap();
            assert!(!repaired.consistent);
            let byte_stable = CreditAccountRepository::rebuild_projection(
                database.runtime().as_ref(),
                account_id,
            )
            .await
            .unwrap();
            assert!(byte_stable.consistent);
            assert_eq!(byte_stable.stored, byte_stable.expected);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sqlite_rebuild_uses_checked_i128_and_rejects_an_i64_projection_overflow() {
        let database = sqlite_database("credit-rebuild-overflow.sqlite", 4).await;
        insert_api_key(&database, 1).await;
        create_account(&database, 10, 1, AccountCurrency::Usd, 0).await;
        database
            .execute_unbounded_fixture_batch(format!(
                "INSERT INTO credit_replenishment_plan (
                    id, credit_account_id, revision, enabled, created_at, updated_at
                 ) VALUES (20, 10, 1, TRUE, 100, 100);
                 INSERT INTO credit_replenishment_plan_version (
                    id, plan_id, version, mode, amount_picos, cap_amount_picos,
                    interval_kind, timezone, effective_from, created_at
                 ) VALUES (
                    21, 20, 1, 'FIXED_GRANT', {max}, {max},
                    'DAILY', 'UTC', 100, 100
                 );
                 INSERT INTO credit_replenishment_cycle (
                    id, plan_id, plan_version_id, local_cycle_key, scheduled_at,
                    balance_before_picos, balance_after_picos,
                    granted_amount_picos, created_at
                 ) VALUES
                    (22, 20, 21, 'DAILY:2026-08-25', 200, 0, {max}, {max}, 200),
                    (23, 20, 21, 'DAILY:2026-08-26', 201, {max}, {min}, 1, 201);
                 INSERT INTO credit_transaction (
                    id, credit_account_id, kind, amount_picos,
                    replenishment_cycle_id, created_at
                 ) VALUES
                    (24, 10, 'PERIODIC_GRANT', {max}, 22, 200),
                    (25, 10, 'PERIODIC_GRANT', 1, 23, 201);",
                max = i64::MAX,
                min = i64::MIN,
            ))
            .await;
        assert!(matches!(
            CreditAccountRepository::rebuild_projection(database.runtime().as_ref(), 10).await,
            Err(CreditAccountRepositoryError::Amount(
                CreditAmountError::ArithmeticOverflow
            ))
        ));
        let account = CreditAccountRepository::load(database.runtime().as_ref(), 10)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(account.projection.revision, 0);
        assert_eq!(account.projection.available_amount_picos, 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn sqlite_fifty_concurrent_adjustments_and_settlement_replays_have_no_lost_update() {
        let database = sqlite_database("credit-concurrency.sqlite", 64).await;
        insert_api_key(&database, 1).await;
        create_account(&database, 10, 1, AccountCurrency::Cny, 100_000_000).await;
        let runtime = database.runtime();
        let adjustments = (1_u128..=50)
            .map(|operation_id| {
                let runtime = Arc::clone(&runtime);
                tokio::spawn(async move {
                    CreditAccountRepository::adjust(
                        runtime.as_ref(),
                        adjustment(10, operation_id, CreditAdjustmentOperation::Add, 1, 200),
                    )
                    .await
                })
            })
            .collect::<Vec<_>>();
        for result in join_all(adjustments).await {
            assert!(result.unwrap().unwrap().created);
        }
        let after_adjustments = CreditAccountRepository::load(runtime.as_ref(), 10)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after_adjustments.projection.revision, 51);
        assert_eq!(
            after_adjustments.projection.available_amount_picos,
            150_000_000
        );

        insert_settlement_sources(&database, 61, 62, 10_000_000, "RATED", 63, 64).await;
        let settlement = settled_input(61, 62, 10, 64, 10_000_000, 5_000_000, 300);
        let settlements = (0..50)
            .map(|_| {
                let runtime = Arc::clone(&runtime);
                let settlement = settlement.clone();
                tokio::spawn(async move {
                    CreditAccountRepository::settle(runtime.as_ref(), settlement).await
                })
            })
            .collect::<Vec<_>>();
        let mut created = 0;
        let mut settlement_ids = std::collections::BTreeSet::new();
        for result in join_all(settlements).await {
            let result = result.unwrap().unwrap();
            created += usize::from(result.created);
            settlement_ids.insert(result.settlement.id);
        }
        assert_eq!(created, 1);
        assert_eq!(settlement_ids.len(), 1);
        let final_account = CreditAccountRepository::load(runtime.as_ref(), 10)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(final_account.projection.revision, 52);
        assert_eq!(final_account.projection.available_amount_picos, 145_000_000);
        assert_eq!(final_account.projection.consumed_amount_picos, 5_000_000);
        assert!(
            CreditAccountRepository::audit_projection(runtime.as_ref(), 10)
                .await
                .unwrap()
                .consistent
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sqlite_failpoints_and_append_only_guards_preserve_the_ledger() {
        let database = sqlite_database("credit-rollback.sqlite", 8).await;
        insert_api_key(&database, 1).await;
        create_account(&database, 10, 1, AccountCurrency::Usd, 0).await;
        let failed = CreditAccountRepository::adjust_with_failpoint(
            database.runtime().as_ref(),
            adjustment(10, 1, CreditAdjustmentOperation::Add, 1, 200),
            CreditRepositoryFailpoint::AfterTransactionInsert,
        )
        .await;
        assert!(matches!(
            failed,
            Err(CreditAccountRepositoryError::InjectedFailure)
        ));
        let account = CreditAccountRepository::load(database.runtime().as_ref(), 10)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(account.projection.revision, 0);
        assert!(
            CreditAccountRepository::list_transactions(database.runtime().as_ref(), 10, None, 50,)
                .await
                .unwrap()
                .items
                .is_empty()
        );

        let created = CreditAccountRepository::adjust(
            database.runtime().as_ref(),
            adjustment(10, 1, CreditAdjustmentOperation::Add, 1, 200),
        )
        .await
        .unwrap();
        let transaction_id = created.transaction.unwrap().id;
        assert!(
            execute_startup(
                &database,
                &format!(
                    "UPDATE credit_transaction SET amount_picos = 2 WHERE id = {transaction_id}"
                ),
            )
            .is_err()
        );
        assert!(
            execute_startup(
                &database,
                &format!("DELETE FROM credit_transaction WHERE id = {transaction_id}"),
            )
            .is_err()
        );
        assert!(
            execute_startup(
                &database,
                "UPDATE credit_operation_receipt SET reason = 'changed'",
            )
            .is_err()
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires dedicated PostgreSQL 17 database; executed by Task 21"]
    async fn postgres17_credit_repository_parity_boundary() {
        let database_url = std::env::var("CYDER_R76_POSTGRES_MIGRATION_TEST_URL").expect(
            "CYDER_R76_POSTGRES_MIGRATION_TEST_URL must target the dedicated PG17 test database",
        );
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_r76_migration_test",
            "postgres",
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        insert_api_key(&database, 1).await;
        create_account(&database, 10, 1, AccountCurrency::Usd, 1_000_000).await;
        let adjusted = CreditAccountRepository::adjust(
            database.runtime().as_ref(),
            adjustment(10, 1, CreditAdjustmentOperation::Deduct, 2, 200),
        )
        .await
        .unwrap();
        assert_eq!(adjusted.projection.available_amount_picos, -1_000_000);
        assert!(
            CreditAccountRepository::audit_projection(database.runtime().as_ref(), 10)
                .await
                .unwrap()
                .consistent
        );
    }
}

impl CreditAccountRepository {
    pub async fn settle(
        database: &DatabaseRuntime,
        input: CreditSettlementInput,
    ) -> Result<AppendSettlementResult, CreditAccountRepositoryError> {
        Self::settle_with_failpoint(database, input, CreditRepositoryFailpoint::None).await
    }

    async fn settle_with_failpoint(
        database: &DatabaseRuntime,
        input: CreditSettlementInput,
        _failpoint: CreditRepositoryFailpoint,
    ) -> Result<AppendSettlementResult, CreditAccountRepositoryError> {
        let failure_reason = validate_settlement_input(&input)?;
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(REQUEST_LOCK_NAMESPACE, input.request_record_id)
                            );
                            let account = load_locked_account!(conn, backend, input.account_id);

                            let existing = diesel_async::RunQueryDsl::first::<CreditSettlementRowDb>(
                                credit_settlement::table
                                    .filter(
                                        credit_settlement::dsl::request_record_id
                                            .eq(input.request_record_id)
                                            .or(credit_settlement::dsl::cost_fact_id
                                                .eq(input.cost_fact_id)),
                                    )
                                    .select(CreditSettlementRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("find existing CreditSettlement", source))?
                            .map(|row| row.from_db());
                            if let Some(existing) = existing {
                                let settlement = decode_settlement(existing)?;
                                if !settlement_matches_input(
                                    &settlement,
                                    &input,
                                    &failure_reason,
                                ) {
                                    return Err(CreditAccountRepositoryError::SettlementConflict(
                                        input.request_record_id,
                                    ));
                                }
                                let transaction = match settlement.credit_transaction_id {
                                    Some(id) => Some(
                                        diesel_async::RunQueryDsl::first::<CreditTransactionRowDb>(
                                            credit_transaction::table
                                                .filter(credit_transaction::dsl::id.eq(id))
                                                .select(CreditTransactionRowDb::as_select()),
                                            &mut *conn,
                                        )
                                        .await
                                        .optional()
                                        .map_err(|source| db_error("load replayed COST_DEBIT", source))?
                                        .map(|row| decode_transaction(row.from_db()))
                                        .transpose()?
                                        .ok_or_else(|| integrity("settlement debit transaction is missing"))?,
                                    ),
                                    None => None,
                                };
                                return Ok(AppendSettlementResult {
                                    settlement,
                                    transaction,
                                    projection: decode_projection(load_projection_row!(
                                        conn,
                                        input.account_id
                                    ))?,
                                    created: false,
                                });
                            }

                            ensure_open(&account)?;
                            if account.currency != input.account_currency {
                                return Err(CreditAccountRepositoryError::CurrencyMismatch);
                            }
                            if input.created_at < account.created_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "settlement timestamp precedes account creation",
                                ));
                            }

                            let cost_identity = diesel_async::RunQueryDsl::first::<(
                                i64,
                                BillingMode,
                                String,
                                Option<String>,
                                Option<i64>,
                                Option<String>,
                                Option<i64>,
                            )>(
                                request_record::table
                                    .inner_join(
                                        cost_fact::table.on(
                                            cost_fact::dsl::request_record_id
                                                .eq(request_record::dsl::record_id),
                                        ),
                                    )
                                    .filter(
                                        request_record::dsl::record_id
                                            .eq(input.request_record_id),
                                    )
                                    .filter(cost_fact::dsl::id.eq(input.cost_fact_id))
                                    .select((
                                        request_record::dsl::api_key_id,
                                        cost_fact::dsl::billing_mode,
                                        cost_fact::dsl::status,
                                        cost_fact::dsl::calculated_currency_code,
                                        cost_fact::dsl::calculated_amount_picos,
                                        cost_fact::dsl::known_subtotal_currency_code,
                                        cost_fact::dsl::known_subtotal_amount_picos,
                                    )),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("load settlement RequestRecord/CostFact identity", source))?
                            .ok_or(CreditAccountRepositoryError::InvalidInput(
                                "RequestRecord and CostFact identity do not match",
                            ))?;
                            let (
                                request_api_key_id,
                                billing_mode,
                                rating_status,
                                calculated_currency,
                                calculated_amount,
                                known_currency,
                                known_amount,
                            ) = cost_identity;
                            if request_api_key_id != account.api_key_id
                                || billing_mode != BillingMode::Metered
                            {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "settlement account does not own the metered request",
                                ));
                            }
                            let expected_source = match rating_status.as_str() {
                                "RATED" => {
                                    if !matches!(
                                        input.status,
                                        CreditSettlementStatus::Settled
                                            | CreditSettlementStatus::Unsettled
                                    ) {
                                        return Err(CreditAccountRepositoryError::InvalidInput(
                                            "rated CostFact has incompatible settlement status",
                                        ));
                                    }
                                    (calculated_currency, calculated_amount)
                                }
                                "PARTIALLY_RATED" => {
                                    if !matches!(
                                        input.status,
                                        CreditSettlementStatus::PartiallySettled
                                            | CreditSettlementStatus::Unsettled
                                    ) {
                                        return Err(CreditAccountRepositoryError::InvalidInput(
                                            "partially rated CostFact has incompatible settlement status",
                                        ));
                                    }
                                    (known_currency, known_amount)
                                }
                                "UNRATED" | "RATING_FAILED" => {
                                    if input.status != CreditSettlementStatus::Unsettled {
                                        return Err(CreditAccountRepositoryError::InvalidInput(
                                            "unrated CostFact must create UNSETTLED",
                                        ));
                                    }
                                    (None, None)
                                }
                                _ => {
                                    return Err(CreditAccountRepositoryError::InvalidInput(
                                        "CostFact is not settleable",
                                    ));
                                }
                            };
                            if expected_source
                                != (input.source_currency.clone(), input.source_amount_picos)
                            {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "settlement source amount does not match CostFact",
                                ));
                            }

                            let fx_pair = diesel_async::RunQueryDsl::first::<(String, String)>(
                                fx_rate_fact::table
                                    .filter(fx_rate_fact::dsl::id.eq(input.fx_rate_fact_id))
                                    .select((
                                        fx_rate_fact::dsl::base_currency,
                                        fx_rate_fact::dsl::quote_currency,
                                    )),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("load settlement FxRateFact identity", source))?
                            .ok_or(CreditAccountRepositoryError::InvalidInput(
                                "FxRateFact does not exist",
                            ))?;
                            if let Some(source_currency) = &input.source_currency {
                                if source_currency != input.account_currency.as_str()
                                    && fx_pair
                                        != (
                                            source_currency.clone(),
                                            input.account_currency.as_str().to_string(),
                                        )
                                {
                                    return Err(CreditAccountRepositoryError::InvalidInput(
                                        "FxRateFact pair does not match settlement currencies",
                                    ));
                                }
                            }

                            let stored_projection = load_projection_row!(conn, input.account_id);
                            let stored_snapshot = decode_projection(stored_projection.clone())?;
                            if input.created_at < stored_snapshot.updated_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "settlement timestamp precedes the projection tail",
                                ));
                            }
                            let mut projection = stored_projection.clone();
                            let transaction = match input.converted_amount_picos {
                                Some(amount) if amount > 0 => {
                                    let transaction = CreditTransactionRow {
                                        id: ID_GENERATOR.generate_id(),
                                        credit_account_id: input.account_id,
                                        kind: CreditTransactionKind::CostDebit,
                                        amount_picos: amount
                                            .checked_neg()
                                            .ok_or(CreditAmountError::ArithmeticOverflow)?,
                                        operation_id: None,
                                        reason: None,
                                        request_record_id: Some(input.request_record_id),
                                        replenishment_cycle_id: None,
                                        created_at: input.created_at,
                                    };
                                    projection = apply_transaction_to_projection(
                                        projection,
                                        &transaction,
                                    )?;
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::insert_into(credit_transaction::table)
                                            .values(CreditTransactionRowDb::to_db(&transaction)),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| db_error("insert COST_DEBIT", source))?;
                                    #[cfg(test)]
                            if _failpoint == CreditRepositoryFailpoint::AfterTransactionInsert {
                                        return Err(CreditAccountRepositoryError::InjectedFailure);
                                    }
                                    Some(transaction)
                                }
                                Some(0) | None => None,
                                Some(_) => unreachable!("negative settlement amount was validated"),
                            };
                            if transaction.is_none() {
                                projection.revision = projection
                                    .revision
                                    .checked_add(1)
                                    .ok_or(CreditAmountError::ArithmeticOverflow)?;
                            }
                            projection.unknown_exposure_count = projection
                                .unknown_exposure_count
                                .checked_add(
                                    i64::try_from(input.unknown_exposure_delta)
                                        .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
                                )
                                .ok_or(CreditAmountError::ArithmeticOverflow)?;
                            projection.updated_at = projection.updated_at.max(input.created_at);

                            let settlement_row = CreditSettlementRow {
                                id: ID_GENERATOR.generate_id(),
                                request_record_id: input.request_record_id,
                                cost_fact_id: input.cost_fact_id,
                                credit_account_id: input.account_id,
                                fx_rate_fact_id: input.fx_rate_fact_id,
                                status: input.status,
                                source_currency: input.source_currency.clone(),
                                source_amount_picos: input.source_amount_picos,
                                account_currency: input.account_currency,
                                converted_amount_picos: input.converted_amount_picos,
                                credit_transaction_id: transaction.as_ref().map(|value| value.id),
                                unknown_exposure_delta: i64::try_from(
                                    input.unknown_exposure_delta,
                                )
                                .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
                                failure_reason: failure_reason.clone(),
                                created_at: input.created_at,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_settlement::table)
                                    .values(CreditSettlementRowDb::to_db(&settlement_row)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert CreditSettlement", source))?;
                            #[cfg(test)]
                            if _failpoint == CreditRepositoryFailpoint::AfterSettlementInsert {
                                return Err(CreditAccountRepositoryError::InjectedFailure);
                            }
                            replace_projection!(conn, &projection);
                            Ok(AppendSettlementResult {
                                settlement: decode_settlement(settlement_row)?,
                                transaction: transaction.map(decode_transaction).transpose()?,
                                projection: decode_projection(projection)?,
                                created: true,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load_settlement_by_request(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Option<PersistedCreditSettlement>, CreditAccountRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<CreditSettlementRowDb>(
                            credit_settlement::table
                                .filter(
                                    credit_settlement::dsl::request_record_id.eq(request_record_id),
                                )
                                .select(CreditSettlementRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load CreditSettlement", source))?
                        .map(|row| decode_settlement(row.from_db()))
                        .transpose()
                    })
                })
            })
            .await
    }
}

impl CreditAccountRepository {
    pub async fn audit_projection(
        database: &DatabaseRuntime,
        account_id: i64,
    ) -> Result<CreditProjectionAudit, CreditAccountRepositoryError> {
        validate_positive_id(account_id, "account_id must be positive")?;
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    credit_snapshot_transaction!(connection as conn, {
                        let account = diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
                            credit_account::table
                                .filter(credit_account::dsl::id.eq(account_id))
                                .select(CreditAccountRowDb::as_select()),
                            &mut *conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("audit CreditAccount", source))?
                        .map(|row| row.from_db())
                        .ok_or(CreditAccountRepositoryError::AccountNotFound(account_id))?;
                        let transactions =
                            diesel_async::RunQueryDsl::load::<CreditTransactionRowDb>(
                                credit_transaction::table
                                    .filter(
                                        credit_transaction::dsl::credit_account_id.eq(account_id),
                                    )
                                    .order((
                                        credit_transaction::dsl::created_at.asc(),
                                        credit_transaction::dsl::id.asc(),
                                    ))
                                    .select(CreditTransactionRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("audit CreditTransactions", source))?
                            .into_iter()
                            .map(|row| row.from_db())
                            .collect::<Vec<_>>();
                        let settlements = diesel_async::RunQueryDsl::load::<CreditSettlementRowDb>(
                            credit_settlement::table
                                .filter(credit_settlement::dsl::credit_account_id.eq(account_id))
                                .order((
                                    credit_settlement::dsl::created_at.asc(),
                                    credit_settlement::dsl::id.asc(),
                                ))
                                .select(CreditSettlementRowDb::as_select()),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("audit CreditSettlements", source))?
                        .into_iter()
                        .map(|row| row.from_db())
                        .collect::<Vec<_>>();
                        let stored_row =
                            diesel_async::RunQueryDsl::first::<CreditBalanceProjectionRowDb>(
                                credit_balance_projection::table
                                    .filter(
                                        credit_balance_projection::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .select(CreditBalanceProjectionRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("audit CreditBalanceProjection", source))?
                            .map(|row| row.from_db())
                            .ok_or_else(|| integrity("CreditAccount is missing its projection"))?;
                        let expected_row =
                            replay_projection(&account, &transactions, &settlements)?;
                        let consistent = projection_rows_equal(&stored_row, &expected_row);
                        Ok(CreditProjectionAudit {
                            stored: decode_projection(stored_row)?,
                            expected: decode_projection(expected_row)?,
                            transaction_count: transactions.len(),
                            settlement_count: settlements.len(),
                            consistent,
                        })
                    })
                })
            })
            .await
    }

    pub async fn rebuild_projection(
        database: &DatabaseRuntime,
        account_id: i64,
    ) -> Result<CreditProjectionAudit, CreditAccountRepositoryError> {
        Self::rebuild_projection_with_failpoint(
            database,
            account_id,
            CreditRepositoryFailpoint::None,
        )
        .await
    }

    async fn rebuild_projection_with_failpoint(
        database: &DatabaseRuntime,
        account_id: i64,
        _failpoint: CreditRepositoryFailpoint,
    ) -> Result<CreditProjectionAudit, CreditAccountRepositoryError> {
        validate_positive_id(account_id, "account_id must be positive")?;
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(ACCOUNT_LOCK_NAMESPACE, account_id)
                            );
                            let account = load_locked_account!(conn, backend, account_id);
                            let stored_row = load_projection_row!(conn, account_id);
                            let transactions = diesel_async::RunQueryDsl::load::<
                                CreditTransactionRowDb,
                            >(
                                credit_transaction::table
                                    .filter(
                                        credit_transaction::dsl::credit_account_id.eq(account_id),
                                    )
                                    .order((
                                        credit_transaction::dsl::created_at.asc(),
                                        credit_transaction::dsl::id.asc(),
                                    ))
                                    .select(CreditTransactionRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("rebuild CreditTransactions", source))?
                            .into_iter()
                            .map(|row| row.from_db())
                            .collect::<Vec<_>>();
                            let settlements = diesel_async::RunQueryDsl::load::<
                                CreditSettlementRowDb,
                            >(
                                credit_settlement::table
                                    .filter(
                                        credit_settlement::dsl::credit_account_id.eq(account_id),
                                    )
                                    .order((
                                        credit_settlement::dsl::created_at.asc(),
                                        credit_settlement::dsl::id.asc(),
                                    ))
                                    .select(CreditSettlementRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("rebuild CreditSettlements", source))?
                            .into_iter()
                            .map(|row| row.from_db())
                            .collect::<Vec<_>>();
                            let rebuilt_row =
                                replay_projection(&account, &transactions, &settlements)?;
                            let was_consistent = projection_rows_equal(&stored_row, &rebuilt_row);
                            #[cfg(test)]
                            if _failpoint == CreditRepositoryFailpoint::BeforeProjectionReplace {
                                return Err(CreditAccountRepositoryError::InjectedFailure);
                            }
                            replace_projection!(conn, &rebuilt_row);
                            Ok(CreditProjectionAudit {
                                stored: decode_projection(stored_row)?,
                                expected: decode_projection(rebuilt_row)?,
                                transaction_count: transactions.len(),
                                settlement_count: settlements.len(),
                                consistent: was_consistent,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}

impl CreditAccountRepository {
    pub async fn adjust(
        database: &DatabaseRuntime,
        input: ManagerAdjustmentInput,
    ) -> Result<ManagerAdjustmentResult, CreditAccountRepositoryError> {
        Self::adjust_with_failpoint(database, input, CreditRepositoryFailpoint::None).await
    }

    async fn adjust_with_failpoint(
        database: &DatabaseRuntime,
        input: ManagerAdjustmentInput,
        _failpoint: CreditRepositoryFailpoint,
    ) -> Result<ManagerAdjustmentResult, CreditAccountRepositoryError> {
        validate_positive_id(input.account_id, "account_id must be positive")?;
        validate_timestamp(input.created_at)?;
        let reason = canonical_reason(&input.reason)?;
        let operation_id = input.operation_id.hyphenated().to_string();
        let fingerprint = operation_payload_fingerprint(
            input.account_id,
            input.operation,
            input.amount.get(),
            &reason,
        );
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                operation_advisory_key(input.operation_id)
                            );
                            let account = load_locked_account!(conn, backend, input.account_id);

                            let existing = diesel_async::RunQueryDsl::first::<
                                CreditOperationReceiptRowDb,
                            >(
                                credit_operation_receipt::table
                                    .filter(
                                        credit_operation_receipt::dsl::operation_id
                                            .eq(&operation_id),
                                    )
                                    .select(CreditOperationReceiptRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("find manager operation receipt", source))?
                            .map(|row| row.from_db());
                            if let Some(existing) = existing {
                                let receipt = decode_receipt(existing)?;
                                if receipt.payload_fingerprint != fingerprint {
                                    return Err(CreditAccountRepositoryError::OperationConflict(
                                        input.operation_id,
                                    ));
                                }
                                let transaction = match receipt.credit_transaction_id {
                                    Some(id) => Some(
                                        diesel_async::RunQueryDsl::first::<CreditTransactionRowDb>(
                                            credit_transaction::table
                                                .filter(credit_transaction::dsl::id.eq(id))
                                                .select(CreditTransactionRowDb::as_select()),
                                            &mut *conn,
                                        )
                                        .await
                                        .optional()
                                        .map_err(|source| {
                                            db_error("load replayed manager transaction", source)
                                        })?
                                        .map(|row| decode_transaction(row.from_db()))
                                        .transpose()?
                                        .ok_or_else(
                                            || {
                                                integrity(
                                                    "operation receipt transaction is missing",
                                                )
                                            },
                                        )?,
                                    ),
                                    None => None,
                                };
                                let projection = decode_projection(load_projection_row!(
                                    conn,
                                    input.account_id
                                ))?;
                                return Ok(ManagerAdjustmentResult {
                                    receipt,
                                    transaction,
                                    projection,
                                    created: false,
                                });
                            }

                            ensure_open(&account)?;
                            if input.created_at < account.created_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "operation timestamp precedes account creation",
                                ));
                            }
                            let stored_projection = load_projection_row!(conn, input.account_id);
                            let projection_snapshot = decode_projection(stored_projection.clone())?;
                            if input.created_at < projection_snapshot.updated_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "operation timestamp precedes the projection tail",
                                ));
                            }
                            let outcome = input
                                .operation
                                .apply(projection_snapshot.available_amount_picos, input.amount)?;
                            let transaction = if outcome.delta_picos == 0 {
                                None
                            } else {
                                let transaction = CreditTransactionRow {
                                    id: ID_GENERATOR.generate_id(),
                                    credit_account_id: input.account_id,
                                    kind: adjustment_kind(input.operation),
                                    amount_picos: outcome.delta_picos,
                                    operation_id: Some(operation_id.clone()),
                                    reason: Some(reason.clone()),
                                    request_record_id: None,
                                    replenishment_cycle_id: None,
                                    created_at: input.created_at,
                                };
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(credit_transaction::table)
                                        .values(CreditTransactionRowDb::to_db(&transaction)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("insert manager CreditTransaction", source)
                                })?;
                                #[cfg(test)]
                                if _failpoint == CreditRepositoryFailpoint::AfterTransactionInsert {
                                    return Err(CreditAccountRepositoryError::InjectedFailure);
                                }
                                Some(transaction)
                            };

                            let projection_row = match &transaction {
                                Some(transaction) => {
                                    let updated = apply_transaction_to_projection(
                                        stored_projection,
                                        transaction,
                                    )?;
                                    replace_projection!(conn, &updated);
                                    updated
                                }
                                None => stored_projection,
                            };
                            let receipt_row = CreditOperationReceiptRow {
                                operation_id: operation_id.clone(),
                                credit_account_id: input.account_id,
                                operation: adjustment_name(input.operation).to_string(),
                                amount_micros: input.amount.get(),
                                reason: reason.clone(),
                                payload_fingerprint: fingerprint.clone(),
                                credit_transaction_id: transaction.as_ref().map(|value| value.id),
                                resulting_available_amount_picos: outcome.resulting_amount_picos,
                                projection_revision: projection_row.revision,
                                created_at: input.created_at,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_operation_receipt::table)
                                    .values(CreditOperationReceiptRowDb::to_db(&receipt_row)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("insert manager operation receipt", source)
                            })?;

                            Ok(ManagerAdjustmentResult {
                                receipt: decode_receipt(receipt_row)?,
                                transaction: transaction.map(decode_transaction).transpose()?,
                                projection: decode_projection(projection_row)?,
                                created: true,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(test)]
    pub async fn append_periodic_grant_for_test(
        database: &DatabaseRuntime,
        input: PeriodicGrantInput,
    ) -> Result<AppendTransactionResult, CreditAccountRepositoryError> {
        validate_positive_id(input.account_id, "account_id must be positive")?;
        validate_positive_id(
            input.replenishment_cycle_id,
            "replenishment_cycle_id must be positive",
        )?;
        validate_timestamp(input.created_at)?;
        if input.amount_picos <= 0 {
            return Err(CreditAccountRepositoryError::Amount(
                CreditAmountError::EmptyTransaction,
            ));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(CYCLE_LOCK_NAMESPACE, input.replenishment_cycle_id)
                            );
                            let account = load_locked_account!(conn, backend, input.account_id);
                            ensure_open(&account)?;
                            if input.created_at < account.created_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "periodic grant timestamp precedes account creation",
                                ));
                            }
                            let cycle_owner = diesel_async::RunQueryDsl::first::<(i64, i64)>(
                                credit_replenishment_cycle::table
                                    .inner_join(
                                        credit_replenishment_plan::table
                                            .on(credit_replenishment_plan::dsl::id
                                                .eq(credit_replenishment_cycle::dsl::plan_id)),
                                    )
                                    .filter(
                                        credit_replenishment_cycle::dsl::id
                                            .eq(input.replenishment_cycle_id),
                                    )
                                    .select((
                                        credit_replenishment_plan::dsl::credit_account_id,
                                        credit_replenishment_cycle::dsl::granted_amount_picos,
                                    )),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| {
                                db_error("load replenishment cycle identity", source)
                            })?
                            .ok_or(
                                CreditAccountRepositoryError::InvalidInput(
                                    "replenishment cycle does not exist",
                                ),
                            )?;
                            if cycle_owner != (input.account_id, input.amount_picos) {
                                return Err(CreditAccountRepositoryError::CycleConflict(
                                    input.replenishment_cycle_id,
                                ));
                            }
                            let existing =
                                diesel_async::RunQueryDsl::first::<CreditTransactionRowDb>(
                                    credit_transaction::table
                                        .filter(
                                            credit_transaction::dsl::replenishment_cycle_id
                                                .eq(input.replenishment_cycle_id),
                                        )
                                        .select(CreditTransactionRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("find periodic CreditTransaction", source)
                                })?
                                .map(|row| row.from_db());
                            if let Some(existing) = existing {
                                if existing.credit_account_id != input.account_id
                                    || existing.kind != CreditTransactionKind::PeriodicGrant
                                    || existing.amount_picos != input.amount_picos
                                {
                                    return Err(CreditAccountRepositoryError::CycleConflict(
                                        input.replenishment_cycle_id,
                                    ));
                                }
                                return Ok(AppendTransactionResult {
                                    transaction: decode_transaction(existing)?,
                                    projection: decode_projection(load_projection_row!(
                                        conn,
                                        input.account_id
                                    ))?,
                                    created: false,
                                });
                            }
                            let transaction = CreditTransactionRow {
                                id: ID_GENERATOR.generate_id(),
                                credit_account_id: input.account_id,
                                kind: CreditTransactionKind::PeriodicGrant,
                                amount_picos: input.amount_picos,
                                operation_id: None,
                                reason: None,
                                request_record_id: None,
                                replenishment_cycle_id: Some(input.replenishment_cycle_id),
                                created_at: input.created_at,
                            };
                            let stored_projection = load_projection_row!(conn, input.account_id);
                            let stored_snapshot = decode_projection(stored_projection.clone())?;
                            if input.created_at < stored_snapshot.updated_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "periodic grant timestamp precedes the projection tail",
                                ));
                            }
                            let projection =
                                apply_transaction_to_projection(stored_projection, &transaction)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_transaction::table)
                                    .values(CreditTransactionRowDb::to_db(&transaction)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("insert periodic CreditTransaction", source)
                            })?;
                            replace_projection!(conn, &projection);
                            Ok(AppendTransactionResult {
                                transaction: decode_transaction(transaction)?,
                                projection: decode_projection(projection)?,
                                created: true,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}
