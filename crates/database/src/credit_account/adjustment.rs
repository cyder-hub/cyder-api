use super::*;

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
        let reason = canonical_reason(&input.reason)?;
        let operation_id = input.operation_id.hyphenated().to_string();
        let fingerprint = operation_payload_fingerprint(
            input.account_id,
            input.operation,
            input.amount.get(),
            &reason,
        );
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
                                    id: id_generator.generate_id(),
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
                                id: id_generator.generate_id(),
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
