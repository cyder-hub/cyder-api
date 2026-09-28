use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use {
    crate::service::cost_analysis::{
        CostAnalysisBucket, CostAnalysisInterval, CostAnalysisTimezone, resolve_effective_timezone,
        time::plan_cost_analysis_buckets,
    },
    cyder_database::{
        credit_account::{
            CREDIT_CONSUMPTION_BATCH_SIZE, CreditAccountRepository, CreditConsumptionSettlement,
            CreditConsumptionTransaction, USER_CONSUMPTION_BATCH_SIZE,
        },
        runtime::DatabaseWorkload,
    },
    cyder_domain::{
        cost::analysis::{CostAnalysisTimeRange, MAX_ANALYSIS_RANGE_MS},
        credit::{AccountCurrency, CreditSettlementStatus},
    },
};

use super::{CreditAccountAdminError, CreditAccountAdminService};

const MAX_CONSUMPTION_API_KEY_IDS: usize = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreditConsumptionInterval {
    Hour,
    Day,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreditConsumptionQueryRequest {
    pub range: CostAnalysisTimeRange,
    pub timezone: Option<String>,
    pub interval: CreditConsumptionInterval,
    pub api_key_ids: Vec<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreditConsumptionCoverage {
    pub settled_request_count: u64,
    pub zero_settled_request_count: u64,
    pub partially_settled_request_count: u64,
    pub unsettled_request_count: u64,
    pub unavailable_request_count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreditConsumptionSettlementState {
    Settled,
    ZeroSettled,
    PartiallySettled,
    Unsettled,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreditConsumptionTrendPoint {
    pub bucket: CostAnalysisBucket,
    pub amount_picos: String,
    pub debit_request_count: u64,
    pub settlement_states: CreditConsumptionCoverage,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreditConsumptionAccountView {
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub currency_code: AccountCurrency,
    pub amount_picos: String,
    pub debit_request_count: u64,
    pub settlement_states: CreditConsumptionCoverage,
    pub trend: Vec<CreditConsumptionTrendPoint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreditConsumptionQueryResponse {
    pub range: CostAnalysisTimeRange,
    pub effective_timezone: String,
    pub interval: CreditConsumptionInterval,
    pub items: Vec<CreditConsumptionAccountView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserConsumptionQueryRequest {
    pub range: CostAnalysisTimeRange,
    pub timezone: Option<String>,
    pub interval: CreditConsumptionInterval,
    pub user_ids: Vec<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UserConsumptionAccountView {
    pub user_id: i64,
    pub credit_account_id: i64,
    pub currency_code: AccountCurrency,
    pub amount_picos: String,
    pub debit_request_count: u64,
    pub settlement_states: CreditConsumptionCoverage,
    pub trend: Vec<CreditConsumptionTrendPoint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UserConsumptionQueryResponse {
    pub range: CostAnalysisTimeRange,
    pub effective_timezone: String,
    pub interval: CreditConsumptionInterval,
    pub items: Vec<UserConsumptionAccountView>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CoverageAccumulator {
    settled_request_count: u64,
    zero_settled_request_count: u64,
    partially_settled_request_count: u64,
    unsettled_request_count: u64,
    unavailable_request_count: u64,
}

impl CoverageAccumulator {
    fn add(
        &mut self,
        state: CreditConsumptionSettlementState,
    ) -> Result<(), CreditAccountAdminError> {
        let target = match state {
            CreditConsumptionSettlementState::Settled => &mut self.settled_request_count,
            CreditConsumptionSettlementState::ZeroSettled => &mut self.zero_settled_request_count,
            CreditConsumptionSettlementState::PartiallySettled => {
                &mut self.partially_settled_request_count
            }
            CreditConsumptionSettlementState::Unsettled => &mut self.unsettled_request_count,
            CreditConsumptionSettlementState::Unavailable => &mut self.unavailable_request_count,
        };
        *target = target.checked_add(1).ok_or_else(|| {
            CreditAccountAdminError::ConsumptionValidation(
                "credit consumption count is out of range".into(),
            )
        })?;
        Ok(())
    }

    const fn view(self) -> CreditConsumptionCoverage {
        CreditConsumptionCoverage {
            settled_request_count: self.settled_request_count,
            zero_settled_request_count: self.zero_settled_request_count,
            partially_settled_request_count: self.partially_settled_request_count,
            unsettled_request_count: self.unsettled_request_count,
            unavailable_request_count: self.unavailable_request_count,
        }
    }
}

#[derive(Clone, Debug)]
struct BucketAccumulator {
    bucket: CostAnalysisBucket,
    amount_picos: i128,
    debit_request_count: u64,
    settlement_states: CoverageAccumulator,
}

#[derive(Clone, Debug)]
struct AccountAccumulator {
    owner_id: i64,
    credit_account_id: i64,
    currency_code: AccountCurrency,
    amount_picos: i128,
    debit_request_count: u64,
    settlement_states: CoverageAccumulator,
    trend: Vec<BucketAccumulator>,
}

impl AccountAccumulator {
    fn new(
        owner_id: i64,
        credit_account_id: i64,
        currency_code: AccountCurrency,
        buckets: &[CostAnalysisBucket],
    ) -> Self {
        Self {
            owner_id,
            credit_account_id,
            currency_code,
            amount_picos: 0,
            debit_request_count: 0,
            settlement_states: CoverageAccumulator::default(),
            trend: buckets
                .iter()
                .cloned()
                .map(|bucket| BucketAccumulator {
                    bucket,
                    amount_picos: 0,
                    debit_request_count: 0,
                    settlement_states: CoverageAccumulator::default(),
                })
                .collect(),
        }
    }

    fn apply(
        &mut self,
        received_at: i64,
        state: CreditConsumptionSettlementState,
        debit_amount_picos: Option<i64>,
    ) -> Result<(), CreditAccountAdminError> {
        self.settlement_states.add(state)?;
        let bucket_index = self
            .trend
            .partition_point(|bucket| bucket.bucket.bucket_end_ms <= received_at);
        let bucket = self.trend.get_mut(bucket_index).filter(|bucket| {
            bucket.bucket.bucket_start_ms <= received_at
                && received_at < bucket.bucket.bucket_end_ms
        });
        let Some(bucket) = bucket else {
            return Err(CreditAccountAdminError::ConsumptionValidation(
                "request received_at is outside the planned consumption buckets".into(),
            ));
        };
        bucket.settlement_states.add(state)?;

        if let Some(amount_picos) = debit_amount_picos {
            if amount_picos <= 0 {
                return Err(CreditAccountAdminError::ConsumptionValidation(
                    "COST_DEBIT amount must be negative".into(),
                ));
            }
            self.amount_picos = self
                .amount_picos
                .checked_add(i128::from(amount_picos))
                .ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation(
                        "credit consumption amount is out of range".into(),
                    )
                })?;
            self.debit_request_count =
                self.debit_request_count.checked_add(1).ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation(
                        "credit consumption count is out of range".into(),
                    )
                })?;
            bucket.amount_picos = bucket
                .amount_picos
                .checked_add(i128::from(amount_picos))
                .ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation(
                        "credit consumption amount is out of range".into(),
                    )
                })?;
            bucket.debit_request_count =
                bucket.debit_request_count.checked_add(1).ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation(
                        "credit consumption count is out of range".into(),
                    )
                })?;
        }
        Ok(())
    }

    fn finish(self) -> CreditConsumptionAccountView {
        CreditConsumptionAccountView {
            api_key_id: self.owner_id,
            credit_account_id: self.credit_account_id,
            currency_code: self.currency_code,
            amount_picos: self.amount_picos.to_string(),
            debit_request_count: self.debit_request_count,
            settlement_states: self.settlement_states.view(),
            trend: self
                .trend
                .into_iter()
                .map(|bucket| CreditConsumptionTrendPoint {
                    bucket: bucket.bucket,
                    amount_picos: bucket.amount_picos.to_string(),
                    debit_request_count: bucket.debit_request_count,
                    settlement_states: bucket.settlement_states.view(),
                })
                .collect(),
        }
    }

    fn finish_user(self) -> UserConsumptionAccountView {
        let view = self.finish();
        UserConsumptionAccountView {
            user_id: view.api_key_id,
            credit_account_id: view.credit_account_id,
            currency_code: view.currency_code,
            amount_picos: view.amount_picos,
            debit_request_count: view.debit_request_count,
            settlement_states: view.settlement_states,
            trend: view.trend,
        }
    }
}

impl CreditAccountAdminService {
    pub async fn query_user_consumption(
        &self,
        request: UserConsumptionQueryRequest,
        server_timezone: CostAnalysisTimezone,
    ) -> Result<UserConsumptionQueryResponse, CreditAccountAdminError> {
        if request.user_ids.is_empty()
            || request.user_ids.len() > 5_000
            || request.user_ids.iter().any(|id| *id <= 0)
            || request
                .user_ids
                .iter()
                .copied()
                .collect::<BTreeSet<_>>()
                .len()
                != request.user_ids.len()
        {
            return Err(CreditAccountAdminError::ConsumptionValidation(
                "user_ids must contain 1 to 5000 distinct positive IDs".into(),
            ));
        }
        let range =
            CostAnalysisTimeRange::try_new(request.range.start_time, request.range.end_time)
                .map_err(|error| {
                    CreditAccountAdminError::ConsumptionValidation(error.to_string())
                })?;
        let timezone = resolve_effective_timezone(request.timezone.as_deref(), server_timezone)
            .map_err(|error| CreditAccountAdminError::ConsumptionValidation(error.to_string()))?;
        let interval = match request.interval {
            CreditConsumptionInterval::Hour => CostAnalysisInterval::Hour,
            CreditConsumptionInterval::Day => CostAnalysisInterval::Day,
        };
        let (_, buckets) = plan_cost_analysis_buckets(range, timezone, interval)
            .map_err(|error| CreditAccountAdminError::ConsumptionValidation(error.to_string()))?;
        let database = self.mutation_runner.database();
        let mut accounts = BTreeMap::new();
        let mut account_id_by_user = BTreeMap::new();
        let mut settlements = Vec::new();
        let mut transactions = Vec::new();
        for users in request.user_ids.chunks(USER_CONSUMPTION_BATCH_SIZE) {
            let batch = CreditAccountRepository::load_user_consumption_batch(
                &database,
                users,
                range,
                DatabaseWorkload::Foreground,
            )
            .await?;
            for account in batch.accounts {
                let currency = account
                    .currency_code
                    .parse::<AccountCurrency>()
                    .map_err(|_| {
                        CreditAccountAdminError::ConsumptionValidation(
                            "invalid persisted User account currency".into(),
                        )
                    })?;
                if account_id_by_user
                    .insert(account.user_id, account.account_id)
                    .is_some()
                {
                    return Err(CreditAccountAdminError::ConsumptionValidation(
                        "User has multiple accounts".into(),
                    ));
                }
                accounts.insert(
                    account.account_id,
                    AccountAccumulator::new(
                        account.user_id,
                        account.account_id,
                        currency,
                        &buckets,
                    ),
                );
            }
            for settlement in batch.settlements {
                let status = match settlement.status.as_str() {
                    "SETTLED" => CreditSettlementStatus::Settled,
                    "PARTIALLY_SETTLED" => CreditSettlementStatus::PartiallySettled,
                    "UNSETTLED" => CreditSettlementStatus::Unsettled,
                    _ => {
                        return Err(CreditAccountAdminError::ConsumptionValidation(
                            "invalid persisted User settlement status".into(),
                        ));
                    }
                };
                let currency = settlement
                    .currency_code
                    .parse::<AccountCurrency>()
                    .map_err(|_| {
                        CreditAccountAdminError::ConsumptionValidation(
                            "invalid persisted User settlement currency".into(),
                        )
                    })?;
                if accounts
                    .get(&settlement.account_id)
                    .is_none_or(|account| account.currency_code != currency)
                {
                    return Err(CreditAccountAdminError::ConsumptionValidation(
                        "User settlement currency disagrees with account".into(),
                    ));
                }
                settlements.push(CreditConsumptionSettlement {
                    api_key_id: settlement.api_key_id,
                    credit_account_id: settlement.account_id,
                    request_record_id: settlement.request_record_id,
                    received_at: settlement.received_at,
                    status,
                    account_currency: currency,
                    converted_amount_picos: settlement.converted_amount_picos,
                });
            }
            for debit in batch.debits {
                transactions.push(CreditConsumptionTransaction {
                    api_key_id: debit.api_key_id,
                    credit_account_id: debit.account_id,
                    request_record_id: debit.request_record_id,
                    received_at: debit.received_at,
                    amount_picos: debit.amount_picos,
                });
            }
        }
        if account_id_by_user.len() != request.user_ids.len() {
            return Err(CreditAccountAdminError::ConsumptionValidation(
                "one or more Users have no account".into(),
            ));
        }
        let mut transactions_by_request = BTreeMap::new();
        for transaction in transactions {
            if transactions_by_request
                .insert(
                    (transaction.credit_account_id, transaction.request_record_id),
                    transaction,
                )
                .is_some()
            {
                return Err(CreditAccountAdminError::ConsumptionValidation(
                    "request has multiple COST_DEBIT transactions".into(),
                ));
            }
        }
        for settlement in settlements {
            let transaction = transactions_by_request
                .remove(&(settlement.credit_account_id, settlement.request_record_id));
            let (state, amount) = classify_settlement(&settlement, transaction.as_ref());
            accounts
                .get_mut(&settlement.credit_account_id)
                .ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation(
                        "User settlement account missing".into(),
                    )
                })?
                .apply(settlement.received_at, state, amount)?;
        }
        for transaction in transactions_by_request.into_values() {
            accounts
                .get_mut(&transaction.credit_account_id)
                .ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation(
                        "User debit account missing".into(),
                    )
                })?
                .apply(
                    transaction.received_at,
                    CreditConsumptionSettlementState::Unavailable,
                    valid_debit_amount(transaction.amount_picos),
                )?;
        }
        let items = request
            .user_ids
            .iter()
            .map(|user_id| {
                let account_id = account_id_by_user.get(user_id).ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation("User account missing".into())
                })?;
                accounts
                    .remove(account_id)
                    .map(AccountAccumulator::finish_user)
                    .ok_or_else(|| {
                        CreditAccountAdminError::ConsumptionValidation(
                            "User consumption accumulator missing".into(),
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(UserConsumptionQueryResponse {
            range,
            effective_timezone: timezone.name().to_string(),
            interval: request.interval,
            items,
        })
    }

    pub async fn query_consumption(
        &self,
        request: CreditConsumptionQueryRequest,
        server_timezone: CostAnalysisTimezone,
    ) -> Result<CreditConsumptionQueryResponse, CreditAccountAdminError> {
        if request.api_key_ids.is_empty()
            || request.api_key_ids.len() > MAX_CONSUMPTION_API_KEY_IDS
            || request.api_key_ids.iter().any(|id| *id <= 0)
        {
            return Err(CreditAccountAdminError::ConsumptionValidation(
                "api_key_ids must contain 1 to 5000 positive IDs".into(),
            ));
        }
        let unique_ids = request.api_key_ids.iter().copied().collect::<BTreeSet<_>>();
        if unique_ids.len() != request.api_key_ids.len() {
            return Err(CreditAccountAdminError::ConsumptionValidation(
                "api_key_ids must not contain duplicates".into(),
            ));
        }
        let range =
            CostAnalysisTimeRange::try_new(request.range.start_time, request.range.end_time)
                .map_err(|error| {
                    CreditAccountAdminError::ConsumptionValidation(error.to_string())
                })?;
        let timezone = resolve_effective_timezone(request.timezone.as_deref(), server_timezone)
            .map_err(|error| CreditAccountAdminError::ConsumptionValidation(error.to_string()))?;
        let cost_interval = match request.interval {
            CreditConsumptionInterval::Hour => CostAnalysisInterval::Hour,
            CreditConsumptionInterval::Day => CostAnalysisInterval::Day,
        };
        let (_, buckets) = plan_cost_analysis_buckets(range, timezone, cost_interval)
            .map_err(|error| CreditAccountAdminError::ConsumptionValidation(error.to_string()))?;
        if range.span_ms() > MAX_ANALYSIS_RANGE_MS {
            return Err(CreditAccountAdminError::ConsumptionValidation(
                "credit consumption range is too large".into(),
            ));
        }

        let database = self.mutation_runner.database();
        let mut accounts = BTreeMap::new();
        let mut account_id_by_api_key = BTreeMap::new();
        let mut settlements = Vec::new();
        let mut transactions = Vec::new();
        for api_key_batch in request.api_key_ids.chunks(CREDIT_CONSUMPTION_BATCH_SIZE) {
            let batch = CreditAccountRepository::load_consumption_batch(
                &database,
                api_key_batch,
                range,
                DatabaseWorkload::Foreground,
            )
            .await?;
            for account in batch.accounts {
                if account_id_by_api_key
                    .insert(account.api_key_id, account.credit_account_id)
                    .is_some()
                {
                    return Err(CreditAccountAdminError::ConsumptionValidation(
                        "an API key has multiple credit accounts".into(),
                    ));
                }
                accounts.insert(account.credit_account_id, account);
            }
            settlements.extend(batch.settlements);
            transactions.extend(batch.transactions);
        }
        if accounts.len() != request.api_key_ids.len() {
            let missing = request
                .api_key_ids
                .iter()
                .copied()
                .find(|api_key_id| !account_id_by_api_key.contains_key(api_key_id))
                .unwrap_or_default();
            return Err(CreditAccountAdminError::Account(
                cyder_database::credit_account::CreditAccountRepositoryError::AccountNotFound(
                    missing,
                ),
            ));
        }

        let mut accumulators = accounts
            .values()
            .map(|account| {
                (
                    account.credit_account_id,
                    AccountAccumulator::new(
                        account.api_key_id,
                        account.credit_account_id,
                        account.currency,
                        &buckets,
                    ),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut transactions_by_request = BTreeMap::new();
        for transaction in transactions {
            if transactions_by_request
                .insert(
                    (transaction.credit_account_id, transaction.request_record_id),
                    transaction,
                )
                .is_some()
            {
                return Err(CreditAccountAdminError::ConsumptionValidation(
                    "a request has multiple COST_DEBIT transactions".into(),
                ));
            }
        }

        for settlement in settlements {
            let transaction = transactions_by_request
                .remove(&(settlement.credit_account_id, settlement.request_record_id));
            let (state, debit_amount_picos) =
                classify_settlement(&settlement, transaction.as_ref());
            accumulators
                .get_mut(&settlement.credit_account_id)
                .ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation(
                        "settlement account disappeared during aggregation".into(),
                    )
                })?
                .apply(settlement.received_at, state, debit_amount_picos)?;
        }
        for transaction in transactions_by_request.into_values() {
            accumulators
                .get_mut(&transaction.credit_account_id)
                .ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation(
                        "transaction account disappeared during aggregation".into(),
                    )
                })?
                .apply(
                    transaction.received_at,
                    CreditConsumptionSettlementState::Unavailable,
                    valid_debit_amount(transaction.amount_picos),
                )?;
        }

        let items = request
            .api_key_ids
            .iter()
            .map(|api_key_id| {
                let account_id = account_id_by_api_key.get(api_key_id).ok_or_else(|| {
                    CreditAccountAdminError::ConsumptionValidation(
                        "API-key account disappeared during output".into(),
                    )
                })?;
                accumulators
                    .remove(account_id)
                    .map(AccountAccumulator::finish)
                    .ok_or_else(|| {
                        CreditAccountAdminError::ConsumptionValidation(
                            "API-key consumption accumulator disappeared during output".into(),
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(CreditConsumptionQueryResponse {
            range,
            effective_timezone: timezone.name().to_string(),
            interval: request.interval,
            items,
        })
    }
}

fn valid_debit_amount(amount_picos: i64) -> Option<i64> {
    (amount_picos < 0)
        .then(|| amount_picos.checked_neg())
        .flatten()
}

fn classify_settlement(
    settlement: &CreditConsumptionSettlement,
    transaction: Option<&CreditConsumptionTransaction>,
) -> (CreditConsumptionSettlementState, Option<i64>) {
    let debit_amount_picos = transaction.and_then(|transaction| {
        valid_debit_amount(transaction.amount_picos).filter(|amount| {
            settlement
                .converted_amount_picos
                .is_some_and(|converted| converted == *amount)
        })
    });
    let transaction_amount_picos =
        transaction.and_then(|transaction| valid_debit_amount(transaction.amount_picos));
    let state = match settlement.status {
        CreditSettlementStatus::Settled => match settlement.converted_amount_picos {
            Some(0) if transaction.is_none() => CreditConsumptionSettlementState::ZeroSettled,
            Some(amount) if amount > 0 && debit_amount_picos == Some(amount) => {
                CreditConsumptionSettlementState::Settled
            }
            _ => CreditConsumptionSettlementState::Unavailable,
        },
        CreditSettlementStatus::PartiallySettled => {
            if settlement
                .converted_amount_picos
                .is_some_and(|amount| amount >= 0)
                && (settlement.converted_amount_picos == Some(0) && transaction.is_none()
                    || debit_amount_picos.is_some())
            {
                CreditConsumptionSettlementState::PartiallySettled
            } else {
                CreditConsumptionSettlementState::Unavailable
            }
        }
        CreditSettlementStatus::Unsettled => {
            if settlement.converted_amount_picos.is_none() && transaction.is_none() {
                CreditConsumptionSettlementState::Unsettled
            } else {
                CreditConsumptionSettlementState::Unavailable
            }
        }
    };
    (state, transaction_amount_picos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settlement(
        status: CreditSettlementStatus,
        converted_amount_picos: Option<i64>,
    ) -> CreditConsumptionSettlement {
        CreditConsumptionSettlement {
            api_key_id: 1,
            credit_account_id: 101,
            request_record_id: 501,
            received_at: 10,
            status,
            account_currency: AccountCurrency::Usd,
            converted_amount_picos,
        }
    }

    fn transaction(amount_picos: i64) -> CreditConsumptionTransaction {
        CreditConsumptionTransaction {
            api_key_id: 1,
            credit_account_id: 101,
            request_record_id: 501,
            received_at: 10,
            amount_picos,
        }
    }

    #[test]
    fn settlement_state_distinguishes_zero_partial_unsettled_and_invalid_links() {
        assert_eq!(
            classify_settlement(&settlement(CreditSettlementStatus::Settled, Some(0)), None,),
            (CreditConsumptionSettlementState::ZeroSettled, None)
        );
        assert_eq!(
            classify_settlement(
                &settlement(CreditSettlementStatus::Settled, Some(7)),
                Some(&transaction(-7)),
            ),
            (CreditConsumptionSettlementState::Settled, Some(7))
        );
        assert_eq!(
            classify_settlement(
                &settlement(CreditSettlementStatus::PartiallySettled, Some(3)),
                Some(&transaction(-3)),
            ),
            (CreditConsumptionSettlementState::PartiallySettled, Some(3))
        );
        assert_eq!(
            classify_settlement(&settlement(CreditSettlementStatus::Unsettled, None), None,),
            (CreditConsumptionSettlementState::Unsettled, None)
        );
        assert_eq!(
            classify_settlement(
                &settlement(CreditSettlementStatus::Settled, Some(7)),
                Some(&transaction(-8)),
            ),
            (CreditConsumptionSettlementState::Unavailable, Some(8))
        );
    }

    #[test]
    fn accumulator_keeps_picos_exact_and_tracks_bucket_coverage() {
        let account = cyder_database::credit_account::CreditConsumptionAccount {
            api_key_id: 1,
            credit_account_id: 101,
            currency: AccountCurrency::Usd,
        };
        let bucket = CostAnalysisBucket {
            bucket_start_ms: 0,
            bucket_end_ms: 100,
            local_start: "1970-01-01T00:00:00+00:00".to_string(),
            local_end: "1970-01-01T00:01:40+00:00".to_string(),
            utc_offset_seconds: 0,
            partial_start: false,
            partial_end: false,
        };
        let mut accumulator = AccountAccumulator::new(
            account.api_key_id,
            account.credit_account_id,
            account.currency,
            &[bucket],
        );
        accumulator
            .apply(10, CreditConsumptionSettlementState::Settled, Some(1))
            .unwrap();
        accumulator
            .apply(
                20,
                CreditConsumptionSettlementState::PartiallySettled,
                Some(2),
            )
            .unwrap();
        let view = accumulator.finish();
        assert_eq!(view.amount_picos, "3");
        assert_eq!(view.debit_request_count, 2);
        assert_eq!(view.settlement_states.settled_request_count, 1);
        assert_eq!(view.settlement_states.partially_settled_request_count, 1);
        assert_eq!(view.trend[0].amount_picos, "3");
        assert_eq!(view.trend[0].debit_request_count, 2);
    }
}
