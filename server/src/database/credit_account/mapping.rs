use super::*;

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

pub(super) fn canonical_reason(reason: &str) -> Result<String, CreditAccountRepositoryError> {
    let reason = reason.trim();
    if (1..=500).contains(&reason.chars().count()) {
        Ok(reason.to_string())
    } else {
        Err(CreditAccountRepositoryError::InvalidInput(
            "reason must contain 1 to 500 Unicode scalar values after trimming",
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

pub(super) fn adjustment_kind(operation: CreditAdjustmentOperation) -> CreditTransactionKind {
    match operation {
        CreditAdjustmentOperation::Add => CreditTransactionKind::ManualAdd,
        CreditAdjustmentOperation::Deduct => CreditTransactionKind::ManualDeduct,
        CreditAdjustmentOperation::SetTo => CreditTransactionKind::ManualSet,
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

pub(super) fn operation_payload_fingerprint(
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

pub(super) fn advisory_key(namespace: i64, identity: i64) -> i64 {
    namespace ^ identity.rotate_left(17)
}

pub(super) fn operation_advisory_key(operation_id: Uuid) -> i64 {
    let bytes = operation_id.as_bytes();
    let mut first = [0_u8; 8];
    first.copy_from_slice(&bytes[..8]);
    OPERATION_LOCK_NAMESPACE ^ i64::from_be_bytes(first)
}

pub(super) fn transaction_shape_is_valid(row: &CreditTransactionRow) -> bool {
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

pub(super) fn manager_transaction_shape_is_valid(row: &CreditTransactionRow) -> bool {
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

pub(super) fn decode_transaction(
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

pub(super) fn decode_projection(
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
        currency: row.currency,
        status: row.status,
        revision: row.revision,
        created_at: row.created_at,
        updated_at: row.updated_at,
        closed_at: row.closed_at,
        projection: decode_projection(projection)?,
    })
}

pub(super) fn decode_receipt(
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

pub(super) fn decode_settlement(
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

pub(super) fn validate_settlement_input(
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
        let parsed =
            crate::domain::cost::rate_card::CurrencyCode::parse(currency).map_err(|_| {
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

pub(super) fn canonical_failure_reason(
    reason: &str,
) -> Result<String, CreditAccountRepositoryError> {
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

pub(super) fn settlement_matches_input(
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

pub(super) fn projection_rows_equal(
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
