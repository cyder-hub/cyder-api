use super::*;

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

    pub(super) async fn rebuild_projection_with_failpoint(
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
