use super::*;
use cyder_domain::credit::{
    CreditLedgerEntry, CreditSettlementProjectionEntry, canonical_credit_reason,
    parse_credit_operation_id,
};

pub(super) fn validate_positive_id(
    value: i64,
    label: &'static str,
) -> Result<(), CreditAccountRepositoryError> {
    if value > 0 {
        Ok(())
    } else {
        Err(CreditAccountRepositoryError::InvalidInput(label))
    }
}

pub(super) fn validate_timestamp(value: i64) -> Result<(), CreditAccountRepositoryError> {
    if value >= 0 {
        Ok(())
    } else {
        Err(CreditAccountRepositoryError::InvalidInput(
            "timestamp must be non-negative",
        ))
    }
}

pub(super) fn adjustment_name(operation: CreditAdjustmentOperation) -> &'static str {
    match operation {
        CreditAdjustmentOperation::Add => "ADD",
        CreditAdjustmentOperation::Deduct => "DEDUCT",
        CreditAdjustmentOperation::SetTo => "SET_TO",
    }
}

pub(super) fn decode_adjustment(
    value: &str,
) -> Result<CreditAdjustmentOperation, CreditAccountRepositoryError> {
    match value {
        "ADD" => Ok(CreditAdjustmentOperation::Add),
        "DEDUCT" => Ok(CreditAdjustmentOperation::Deduct),
        "SET_TO" => Ok(CreditAdjustmentOperation::SetTo),
        _ => Err(integrity("unknown persisted manager adjustment operation")),
    }
}

pub(super) fn advisory_key(namespace: i64, identity: i64) -> i64 {
    namespace ^ identity.rotate_left(17)
}

pub(super) fn operation_advisory_key(operation_id: Uuid) -> i64 {
    let bytes = operation_id.as_bytes();
    let mut first = [0_u8; 8];
    first.copy_from_slice(&bytes[..8]);
    OPERATION_LOCK_NAMESPACE ^ i64::from_be_bytes(first)
}

pub(super) fn transaction_entry(
    row: &CreditTransactionRow,
) -> Result<CreditLedgerEntry, CreditAccountRepositoryError> {
    if row.id <= 0 || row.credit_account_id <= 0 {
        return Err(integrity("invalid persisted CreditTransaction identity"));
    }
    let manager_operation_id = row
        .manager_operation_id
        .as_deref()
        .map(parse_credit_operation_id)
        .transpose()?;
    let entry = CreditLedgerEntry {
        kind: row.kind,
        amount_picos: row.amount_picos,
        manager_operation_id,
        request_record_id: row.request_record_id,
        replenishment_cycle_id: row.replenishment_cycle_id,
        created_at: row.created_at,
    };
    entry.validate()?;
    Ok(entry)
}

pub(super) fn decode_transaction(
    row: CreditTransactionRow,
    reason: Option<String>,
) -> Result<PersistedCreditTransaction, CreditAccountRepositoryError> {
    transaction_entry(&row)?;
    match (&row.manager_operation_id, &reason) {
        (Some(_), Some(value)) if canonical_credit_reason(value)? == *value => {}
        (None, None) => {}
        _ => {
            return Err(integrity(
                "CreditTransaction manager reason projection has an invalid shape",
            ));
        }
    }
    Ok(PersistedCreditTransaction {
        id: row.id,
        credit_account_id: row.credit_account_id,
        kind: row.kind,
        amount_picos: row.amount_picos,
        manager_operation_id: row.manager_operation_id,
        reason,
        request_record_id: row.request_record_id,
        replenishment_cycle_id: row.replenishment_cycle_id,
        created_at: row.created_at,
    })
}

pub(super) fn decode_projection(
    row: CreditBalanceProjectionRow,
) -> Result<CreditProjectionSnapshot, CreditAccountRepositoryError> {
    let unknown_exposure_count = u64::try_from(row.unknown_exposure_count)
        .map_err(|_| integrity("negative persisted unknown exposure count"))?;
    if row.credit_account_id <= 0
        || row.revision < 0
        || row.consumed_amount_picos < 0
        || row.updated_at < 0
    {
        return Err(integrity("invalid persisted CreditBalanceProjection row"));
    }
    Ok(CreditProjectionSnapshot {
        credit_account_id: row.credit_account_id,
        revision: row.revision,
        available_amount_picos: row.available_amount_picos,
        consumed_amount_picos: row.consumed_amount_picos,
        unknown_exposure_count,
        updated_at: row.updated_at,
    })
}

pub(super) fn decode_account(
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
        currency: row.currency_code,
        status: row.status,
        revision: row.revision,
        created_at: row.created_at,
        updated_at: row.updated_at,
        closed_at: row.closed_at,
        projection: decode_projection(projection)?,
    })
}

pub(super) fn decode_receipt(
    row: CreditAdjustmentReceiptRow,
) -> Result<PersistedCreditAdjustmentReceipt, CreditAccountRepositoryError> {
    let operation_id = parse_credit_operation_id(&row.operation_id)?;
    let operation = decode_adjustment(&row.operation)?;
    let requested = ManagerAmountMicros::try_from_picos(row.requested_amount_picos)?;
    let reason = canonical_credit_reason(&row.reason)?;
    if row.credit_account_id <= 0
        || row.balance_revision < 0
        || row.created_at < 0
        || reason != row.reason
    {
        return Err(integrity("invalid persisted CreditAdjustmentReceipt row"));
    }
    let requested_amount_picos = requested.to_picos()?;
    let amount_shape_is_valid = match operation {
        CreditAdjustmentOperation::Add => {
            requested_amount_picos > 0 && row.applied_delta_picos == requested_amount_picos
        }
        CreditAdjustmentOperation::Deduct => {
            requested_amount_picos > 0
                && requested_amount_picos.checked_neg() == Some(row.applied_delta_picos)
        }
        CreditAdjustmentOperation::SetTo => {
            row.resulting_available_amount_picos == requested_amount_picos
        }
    };
    if !amount_shape_is_valid {
        return Err(integrity(
            "CreditAdjustmentReceipt operation and amount shape disagree",
        ));
    }
    Ok(PersistedCreditAdjustmentReceipt {
        operation_id: operation_id.hyphenated().to_string(),
        credit_account_id: row.credit_account_id,
        operation,
        requested_amount_picos,
        applied_delta_picos: row.applied_delta_picos,
        resulting_available_amount_picos: row.resulting_available_amount_picos,
        balance_revision: row.balance_revision,
        reason,
        created_at: row.created_at,
    })
}

pub(super) fn receipt_matches_input(
    receipt: &PersistedCreditAdjustmentReceipt,
    input: &ManagerAdjustmentInput,
    requested_amount_picos: i64,
    reason: &str,
) -> bool {
    receipt.credit_account_id == input.account_id
        && receipt.operation == input.operation
        && receipt.requested_amount_picos == requested_amount_picos
        && receipt.reason == reason
}

pub(super) fn decode_settlement(
    row: CreditSettlementRow,
) -> Result<PersistedCreditSettlement, CreditAccountRepositoryError> {
    if row.request_record_id <= 0
        || row.schema_version <= 0
        || row.api_key_id <= 0
        || row.credit_account_id <= 0
        || row.fx_rate_fact_id <= 0
        || row.created_at < 0
        || row.converted_amount_picos.is_some_and(|value| value < 0)
    {
        return Err(integrity("invalid persisted CreditSettlement row"));
    }
    CreditSettlementProjectionEntry {
        status: row.status,
        converted_amount_picos: row.converted_amount_picos,
    }
    .validate()?;
    let failure_shape_is_valid = match row.status {
        CreditSettlementStatus::Settled | CreditSettlementStatus::PartiallySettled => {
            row.failure_reason.is_none()
        }
        CreditSettlementStatus::Unsettled => matches!(
            row.failure_reason.as_deref(),
            Some("UNRATED" | "RATING_FAILED" | "FX_CONVERSION_OVERFLOW")
        ),
    };
    if !failure_shape_is_valid {
        return Err(integrity("CreditSettlement failure shape is invalid"));
    }
    Ok(PersistedCreditSettlement {
        request_record_id: row.request_record_id,
        schema_version: row.schema_version,
        api_key_id: row.api_key_id,
        credit_account_id: row.credit_account_id,
        fx_rate_fact_id: row.fx_rate_fact_id,
        status: row.status,
        account_currency: row.account_currency_code,
        converted_amount_picos: row.converted_amount_picos,
        failure_reason: row.failure_reason,
        created_at: row.created_at,
    })
}

pub(super) fn projection_rows_equal(
    left: &CreditBalanceProjectionRow,
    right: &CreditBalanceProjectionRow,
) -> bool {
    left.credit_account_id == right.credit_account_id
        && left.revision == right.revision
        && left.available_amount_picos == right.available_amount_picos
        && left.consumed_amount_picos == right.consumed_amount_picos
        && left.unknown_exposure_count == right.unknown_exposure_count
        && left.updated_at == right.updated_at
}

pub(super) fn ensure_open(account: &CreditAccountRow) -> Result<(), CreditAccountRepositoryError> {
    if account.status == CreditAccountStatus::Open {
        Ok(())
    } else {
        Err(CreditAccountRepositoryError::AccountClosed(account.id))
    }
}

pub(super) fn apply_transaction_to_projection(
    stored: CreditBalanceProjectionRow,
    transaction: &CreditTransactionRow,
) -> Result<CreditBalanceProjectionRow, CreditAccountRepositoryError> {
    transaction_entry(transaction)?;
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
        updated_at: snapshot.updated_at.max(transaction.created_at),
    })
}
