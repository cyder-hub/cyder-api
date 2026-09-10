use super::*;

use cyder_domain::{
    cost::rating::RatingStatus, credit::TerminalCreditSettlementDraft, fx::FxRatio,
};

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
        validate_settlement_command(&input)?;
        let backend = database.backend();
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let draft = &input.settlement;
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(REQUEST_LOCK_NAMESPACE, input.request_record_id)
                            );
                            let account =
                                load_locked_account!(conn, backend, draft.credit_account_id);
                            let stored_projection =
                                load_locked_projection_row!(conn, backend, draft.credit_account_id);

                            let existing =
                                diesel_async::RunQueryDsl::first::<CreditSettlementRowDb>(
                                    credit_settlement::table
                                        .filter(
                                            credit_settlement::dsl::request_record_id
                                                .eq(input.request_record_id),
                                        )
                                        .select(CreditSettlementRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("find existing CreditSettlement", source)
                                })?
                                .map(|row| row.from_db());
                            if let Some(existing) = existing {
                                let settlement = decode_settlement(existing)?;
                                if !settlement_matches_command(&settlement, &input) {
                                    return Err(CreditAccountRepositoryError::SettlementConflict(
                                        input.request_record_id,
                                    ));
                                }
                                let transaction = diesel_async::RunQueryDsl::first::<
                                    CreditTransactionRowDb,
                                >(
                                    credit_transaction::table
                                        .filter(
                                            credit_transaction::dsl::request_record_id
                                                .eq(input.request_record_id),
                                        )
                                        .select(CreditTransactionRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| db_error("load settlement COST_DEBIT", source))?
                                .map(|row| decode_transaction(row.from_db(), None))
                                .transpose()?;
                                let expected_amount = settlement
                                    .converted_amount_picos
                                    .filter(|amount| *amount > 0)
                                    .and_then(|amount| amount.checked_neg());
                                if transaction.as_ref().map(|row| {
                                    (
                                        row.credit_account_id,
                                        row.kind,
                                        row.amount_picos,
                                        row.request_record_id,
                                    )
                                }) != expected_amount.map(|amount| {
                                    (
                                        settlement.credit_account_id,
                                        CreditTransactionKind::CostDebit,
                                        amount,
                                        Some(settlement.request_record_id),
                                    )
                                }) {
                                    return Err(integrity(
                                        "CreditSettlement and COST_DEBIT one-to-one shape disagree",
                                    ));
                                }
                                return Ok(AppendSettlementResult {
                                    settlement,
                                    transaction,
                                    projection: decode_projection(stored_projection)?,
                                    created: false,
                                });
                            }

                            let (
                                request_api_key_id,
                                request_received_at,
                                billing_mode,
                                rating_status,
                                source_currency,
                                calculated_amount_picos,
                                known_subtotal_amount_picos,
                                pricing_at,
                                cost_created_at,
                            ) = diesel_async::RunQueryDsl::first::<(
                                i64,
                                i64,
                                DbBillingMode,
                                String,
                                Option<String>,
                                Option<i64>,
                                Option<i64>,
                                Option<i64>,
                                i64,
                            )>(
                                request_record::table
                                    .inner_join(
                                        cost_fact::table.on(cost_fact::dsl::request_record_id
                                            .eq(request_record::dsl::record_id)),
                                    )
                                    .filter(
                                        request_record::dsl::record_id.eq(input.request_record_id),
                                    )
                                    .select((
                                        request_record::dsl::api_key_id,
                                        request_record::dsl::received_at,
                                        cost_fact::dsl::billing_mode,
                                        cost_fact::dsl::rating_status,
                                        cost_fact::dsl::currency_code,
                                        cost_fact::dsl::calculated_amount_picos,
                                        cost_fact::dsl::known_subtotal_amount_picos,
                                        cost_fact::dsl::pricing_at,
                                        cost_fact::dsl::created_at,
                                    )),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| {
                                db_error("load settlement RequestRecord/CostFact identity", source)
                            })?
                            .ok_or(
                                CreditAccountRepositoryError::InvalidInput(
                                    "RequestRecord and CostFact identity do not match",
                                ),
                            )?;

                            let billing_mode: BillingMode = billing_mode.into();
                            if billing_mode != BillingMode::Metered
                                || request_api_key_id != draft.api_key_id
                                || account.api_key_id != draft.api_key_id
                            {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "settlement account does not own the metered request",
                                ));
                            }
                            if account.currency_code != draft.account_currency {
                                return Err(CreditAccountRepositoryError::CurrencyMismatch);
                            }
                            if input.created_at < account.created_at
                                || input.created_at < request_received_at
                                || input.created_at < cost_created_at
                            {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "settlement timestamp precedes its immutable inputs",
                                ));
                            }
                            let admitted_lifecycle_is_valid =
                                match (account.status, account.closed_at) {
                                    (CreditAccountStatus::Open, None) => {
                                        account.revision == input.admitted_account_revision
                                    }
                                    (CreditAccountStatus::Closed, Some(closed_at)) => {
                                        input
                                            .admitted_account_revision
                                            .checked_add(1)
                                            .is_some_and(|revision| revision == account.revision)
                                            && request_received_at <= closed_at
                                    }
                                    _ => false,
                                };
                            if !admitted_lifecycle_is_valid {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "request was not admitted against the account lifecycle",
                                ));
                            }

                            let (fx_base, fx_quote, numerator, denominator, fx_effective_at) =
                                diesel_async::RunQueryDsl::first::<(
                                    String,
                                    String,
                                    i64,
                                    i64,
                                    i64,
                                )>(
                                    fx_rate_fact::table
                                        .filter(
                                            fx_rate_fact::dsl::id.eq(draft.fx_rate_fact_id),
                                        )
                                        .select((
                                            fx_rate_fact::dsl::base_currency,
                                            fx_rate_fact::dsl::quote_currency,
                                            fx_rate_fact::dsl::rate_numerator,
                                            fx_rate_fact::dsl::rate_denominator,
                                            fx_rate_fact::dsl::effective_at,
                                        )),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("load frozen settlement FxRateFact", source)
                                })?
                                .ok_or(CreditAccountRepositoryError::InvalidInput(
                                    "FxRateFact does not exist",
                                ))?;
                            let pricing_at =
                                pricing_at.ok_or(CreditAccountRepositoryError::InvalidInput(
                                    "metered CostFact is missing pricing_at",
                                ))?;
                            if fx_effective_at > pricing_at {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "FxRateFact was not effective at request pricing time",
                                ));
                            }

                            let (rating_status, source_amount_picos) = match rating_status.as_str()
                            {
                                "RATED" => (RatingStatus::Rated, calculated_amount_picos),
                                "PARTIALLY_RATED" => {
                                    (RatingStatus::PartiallyRated, known_subtotal_amount_picos)
                                }
                                "UNRATED" => (RatingStatus::Unrated, None),
                                "RATING_FAILED" => (RatingStatus::RatingFailed, None),
                                "NOT_BILLABLE" => {
                                    return Err(CreditAccountRepositoryError::InvalidInput(
                                        "NOT_BILLABLE CostFact must not create a settlement",
                                    ));
                                }
                                _ => {
                                    return Err(integrity(
                                        "unknown persisted CostFact rating status",
                                    ));
                                }
                            };
                            let same_currency =
                                source_currency.as_deref().is_some_and(|currency| {
                                    currency == draft.account_currency.as_str()
                                });
                            if let Some(source_currency) = source_currency.as_deref() {
                                if !same_currency
                                    && (fx_base != source_currency
                                        || fx_quote != draft.account_currency.as_str())
                                {
                                    return Err(CreditAccountRepositoryError::InvalidInput(
                                        "FxRateFact pair does not match settlement currencies",
                                    ));
                                }
                            }
                            let ratio = if same_currency {
                                FxRatio::same_currency()
                            } else {
                                FxRatio::try_new(numerator, denominator).map_err(|_| {
                                    CreditAccountRepositoryError::InvalidInput(
                                        "FxRateFact ratio is invalid",
                                    )
                                })?
                            };
                            let expected = TerminalCreditSettlementDraft::from_metered_cost(
                                draft.api_key_id,
                                draft.credit_account_id,
                                draft.fx_rate_fact_id,
                                draft.account_currency,
                                ratio,
                                rating_status,
                                source_amount_picos,
                            )
                            .map_err(|_| {
                                CreditAccountRepositoryError::InvalidInput(
                                    "CostFact cannot produce the requested settlement",
                                )
                            })?;
                            if expected.settlement != *draft {
                                return Err(CreditAccountRepositoryError::InvalidInput(
                                    "settlement does not match CostFact and frozen FX evidence",
                                ));
                            }

                            let settlement_row = CreditSettlementRow {
                                request_record_id: input.request_record_id,
                                schema_version: i16::try_from(draft.schema_version).map_err(
                                    |_| {
                                        CreditAccountRepositoryError::InvalidInput(
                                            "settlement schema version is out of range",
                                        )
                                    },
                                )?,
                                api_key_id: draft.api_key_id,
                                credit_account_id: draft.credit_account_id,
                                fx_rate_fact_id: draft.fx_rate_fact_id,
                                status: draft.status,
                                account_currency_code: draft.account_currency,
                                converted_amount_picos: draft.converted_amount_picos,
                                failure_reason: draft
                                    .failure_reason
                                    .map(|reason| reason.as_str().to_string()),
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

                            let mut projection = stored_projection;
                            let transaction = match expected.transaction {
                                Some(transaction) => {
                                    let transaction = CreditTransactionRow {
                                        id: id_generator.generate_id(),
                                        credit_account_id: draft.credit_account_id,
                                        kind: transaction.kind,
                                        amount_picos: transaction.amount_picos,
                                        manager_operation_id: None,
                                        request_record_id: Some(input.request_record_id),
                                        replenishment_cycle_id: None,
                                        created_at: input.created_at,
                                    };
                                    projection =
                                        apply_transaction_to_projection(projection, &transaction)?;
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::insert_into(credit_transaction::table)
                                            .values(CreditTransactionRowDb::to_db(&transaction)),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| db_error("insert COST_DEBIT", source))?;
                                    #[cfg(test)]
                                    if _failpoint
                                        == CreditRepositoryFailpoint::AfterTransactionInsert
                                    {
                                        return Err(CreditAccountRepositoryError::InjectedFailure);
                                    }
                                    Some(transaction)
                                }
                                None => {
                                    projection.revision = projection
                                        .revision
                                        .checked_add(1)
                                        .ok_or(CreditAmountError::ArithmeticOverflow)?;
                                    None
                                }
                            };
                            projection.unknown_exposure_count = projection
                                .unknown_exposure_count
                                .checked_add(i64::from(draft.adds_unknown_exposure()))
                                .ok_or(CreditAmountError::ArithmeticOverflow)?;
                            projection.updated_at = projection.updated_at.max(input.created_at);
                            #[cfg(test)]
                            if _failpoint == CreditRepositoryFailpoint::BeforeProjectionReplace {
                                return Err(CreditAccountRepositoryError::InjectedFailure);
                            }
                            replace_projection!(conn, &projection);

                            Ok(AppendSettlementResult {
                                settlement: decode_settlement(settlement_row)?,
                                transaction: transaction
                                    .map(|row| decode_transaction(row, None))
                                    .transpose()?,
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
        validate_positive_id(request_record_id, "request record ID must be positive")?;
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

fn validate_settlement_command(
    input: &CreditSettlementInput,
) -> Result<(), CreditAccountRepositoryError> {
    validate_positive_id(
        input.request_record_id,
        "request record ID must be positive",
    )?;
    validate_timestamp(input.created_at)?;
    if input.admitted_account_revision < 0 {
        return Err(CreditAccountRepositoryError::InvalidInput(
            "admitted account revision must be non-negative",
        ));
    }
    input
        .settlement
        .validate()
        .map_err(|_| CreditAccountRepositoryError::InvalidInput("invalid settlement shape"))
}

fn settlement_matches_command(
    stored: &PersistedCreditSettlement,
    input: &CreditSettlementInput,
) -> bool {
    let draft = &input.settlement;
    stored.request_record_id == input.request_record_id
        && u16::try_from(stored.schema_version) == Ok(draft.schema_version)
        && stored.api_key_id == draft.api_key_id
        && stored.credit_account_id == draft.credit_account_id
        && stored.fx_rate_fact_id == draft.fx_rate_fact_id
        && stored.status == draft.status
        && stored.account_currency == draft.account_currency
        && stored.converted_amount_picos == draft.converted_amount_picos
        && stored.failure_reason.as_deref() == draft.failure_reason.map(|reason| reason.as_str())
        && stored.created_at == input.created_at
}
