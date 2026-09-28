use std::collections::HashMap;

use super::*;
use cyder_domain::credit::{
    CreditSettlementProjectionEntry, adjustment_transaction_kind, rebuild_credit_balance,
};
use cyder_domain::enums::CreditSettlementStatus;
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Bool, Nullable, Text},
};

#[derive(Clone, Debug, QueryableByName)]
struct SettlementProjectionRowV2 {
    #[diesel(sql_type = BigInt)]
    request_record_id: i64,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    converted_amount_picos: Option<i64>,
    #[diesel(sql_type = Bool)]
    unknown_exposure_added: bool,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
}

#[derive(Clone, Debug, QueryableByName)]
struct UserProjectionAccountRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
}

fn settlement_status(value: &str) -> Result<CreditSettlementStatus, CreditAccountRepositoryError> {
    match value {
        "SETTLED" => Ok(CreditSettlementStatus::Settled),
        "PARTIALLY_SETTLED" => Ok(CreditSettlementStatus::PartiallySettled),
        "UNSETTLED" => Ok(CreditSettlementStatus::Unsettled),
        _ => Err(integrity("CreditSettlement status is invalid")),
    }
}

fn replay_projection(
    account_id: i64,
    account_created_at: i64,
    transactions: &[CreditTransactionRow],
    receipts: &[CreditAdjustmentReceiptRow],
    settlements: &[SettlementProjectionRowV2],
) -> Result<CreditBalanceProjectionRow, CreditAccountRepositoryError> {
    let mut updated_at = account_created_at;
    let mut transaction_by_operation = HashMap::with_capacity(receipts.len());
    let mut transaction_by_request = HashMap::with_capacity(settlements.len());
    let mut entries = Vec::with_capacity(transactions.len());
    let mut previous_key = None;
    for transaction in transactions {
        if transaction.credit_account_id != account_id {
            return Err(integrity(
                "CreditTransaction does not belong to projection account",
            ));
        }
        let key = (transaction.created_at, transaction.id);
        if previous_key.is_some_and(|previous| previous >= key) {
            return Err(integrity(
                "CreditTransactions are not in strict canonical replay order",
            ));
        }
        previous_key = Some(key);
        entries.push(transaction_entry(transaction)?);
        updated_at = updated_at.max(transaction.created_at);
        if let Some(operation_id) = &transaction.manager_operation_id {
            if transaction_by_operation
                .insert(operation_id.as_str(), transaction)
                .is_some()
            {
                return Err(integrity("manager operation has multiple transactions"));
            }
        }
        if let Some(request_record_id) = transaction.request_record_id {
            if transaction_by_request
                .insert(request_record_id, transaction)
                .is_some()
            {
                return Err(integrity("request settlement has multiple debits"));
            }
        }
    }

    let mut receipt_by_operation = HashMap::with_capacity(receipts.len());
    for row in receipts {
        let receipt = decode_receipt(row.clone())?;
        if receipt.credit_account_id != account_id
            || receipt_by_operation
                .insert(receipt.operation_id.clone(), receipt.clone())
                .is_some()
        {
            return Err(integrity(
                "CreditAdjustmentReceipt ownership or uniqueness is invalid",
            ));
        }
        let transaction = transaction_by_operation.get(receipt.operation_id.as_str());
        if receipt.applied_delta_picos == 0 {
            if transaction.is_some() {
                return Err(integrity("zero adjustment has a CreditTransaction"));
            }
        } else if transaction.is_none_or(|transaction| {
            transaction.kind != adjustment_transaction_kind(receipt.operation)
                || transaction.amount_picos != receipt.applied_delta_picos
        }) {
            return Err(integrity(
                "non-zero adjustment does not have its exact CreditTransaction",
            ));
        }
    }
    if transaction_by_operation
        .keys()
        .any(|operation_id| !receipt_by_operation.contains_key(*operation_id))
    {
        return Err(integrity(
            "manager CreditTransaction has no CreditAdjustmentReceipt",
        ));
    }

    let mut settlement_entries = Vec::with_capacity(settlements.len());
    let mut settlement_by_request = HashMap::with_capacity(settlements.len());
    for settlement in settlements {
        if settlement_by_request
            .insert(settlement.request_record_id, settlement.clone())
            .is_some()
        {
            return Err(integrity(
                "CreditSettlement ownership or uniqueness is invalid",
            ));
        }
        let projection_entry = CreditSettlementProjectionEntry {
            status: settlement_status(&settlement.status)?,
            converted_amount_picos: settlement.converted_amount_picos,
        };
        if settlement.unknown_exposure_added != projection_entry.adds_unknown_exposure() {
            return Err(integrity(
                "CreditSettlement unknown exposure projection is inconsistent",
            ));
        }
        let transaction = transaction_by_request.get(&settlement.request_record_id);
        if projection_entry.has_transaction() {
            let expected_amount = settlement
                .converted_amount_picos
                .and_then(|amount| amount.checked_neg())
                .ok_or(CreditAmountError::ArithmeticOverflow)?;
            if transaction.is_none_or(|transaction| {
                transaction.kind != CreditTransactionKind::CostDebit
                    || transaction.amount_picos != expected_amount
            }) {
                return Err(integrity(
                    "non-zero CreditSettlement does not have its exact COST_DEBIT",
                ));
            }
        } else if transaction.is_some() {
            return Err(integrity(
                "zero or unknown CreditSettlement has a COST_DEBIT",
            ));
        }
        settlement_entries.push(projection_entry);
        updated_at = updated_at.max(settlement.created_at);
    }
    if transaction_by_request
        .keys()
        .any(|request_id| !settlement_by_request.contains_key(request_id))
    {
        return Err(integrity("COST_DEBIT has no CreditSettlement"));
    }

    let rebuilt = rebuild_credit_balance(&entries, &settlement_entries)?;
    Ok(CreditBalanceProjectionRow {
        credit_account_id: account_id,
        revision: rebuilt.revision,
        available_amount_picos: rebuilt.available_amount_picos,
        consumed_amount_picos: rebuilt.consumed_amount_picos,
        unknown_exposure_count: i64::try_from(rebuilt.unknown_exposure_count)
            .map_err(|_| CreditAmountError::ArithmeticOverflow)?,
        updated_at,
    })
}

impl CreditAccountRepository {
    /// Audits a User-owned wallet without reading the retired Key owner column.
    pub async fn audit_user_projection(
        database: &DatabaseRuntime,
        account_id: i64,
    ) -> Result<CreditProjectionAudit, CreditAccountRepositoryError> {
        validate_positive_id(account_id, "account_id must be positive")?;
        database.run_domain_error(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            credit_snapshot_transaction!(connection as conn, {
                let account = diesel_async::RunQueryDsl::get_result::<UserProjectionAccountRow>(
                    diesel::sql_query("SELECT id,created_at FROM credit_account WHERE id=$1 AND user_id IS NOT NULL")
                        .bind::<BigInt,_>(account_id), &mut *conn,
                ).await.optional().map_err(|source| db_error("audit User CreditAccount", source))?
                    .ok_or(CreditAccountRepositoryError::AccountNotFound(account_id))?;
                let transactions = diesel_async::RunQueryDsl::load::<CreditTransactionRowDb>(
                    credit_transaction::table
                        .filter(credit_transaction::dsl::credit_account_id.eq(account_id))
                        .order((credit_transaction::dsl::created_at.asc(),credit_transaction::dsl::id.asc()))
                        .select(CreditTransactionRowDb::as_select()), &mut *conn,
                ).await.map_err(|source| db_error("audit User CreditTransactions", source))?
                    .into_iter().map(|row| row.from_db()).collect::<Vec<_>>();
                let receipts = diesel_async::RunQueryDsl::load::<CreditAdjustmentReceiptRowDb>(
                    credit_adjustment_receipt::table
                        .filter(credit_adjustment_receipt::dsl::credit_account_id.eq(account_id))
                        .select(CreditAdjustmentReceiptRowDb::as_select()), &mut *conn,
                ).await.map_err(|source| db_error("audit User CreditAdjustmentReceipts", source))?
                    .into_iter().map(|row| row.from_db()).collect::<Vec<_>>();
                let settlements = diesel_async::RunQueryDsl::load::<SettlementProjectionRowV2>(
                    diesel::sql_query("SELECT request_record_id,status,converted_amount_picos,unknown_exposure_added,created_at FROM credit_settlement WHERE credit_account_id=$1 ORDER BY created_at,request_record_id")
                        .bind::<BigInt,_>(account_id), &mut *conn,
                ).await.map_err(|source| db_error("audit User CreditSettlements", source))?;
                let stored_row = diesel_async::RunQueryDsl::first::<CreditBalanceProjectionRowDb>(
                    credit_balance_projection::table
                        .filter(credit_balance_projection::dsl::credit_account_id.eq(account_id))
                        .select(CreditBalanceProjectionRowDb::as_select()), &mut *conn,
                ).await.optional().map_err(|source| db_error("audit User CreditBalanceProjection", source))?
                    .map(|row| row.from_db())
                    .ok_or_else(|| integrity("User CreditAccount is missing its projection"))?;
                let expected_row = replay_projection(account.id, account.created_at, &transactions, &receipts, &settlements)?;
                let consistent = projection_rows_equal(&stored_row,&expected_row);
                Ok(CreditProjectionAudit {
                    stored: decode_projection(stored_row)?,
                    expected: decode_projection(expected_row)?,
                    transaction_count: transactions.len(),
                    settlement_count: settlements.len(),
                    consistent,
                })
            })
        })).await
    }

    pub async fn rebuild_user_projection(
        database: &DatabaseRuntime,
        account_id: i64,
    ) -> Result<CreditProjectionAudit, CreditAccountRepositoryError> {
        validate_positive_id(account_id, "account_id must be positive")?;
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, {
                use diesel_async::AsyncConnection;
                conn.transaction(async move |conn| {
                    acquire_scope_lock!(conn, backend, advisory_key(ACCOUNT_LOCK_NAMESPACE, account_id));
                    let account_query = if backend == DatabaseBackendKind::Postgres {
                        "SELECT id,created_at FROM credit_account WHERE id=$1 AND user_id IS NOT NULL FOR UPDATE"
                    } else {
                        "SELECT id,created_at FROM credit_account WHERE id=$1 AND user_id IS NOT NULL"
                    };
                    let account = diesel_async::RunQueryDsl::get_result::<UserProjectionAccountRow>(
                        diesel::sql_query(account_query).bind::<BigInt,_>(account_id), &mut *conn,
                    ).await.optional().map_err(|source| db_error("rebuild User CreditAccount", source))?
                        .ok_or(CreditAccountRepositoryError::AccountNotFound(account_id))?;
                    let stored_row = load_locked_projection_row!(conn, backend, account_id);
                    let transactions = diesel_async::RunQueryDsl::load::<CreditTransactionRowDb>(
                        credit_transaction::table
                            .filter(credit_transaction::dsl::credit_account_id.eq(account_id))
                            .order((credit_transaction::dsl::created_at.asc(),credit_transaction::dsl::id.asc()))
                            .select(CreditTransactionRowDb::as_select()), &mut *conn,
                    ).await.map_err(|source| db_error("rebuild User CreditTransactions", source))?
                        .into_iter().map(|row| row.from_db()).collect::<Vec<_>>();
                    let receipts = diesel_async::RunQueryDsl::load::<CreditAdjustmentReceiptRowDb>(
                        credit_adjustment_receipt::table
                            .filter(credit_adjustment_receipt::dsl::credit_account_id.eq(account_id))
                            .select(CreditAdjustmentReceiptRowDb::as_select()), &mut *conn,
                    ).await.map_err(|source| db_error("rebuild User CreditAdjustmentReceipts", source))?
                        .into_iter().map(|row| row.from_db()).collect::<Vec<_>>();
                    let settlements = diesel_async::RunQueryDsl::load::<SettlementProjectionRowV2>(
                        diesel::sql_query("SELECT request_record_id,status,converted_amount_picos,unknown_exposure_added,created_at FROM credit_settlement WHERE credit_account_id=$1 ORDER BY created_at,request_record_id")
                            .bind::<BigInt,_>(account_id), &mut *conn,
                    ).await.map_err(|source| db_error("rebuild User CreditSettlements", source))?;
                    let rebuilt_row = replay_projection(account.id, account.created_at, &transactions, &receipts, &settlements)?;
                    let was_consistent = projection_rows_equal(&stored_row, &rebuilt_row);
                    replace_projection!(conn, &rebuilt_row);
                    Ok(CreditProjectionAudit {
                        stored: decode_projection(stored_row)?,
                        expected: decode_projection(rebuilt_row)?,
                        transaction_count: transactions.len(),
                        settlement_count: settlements.len(),
                        consistent: was_consistent,
                    })
                }).await
            })
        })).await
    }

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
                        let receipts =
                            diesel_async::RunQueryDsl::load::<CreditAdjustmentReceiptRowDb>(
                                credit_adjustment_receipt::table
                                    .filter(
                                        credit_adjustment_receipt::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .select(CreditAdjustmentReceiptRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("audit CreditAdjustmentReceipts", source))?
                            .into_iter()
                            .map(|row| row.from_db())
                            .collect::<Vec<_>>();
                        let settlements = diesel_async::RunQueryDsl::load::<SettlementProjectionRowV2>(
                            diesel::sql_query("SELECT request_record_id,status,converted_amount_picos,unknown_exposure_added,created_at FROM credit_settlement WHERE credit_account_id=$1 ORDER BY created_at,request_record_id")
                                .bind::<BigInt, _>(account_id),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("audit CreditSettlements", source))?;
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
                        let expected_row = replay_projection(account.id, account.created_at, &transactions, &receipts, &settlements)?;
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
                            let stored_row = load_locked_projection_row!(conn, backend, account_id);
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
                            let receipts = diesel_async::RunQueryDsl::load::<
                                CreditAdjustmentReceiptRowDb,
                            >(
                                credit_adjustment_receipt::table
                                    .filter(
                                        credit_adjustment_receipt::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .select(CreditAdjustmentReceiptRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("rebuild CreditAdjustmentReceipts", source))?
                            .into_iter()
                            .map(|row| row.from_db())
                            .collect::<Vec<_>>();
                            let settlements = diesel_async::RunQueryDsl::load::<SettlementProjectionRowV2>(
                                diesel::sql_query("SELECT request_record_id,status,converted_amount_picos,unknown_exposure_added,created_at FROM credit_settlement WHERE credit_account_id=$1 ORDER BY created_at,request_record_id")
                                    .bind::<BigInt, _>(account_id),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("rebuild CreditSettlements", source))?;
                            let rebuilt_row = replay_projection(
                                account.id,
                                account.created_at,
                                &transactions,
                                &receipts,
                                &settlements,
                            )?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partially_settled_credit_replay_preserves_known_debit_and_unknown_exposure() {
        let account = CreditAccountRow {
            id: 7,
            api_key_id: 8,
            currency_code: AccountCurrency::Cny,
            status: CreditAccountStatus::Open,
            revision: 0,
            created_at: 1,
            updated_at: 1,
            closed_at: None,
        };
        let transaction = CreditTransactionRow {
            id: 9,
            credit_account_id: account.id,
            kind: CreditTransactionKind::CostDebit,
            amount_picos: -28,
            manager_operation_id: None,
            request_record_id: Some(10),
            replenishment_cycle_id: None,
            created_at: 2,
        };
        let settlement = SettlementProjectionRowV2 {
            request_record_id: 10,
            status: "PARTIALLY_SETTLED".to_string(),
            converted_amount_picos: Some(28),
            unknown_exposure_added: true,
            created_at: 2,
        };

        let projection = replay_projection(
            account.id,
            account.created_at,
            &[transaction],
            &[],
            &[settlement],
        )
        .expect("partial settlement is a valid known debit plus unknown exposure");
        assert_eq!(projection.revision, 1);
        assert_eq!(projection.available_amount_picos, -28);
        assert_eq!(projection.consumed_amount_picos, 28);
        assert_eq!(projection.unknown_exposure_count, 1);
    }
}
