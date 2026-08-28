use super::*;

impl CreditAccountRepository {
    pub async fn settle(
        database: &DatabaseRuntime,
        input: CreditSettlementInput,
    ) -> Result<AppendSettlementResult, CreditAccountRepositoryError> {
        Self::settle_with_failpoint(database, input, CreditRepositoryFailpoint::None).await
    }

    pub(super) async fn settle_with_failpoint(
        database: &DatabaseRuntime,
        input: CreditSettlementInput,
        _failpoint: CreditRepositoryFailpoint,
    ) -> Result<AppendSettlementResult, CreditAccountRepositoryError> {
        let failure_reason = validate_settlement_input(&input)?;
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
                                DbBillingMode,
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
                            let billing_mode: BillingMode = billing_mode.into();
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
                                        id: id_generator.generate_id(),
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
                                id: id_generator.generate_id(),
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
