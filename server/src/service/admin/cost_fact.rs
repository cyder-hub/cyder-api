use std::sync::Arc;

use serde::Serialize;
use thiserror::Error;

use crate::{
    controller::BaseError,
    cost::rating::{CostFactDraft, ReportedCostEvidence, ReportedCostProfile, ReportedCostState},
    credit::CreditSettlementStatus,
    database::{
        cost_fact::{CostFactRepository, CostFactRepositoryError},
        credit_account::{
            CreditAccountRepository, CreditAccountRepositoryError, PersistedCreditSettlement,
        },
        reported_cost_evidence::{
            ReportedCostEvidenceRepository, ReportedCostEvidenceRepositoryError,
        },
        request_record::RequestRecordRepository,
    },
};

use super::mutation::AdminMutationRunner;

#[derive(Debug, Error)]
pub enum CostFactAdminError {
    #[error("RequestRecord {request_id} was not found")]
    RequestNotFound { request_id: String },
    #[error(transparent)]
    CostFactRepository(#[from] CostFactRepositoryError),
    #[error(transparent)]
    ReportedRepository(#[from] ReportedCostEvidenceRepositoryError),
    #[error(transparent)]
    CreditRepository(#[from] CreditAccountRepositoryError),
    #[error("CostFact request evidence read failed")]
    Database,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReportedCostDetailsView {
    pub json: String,
    pub original_size_bytes: i64,
    pub sha256: String,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReportedCostView {
    pub profile: ReportedCostProfile,
    pub state: ReportedCostState,
    pub currency_code: Option<&'static str>,
    pub amount_picos: Option<i64>,
    pub raw_scalar: Option<String>,
    pub json_path: Option<String>,
    pub details: Option<ReportedCostDetailsView>,
    pub error_code: Option<String>,
    pub observed_at: i64,
}

impl From<&ReportedCostEvidence> for ReportedCostView {
    fn from(evidence: &ReportedCostEvidence) -> Self {
        Self {
            profile: evidence.profile(),
            state: evidence.state(),
            currency_code: evidence.amount().map(|_| "USD"),
            amount_picos: evidence.amount().map(|value| value.amount_picos()),
            raw_scalar: evidence.raw_scalar().map(str::to_string),
            json_path: evidence.json_path().map(str::to_string),
            details: evidence.details().map(|details| ReportedCostDetailsView {
                json: details.json().to_string(),
                original_size_bytes: details.original_size_bytes(),
                sha256: details.sha256().as_hex(),
                truncated: details.truncated(),
            }),
            error_code: evidence.error_code().map(str::to_string),
            observed_at: evidence.observed_at(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostComparisonState {
    Comparable,
    DifferenceOnly,
    Incomparable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostComparisonReason {
    LocalZero,
    LocalNotRated,
    ReportedEvidenceMissing,
    ReportedAbsent,
    ReportedInvalid,
    CurrencyMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostComparison {
    pub state: CostComparisonState,
    pub difference_picos: Option<i64>,
    pub difference_ratio: Option<String>,
    pub reason: Option<CostComparisonReason>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LocalCostFactView {
    pub created_at: i64,
    pub fact: CostFactDraft,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditSettlementView {
    pub id: i64,
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub fx_rate_fact_id: i64,
    pub status: CreditSettlementStatus,
    pub source_currency: Option<String>,
    pub source_amount_picos: Option<i64>,
    pub account_currency: &'static str,
    pub converted_amount_picos: Option<i64>,
    pub credit_transaction_id: Option<i64>,
    pub unknown_exposure_delta: u64,
    pub failure_reason: Option<String>,
    pub created_at: i64,
}

impl CreditSettlementView {
    fn from_persisted(value: PersistedCreditSettlement, api_key_id: i64) -> Self {
        Self {
            id: value.id,
            api_key_id,
            credit_account_id: value.credit_account_id,
            fx_rate_fact_id: value.fx_rate_fact_id,
            status: value.status,
            source_currency: value.source_currency,
            source_amount_picos: value.source_amount_picos,
            account_currency: value.account_currency.as_str(),
            converted_amount_picos: value.converted_amount_picos,
            credit_transaction_id: value.credit_transaction_id,
            unknown_exposure_delta: value.unknown_exposure_delta,
            failure_reason: value.failure_reason,
            created_at: value.created_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactView {
    pub request_id: String,
    pub local: Option<LocalCostFactView>,
    pub reported: Option<ReportedCostView>,
    pub comparison: CostComparison,
    pub settlement: Option<CreditSettlementView>,
}

pub struct CostFactAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl CostFactAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn get(&self, request_id: &str) -> Result<CostFactView, CostFactAdminError> {
        let row = RequestRecordRepository::get_by_request_id(
            &self.mutation_runner.database(),
            request_id,
        )
        .await
        .map_err(|error| map_request_read_error(error, request_id))?;
        let request_record_id = row.record_id();
        let api_key_id = row.api_key_id;
        let local = CostFactRepository::load(&self.mutation_runner.database(), request_record_id)
            .await?
            .map(|persisted| LocalCostFactView {
                created_at: persisted.created_at,
                fact: persisted.fact,
            });
        let reported = ReportedCostEvidenceRepository::load(
            &self.mutation_runner.database(),
            request_record_id,
        )
        .await?
        .map(|persisted| ReportedCostView::from(&persisted.evidence));
        let comparison = compare_costs(local.as_ref(), reported.as_ref());
        let settlement = CreditAccountRepository::load_settlement_by_request(
            &self.mutation_runner.database(),
            request_record_id,
        )
        .await?
        .map(|value| CreditSettlementView::from_persisted(value, api_key_id));
        Ok(CostFactView {
            request_id: request_id.to_string(),
            local,
            reported,
            comparison,
            settlement,
        })
    }
}

fn map_request_read_error(error: BaseError, request_id: &str) -> CostFactAdminError {
    match error {
        BaseError::NotFound(_) => CostFactAdminError::RequestNotFound {
            request_id: request_id.to_string(),
        },
        BaseError::ParamInvalid(_)
        | BaseError::DatabaseFatal(_)
        | BaseError::DatabaseDup(_)
        | BaseError::ApiKeySecretUnavailable
        | BaseError::ProviderApiKeySecretUnavailable
        | BaseError::ProviderRuntimeRefreshFailed
        | BaseError::Unauthorized(_)
        | BaseError::StoreError(_)
        | BaseError::InternalServerError(_) => CostFactAdminError::Database,
    }
}

fn compare_costs(
    local: Option<&LocalCostFactView>,
    reported: Option<&ReportedCostView>,
) -> CostComparison {
    let Some(local) = local.and_then(|value| value.fact.calculated()) else {
        return incomparable(CostComparisonReason::LocalNotRated);
    };
    let Some(reported) = reported else {
        return incomparable(CostComparisonReason::ReportedEvidenceMissing);
    };
    let Some(reported_amount) = reported.amount_picos else {
        return incomparable(match reported.state {
            ReportedCostState::Absent => CostComparisonReason::ReportedAbsent,
            ReportedCostState::Invalid => CostComparisonReason::ReportedInvalid,
            ReportedCostState::Reported => CostComparisonReason::ReportedEvidenceMissing,
        });
    };
    if local.currency.as_str() != reported.currency_code.unwrap_or("USD") {
        return incomparable(CostComparisonReason::CurrencyMismatch);
    }
    let difference = reported_amount - local.amount_picos;
    if local.amount_picos == 0 {
        return CostComparison {
            state: CostComparisonState::DifferenceOnly,
            difference_picos: Some(difference),
            difference_ratio: None,
            reason: Some(CostComparisonReason::LocalZero),
        };
    }
    CostComparison {
        state: CostComparisonState::Comparable,
        difference_picos: Some(difference),
        difference_ratio: Some(decimal_ratio(difference, local.amount_picos)),
        reason: None,
    }
}

fn incomparable(reason: CostComparisonReason) -> CostComparison {
    CostComparison {
        state: CostComparisonState::Incomparable,
        difference_picos: None,
        difference_ratio: None,
        reason: Some(reason),
    }
}

fn decimal_ratio(numerator: i64, denominator: i64) -> String {
    const SCALE: i128 = 1_000_000_000_000;
    let numerator = i128::from(numerator);
    let denominator = i128::from(denominator);
    let negative = numerator < 0;
    let absolute = numerator.abs();
    let scaled = (absolute * SCALE + denominator / 2) / denominator;
    let whole = scaled / SCALE;
    let remainder = scaled % SCALE;
    let sign = if negative && scaled != 0 { "-" } else { "" };
    if remainder == 0 {
        return format!("{sign}{whole}");
    }
    let fractional = format!("{remainder:012}");
    format!("{sign}{whole}.{}", fractional.trim_end_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credit::AccountCurrency;

    #[test]
    fn decimal_ratio_is_exactly_formatted_without_float() {
        assert_eq!(decimal_ratio(1, 2), "0.5");
        assert_eq!(decimal_ratio(-1, 4), "-0.25");
        assert_eq!(decimal_ratio(2, 1), "2");
    }

    #[test]
    fn missing_local_fact_is_explicitly_incomparable() {
        assert_eq!(
            compare_costs(None, None),
            CostComparison {
                state: CostComparisonState::Incomparable,
                difference_picos: None,
                difference_ratio: None,
                reason: Some(CostComparisonReason::LocalNotRated),
            }
        );
    }

    #[test]
    fn settlement_view_keeps_source_and_account_amounts_distinct() {
        let view = CreditSettlementView::from_persisted(
            PersistedCreditSettlement {
                id: 7,
                request_record_id: 8,
                cost_fact_id: 9,
                credit_account_id: 10,
                fx_rate_fact_id: 11,
                status: CreditSettlementStatus::PartiallySettled,
                source_currency: Some("USD".to_string()),
                source_amount_picos: Some(125),
                account_currency: AccountCurrency::Cny,
                converted_amount_picos: Some(900),
                credit_transaction_id: Some(12),
                unknown_exposure_delta: 1,
                failure_reason: None,
                created_at: 13,
            },
            14,
        );

        assert_eq!(view.api_key_id, 14);
        assert_eq!(view.source_currency.as_deref(), Some("USD"));
        assert_eq!(view.source_amount_picos, Some(125));
        assert_eq!(view.account_currency, "CNY");
        assert_eq!(view.converted_amount_picos, Some(900));
        assert_eq!(view.unknown_exposure_delta, 1);
    }
}
