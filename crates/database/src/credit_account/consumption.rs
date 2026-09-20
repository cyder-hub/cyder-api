use std::collections::BTreeSet;

use super::*;

use cyder_domain::{
    cost::analysis::{CostAnalysisTimeRange, MAX_ANALYSIS_RANGE_MS},
    credit::{AccountCurrency, CreditSettlementStatus},
};

/// The largest API-key batch used by one bounded consumption snapshot.
pub const CREDIT_CONSUMPTION_BATCH_SIZE: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditConsumptionAccount {
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub currency: AccountCurrency,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditConsumptionSettlement {
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub request_record_id: i64,
    pub received_at: i64,
    pub status: CreditSettlementStatus,
    pub account_currency: AccountCurrency,
    pub converted_amount_picos: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditConsumptionTransaction {
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub request_record_id: i64,
    pub received_at: i64,
    pub amount_picos: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditConsumptionBatch {
    pub accounts: Vec<CreditConsumptionAccount>,
    pub settlements: Vec<CreditConsumptionSettlement>,
    pub transactions: Vec<CreditConsumptionTransaction>,
}

impl CreditAccountRepository {
    /// Load one bounded, repeatable-read batch for consumption aggregation.
    ///
    /// The date predicate is deliberately applied to RequestRecord.received_at.
    /// CreditTransaction.created_at remains an immutable ledger timestamp and is
    /// never used to assign a consumption bucket.
    pub async fn load_consumption_batch(
        database: &DatabaseRuntime,
        api_key_ids: &[i64],
        range: CostAnalysisTimeRange,
        workload: DatabaseWorkload,
    ) -> Result<CreditConsumptionBatch, CreditAccountRepositoryError> {
        if api_key_ids.is_empty() || api_key_ids.len() > CREDIT_CONSUMPTION_BATCH_SIZE {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "credit consumption API-key batch is out of bounds",
            ));
        }
        if api_key_ids.iter().any(|id| *id <= 0)
            || api_key_ids.iter().copied().collect::<BTreeSet<_>>().len() != api_key_ids.len()
        {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "credit consumption API-key IDs must be positive and unique",
            ));
        }
        if range.start_time < 0
            || range.end_time <= range.start_time
            || range.span_ms() > MAX_ANALYSIS_RANGE_MS
        {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "credit consumption range is invalid",
            ));
        }

        let api_key_ids = api_key_ids.to_vec();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    credit_snapshot_transaction!(connection as conn, {
                        let accounts = diesel_async::RunQueryDsl::load::<(i64, i64, String)>(
                            credit_account::table
                                .filter(credit_account::dsl::api_key_id.eq_any(&api_key_ids))
                                .select((
                                    credit_account::dsl::id,
                                    credit_account::dsl::api_key_id,
                                    credit_account::dsl::currency_code,
                                )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("load credit consumption accounts", source))?;
                        if accounts.is_empty() {
                            return Ok(CreditConsumptionBatch {
                                accounts: Vec::new(),
                                settlements: Vec::new(),
                                transactions: Vec::new(),
                            });
                        }

                        let account_ids = accounts.iter().map(|row| row.0).collect::<Vec<_>>();
                        let account_by_id = accounts
                            .iter()
                            .map(|(account_id, api_key_id, currency)| {
                                Ok((
                                    *account_id,
                                    CreditConsumptionAccount {
                                        api_key_id: *api_key_id,
                                        credit_account_id: *account_id,
                                        currency: parse_account_currency(currency)?,
                                    },
                                ))
                            })
                            .collect::<Result<
                                std::collections::BTreeMap<_, _>,
                                CreditAccountRepositoryError,
                            >>()?;

                        let settlement_rows = diesel_async::RunQueryDsl::load::<(
                            i64,
                            i64,
                            String,
                            String,
                            Option<i64>,
                            i64,
                        )>(
                            credit_settlement::table
                                .inner_join(request_record::table.on(
                                    credit_settlement::dsl::request_record_id
                                        .eq(request_record::dsl::record_id),
                                ))
                                .filter(
                                    credit_settlement::dsl::credit_account_id
                                        .eq_any(&account_ids),
                                )
                                .filter(request_record::dsl::received_at.ge(range.start_time))
                                .filter(request_record::dsl::received_at.lt(range.end_time))
                                .select((
                                    credit_settlement::dsl::credit_account_id.assume_not_null(),
                                    credit_settlement::dsl::request_record_id,
                                    credit_settlement::dsl::status,
                                    credit_settlement::dsl::account_currency_code.assume_not_null(),
                                    credit_settlement::dsl::converted_amount_picos,
                                    request_record::dsl::received_at,
                                )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("load credit consumption settlements", source)
                        })?;

                        let transaction_rows = diesel_async::RunQueryDsl::load::<(
                            i64,
                            Option<i64>,
                            i64,
                            i64,
                        )>(
                            credit_transaction::table
                                .inner_join(request_record::table.on(
                                    credit_transaction::dsl::request_record_id
                                        .eq(request_record::dsl::record_id.nullable()),
                                ))
                                .filter(
                                    credit_transaction::dsl::credit_account_id
                                        .eq_any(&account_ids),
                                )
                                .filter(credit_transaction::dsl::kind.eq("COST_DEBIT"))
                                .filter(
                                    credit_transaction::dsl::request_record_id.is_not_null(),
                                )
                                .filter(request_record::dsl::received_at.ge(range.start_time))
                                .filter(request_record::dsl::received_at.lt(range.end_time))
                                .select((
                                    credit_transaction::dsl::credit_account_id,
                                    credit_transaction::dsl::request_record_id,
                                    credit_transaction::dsl::amount_picos,
                                    request_record::dsl::received_at,
                                )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("load credit consumption transactions", source)
                        })?;

                        let settlements = settlement_rows
                            .into_iter()
                            .map(
                                |(
                                    credit_account_id,
                                    request_record_id,
                                    status,
                                    account_currency,
                                    converted_amount_picos,
                                    received_at,
                                )| {
                                    let account = account_by_id.get(&credit_account_id).ok_or_else(
                                        || {
                                            integrity(
                                                "credit consumption settlement has no account",
                                            )
                                        },
                                    )?;
                                    if account.currency
                                        != parse_account_currency(&account_currency)?
                                    {
                                        return Err(integrity(
                                            "credit consumption settlement currency disagrees with account",
                                        ));
                                    }
                                    Ok(CreditConsumptionSettlement {
                                        api_key_id: account.api_key_id,
                                        credit_account_id,
                                        request_record_id,
                                        received_at,
                                        status: parse_settlement_status(&status)?,
                                        account_currency: account.currency,
                                        converted_amount_picos,
                                    })
                                },
                            )
                            .collect::<Result<Vec<_>, CreditAccountRepositoryError>>()?;
                        let transactions = transaction_rows
                            .into_iter()
                            .map(
                                |(
                                    credit_account_id,
                                    request_record_id,
                                    amount_picos,
                                    received_at,
                                )| {
                                    let request_record_id = request_record_id.ok_or_else(|| {
                                        integrity(
                                            "COST_DEBIT transaction has no request association",
                                        )
                                    })?;
                                    let account = account_by_id.get(&credit_account_id).ok_or_else(
                                        || {
                                            integrity(
                                                "credit consumption transaction has no account",
                                            )
                                        },
                                    )?;
                                    Ok(CreditConsumptionTransaction {
                                        api_key_id: account.api_key_id,
                                        credit_account_id,
                                        request_record_id,
                                        received_at,
                                        amount_picos,
                                    })
                                },
                            )
                            .collect::<Result<Vec<_>, CreditAccountRepositoryError>>()?;
                        Ok(CreditConsumptionBatch {
                            accounts: account_by_id.values().cloned().collect(),
                            settlements,
                            transactions,
                        })
                    })
                })
            })
            .await
    }
}

fn parse_account_currency(value: &str) -> Result<AccountCurrency, CreditAccountRepositoryError> {
    value
        .parse()
        .map_err(|_| integrity("invalid persisted credit consumption account currency"))
}

fn parse_settlement_status(
    value: &str,
) -> Result<CreditSettlementStatus, CreditAccountRepositoryError> {
    match value {
        "SETTLED" => Ok(CreditSettlementStatus::Settled),
        "PARTIALLY_SETTLED" => Ok(CreditSettlementStatus::PartiallySettled),
        "UNSETTLED" => Ok(CreditSettlementStatus::Unsettled),
        _ => Err(integrity(
            "invalid persisted credit consumption settlement status",
        )),
    }
}
