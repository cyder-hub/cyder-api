use super::*;
#[cfg(test)]
use cyder_domain::credit::CreditLedgerEntry;
use cyder_domain::credit::{
    CreditAdjustmentPlan, adjustment_transaction_kind, canonical_credit_reason,
};

impl CreditAccountRepository {
    pub async fn adjust(
        database: &DatabaseRuntime,
        input: ManagerAdjustmentInput,
    ) -> Result<ManagerAdjustmentResult, CreditAccountRepositoryError> {
        Self::adjust_with_failpoint(database, input, CreditRepositoryFailpoint::None).await
    }

    pub(super) async fn adjust_with_failpoint(
        database: &DatabaseRuntime,
        input: ManagerAdjustmentInput,
        _failpoint: CreditRepositoryFailpoint,
    ) -> Result<ManagerAdjustmentResult, CreditAccountRepositoryError> {
        validate_positive_id(input.account_id, "account_id must be positive")?;
        validate_timestamp(input.created_at)?;
        let reason = canonical_credit_reason(&input.reason)?;
        let operation_id = input.operation_id.hyphenated().to_string();
        let requested_amount_picos = input.amount.to_picos()?;
        let backend = database.backend();
        let id_generator = std::sync::Arc::clone(database.id_generator());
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
                            let stored_projection =
                                load_locked_projection_row!(conn, backend, input.account_id);

                            let existing =
                                diesel_async::RunQueryDsl::first::<CreditAdjustmentReceiptRowDb>(
                                    credit_adjustment_receipt::table
                                        .filter(
                                            credit_adjustment_receipt::dsl::operation_id
                                                .eq(&operation_id),
                                        )
                                        .select(CreditAdjustmentReceiptRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| db_error("find CreditAdjustmentReceipt", source))?
                                .map(|row| row.from_db());
                            if let Some(existing) = existing {
                                let receipt = decode_receipt(existing)?;
                                if !receipt_matches_input(
                                    &receipt,
                                    &input,
                                    requested_amount_picos,
                                    &reason,
                                ) {
                                    return Err(CreditAccountRepositoryError::OperationConflict(
                                        input.operation_id,
                                    ));
                                }
                                let transaction = diesel_async::RunQueryDsl::first::<
                                    CreditTransactionRowDb,
                                >(
                                    credit_transaction::table
                                        .filter(
                                            credit_transaction::dsl::manager_operation_id
                                                .eq(&operation_id),
                                        )
                                        .select(CreditTransactionRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("load replayed manager CreditTransaction", source)
                                })?
                                .map(|row| decode_transaction(row.from_db(), Some(reason.clone())))
                                .transpose()?;
                                if transaction
                                    .as_ref()
                                    .map(|value| (value.kind, value.amount_picos))
                                    != (receipt.applied_delta_picos != 0).then_some((
                                        adjustment_transaction_kind(receipt.operation),
                                        receipt.applied_delta_picos,
                                    ))
                                {
                                    return Err(integrity(
                                        "CreditAdjustmentReceipt and manager transaction disagree",
                                    ));
                                }
                                return Ok(ManagerAdjustmentResult {
                                    receipt,
                                    transaction,
                                    projection: decode_projection(stored_projection)?,
                                    created: false,
                                });
                            }

                            ensure_open(&account)?;
                            if input.created_at < account.created_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "operation timestamp precedes account creation",
                                ));
                            }
                            let projection_snapshot = decode_projection(stored_projection.clone())?;
                            if input.created_at < projection_snapshot.updated_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "operation timestamp precedes the projection tail",
                                ));
                            }
                            let plan = CreditAdjustmentPlan::build(
                                input.account_id,
                                input.operation_id,
                                input.operation,
                                input.amount,
                                &reason,
                                CreditBalanceProjection {
                                    available_amount_picos: projection_snapshot
                                        .available_amount_picos,
                                    consumed_amount_picos: projection_snapshot
                                        .consumed_amount_picos,
                                    unknown_exposure_count: projection_snapshot
                                        .unknown_exposure_count,
                                },
                                projection_snapshot.revision,
                                input.created_at,
                            )?;
                            let receipt_row = CreditAdjustmentReceiptRow {
                                operation_id: operation_id.clone(),
                                credit_account_id: input.account_id,
                                operation: adjustment_name(plan.receipt.operation).to_string(),
                                requested_amount_picos: plan.receipt.requested_amount_picos,
                                applied_delta_picos: plan.receipt.applied_delta_picos,
                                resulting_available_amount_picos: plan
                                    .receipt
                                    .resulting_available_amount_picos,
                                balance_revision: plan.receipt.balance_revision,
                                reason: plan.receipt.reason.clone(),
                                created_at: input.created_at,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_adjustment_receipt::table)
                                    .values(CreditAdjustmentReceiptRowDb::to_db(&receipt_row)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert CreditAdjustmentReceipt", source))?;

                            let transaction = plan.transaction.map(|entry| CreditTransactionRow {
                                id: id_generator.generate_id(),
                                credit_account_id: input.account_id,
                                kind: entry.kind,
                                amount_picos: entry.amount_picos,
                                manager_operation_id: Some(operation_id.clone()),
                                request_record_id: None,
                                replenishment_cycle_id: None,
                                created_at: entry.created_at,
                            });
                            let projection_row = match &transaction {
                                Some(transaction) => {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::insert_into(credit_transaction::table)
                                            .values(CreditTransactionRowDb::to_db(transaction)),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("insert manager CreditTransaction", source)
                                    })?;
                                    #[cfg(test)]
                                    if _failpoint
                                        == CreditRepositoryFailpoint::AfterTransactionInsert
                                    {
                                        return Err(CreditAccountRepositoryError::InjectedFailure);
                                    }
                                    let updated = apply_transaction_to_projection(
                                        stored_projection,
                                        transaction,
                                    )?;
                                    if updated.revision != receipt_row.balance_revision
                                        || updated.available_amount_picos
                                            != receipt_row.resulting_available_amount_picos
                                    {
                                        return Err(integrity(
                                            "manager adjustment and projection result disagree",
                                        ));
                                    }
                                    replace_projection!(conn, &updated);
                                    updated
                                }
                                None => {
                                    if stored_projection.revision != receipt_row.balance_revision
                                        || stored_projection.available_amount_picos
                                            != receipt_row.resulting_available_amount_picos
                                    {
                                        return Err(integrity(
                                            "zero-delta adjustment changed its balance projection",
                                        ));
                                    }
                                    stored_projection
                                }
                            };

                            Ok(ManagerAdjustmentResult {
                                receipt: decode_receipt(receipt_row)?,
                                transaction: transaction
                                    .map(|row| decode_transaction(row, Some(reason)))
                                    .transpose()?,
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
        let entry = CreditLedgerEntry {
            kind: CreditTransactionKind::PeriodicGrant,
            amount_picos: input.amount_picos,
            manager_operation_id: None,
            request_record_id: None,
            replenishment_cycle_id: Some(input.replenishment_cycle_id),
            created_at: input.created_at,
        };
        entry.validate()?;
        let backend = database.backend();
        let id_generator = std::sync::Arc::clone(database.id_generator());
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
                            let stored_projection =
                                load_locked_projection_row!(conn, backend, input.account_id);
                            let cycle_owner = diesel_async::RunQueryDsl::first::<(i64, i64)>(
                                credit_replenishment_cycle::table
                                    .filter(
                                        credit_replenishment_cycle::dsl::id
                                            .eq(input.replenishment_cycle_id),
                                    )
                                    .select((
                                        credit_replenishment_cycle::dsl::credit_account_id,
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
                                    || existing.amount_picos != input.amount_picos
                                {
                                    return Err(CreditAccountRepositoryError::CycleConflict(
                                        input.replenishment_cycle_id,
                                    ));
                                }
                                return Ok(AppendTransactionResult {
                                    transaction: decode_transaction(existing, None)?,
                                    projection: decode_projection(load_projection_row!(
                                        conn,
                                        input.account_id
                                    ))?,
                                    created: false,
                                });
                            }
                            let stored_snapshot = decode_projection(stored_projection.clone())?;
                            if input.created_at < stored_snapshot.updated_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "periodic grant timestamp precedes the projection tail",
                                ));
                            }
                            let transaction = CreditTransactionRow {
                                id: id_generator.generate_id(),
                                credit_account_id: input.account_id,
                                kind: entry.kind,
                                amount_picos: entry.amount_picos,
                                manager_operation_id: None,
                                request_record_id: None,
                                replenishment_cycle_id: entry.replenishment_cycle_id,
                                created_at: entry.created_at,
                            };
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
                                transaction: decode_transaction(transaction, None)?,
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
