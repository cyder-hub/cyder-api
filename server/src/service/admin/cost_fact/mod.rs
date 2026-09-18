use std::sync::Arc;

use serde::Serialize;
use thiserror::Error;

use {
    cyder_database::{
        cost_fact::{CostFactRepository, CostFactRepositoryError},
        cost_usd::{PersistedUsdCostFact, PersistedUsdInitialPayload},
        credit_account::{
            CreditAccountRepository, CreditAccountRepositoryError, PersistedCreditSettlement,
        },
        error::PersistenceError,
        request_record::{RequestRecordRepository, RequestUsdEvidence},
    },
    cyder_domain::cost::rating::{
        AdjustmentMathV1, CostFactContextV2, CostFactIssue, CostFactLine, MoneyPicos, RatingStatus,
        SelectedBandV1, StoredCostFactV2,
    },
    cyder_domain::cost::{
        UsdCaptureSource, UsdCostCoverage, UsdFxSnapshot, UsdUnavailableReason, UsdValuation,
    },
    cyder_domain::credit::CreditSettlementStatus,
    cyder_domain::enums::{BillingMode, CostNonBillableReason},
};

use super::mutation::AdminMutationRunner;

#[derive(Debug, Error)]
pub enum CostFactAdminError {
    #[error("RequestRecord {request_id} was not found")]
    RequestNotFound { request_id: String },
    #[error(transparent)]
    CostFactRepository(#[from] CostFactRepositoryError),
    #[error(transparent)]
    CreditRepository(#[from] CreditAccountRepositoryError),
    #[error("CostFact request evidence read failed")]
    Database,
}

impl CostFactAdminError {
    pub fn is_request_not_found(&self) -> bool {
        matches!(
            self,
            Self::RequestNotFound { .. }
                | Self::CostFactRepository(CostFactRepositoryError::RequestRecordNotFound(_))
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LocalCostFactView {
    pub created_at: i64,
    pub fact: CostFactDetailView,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactDetailView {
    pub schema_version: u16,
    pub engine_version: u16,
    pub billing_mode: BillingMode,
    pub non_billable_reason: Option<CostNonBillableReason>,
    pub status: RatingStatus,
    pub context: Option<CostFactContextV2>,
    pub calculated: Option<MoneyPicos>,
    pub known_subtotal: Option<MoneyPicos>,
    pub selected_band: Option<SelectedBandV1>,
    pub adjustment_math: Option<AdjustmentMathV1>,
    pub lines: Vec<CostFactLine>,
    pub issues: Vec<CostFactIssue>,
    pub input_fingerprint: String,
}

impl From<&StoredCostFactV2> for CostFactDetailView {
    fn from(fact: &StoredCostFactV2) -> Self {
        Self {
            schema_version: fact.schema_version(),
            engine_version: fact.engine_version(),
            billing_mode: fact.billing_mode(),
            non_billable_reason: fact.non_billable_reason(),
            status: fact.status(),
            context: fact.context().cloned(),
            calculated: fact.calculated().cloned(),
            known_subtotal: fact.known_subtotal().cloned(),
            selected_band: fact.selected_band().cloned(),
            adjustment_math: fact.adjustment_math(),
            lines: fact.lines().to_vec(),
            issues: fact.issues().to_vec(),
            input_fingerprint: fact.input_fingerprint().as_hex(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditSettlementView {
    pub request_record_id: i64,
    pub schema_version: i16,
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub fx_rate_fact_id: i64,
    pub status: CreditSettlementStatus,
    pub account_currency: &'static str,
    pub converted_amount_picos: Option<i64>,
    pub failure_reason: Option<String>,
    pub created_at: i64,
}

impl CreditSettlementView {
    fn from_persisted(value: PersistedCreditSettlement) -> Self {
        Self {
            request_record_id: value.request_record_id,
            schema_version: value.schema_version,
            api_key_id: value.api_key_id,
            credit_account_id: value.credit_account_id,
            fx_rate_fact_id: value.fx_rate_fact_id,
            status: value.status,
            account_currency: value.account_currency.as_str(),
            converted_amount_picos: value.converted_amount_picos,
            failure_reason: value.failure_reason,
            created_at: value.created_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactView {
    pub request_id: String,
    pub local: Option<LocalCostFactView>,
    pub settlement: Option<CreditSettlementView>,
    pub usd: UsdCostEvidenceView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsdCostEvidenceStatus {
    Available,
    Unavailable,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExactRatioView {
    pub numerator: String,
    pub denominator: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsdFxSnapshotView {
    pub source_currency_code: String,
    pub ratio: ExactRatioView,
    pub fact_id: Option<i64>,
    pub observation_id: Option<i64>,
    pub derivation: Option<cyder_domain::enums::FxRateDerivation>,
    pub provider: Option<cyder_domain::enums::FxRateProvider>,
    pub published_at: Option<i64>,
    pub observed_at: Option<i64>,
    pub effective_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsdSourceCostView {
    pub coverage: UsdCostCoverage,
    pub currency_code: Option<String>,
    pub amount_picos: Option<String>,
    pub pricing_at: i64,
    pub rating_fingerprint: String,
    pub detail_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsdCostFactView {
    pub schema_version: u16,
    pub request_record_id: i64,
    pub source: UsdSourceCostView,
    pub fx: UsdFxSnapshotView,
    pub usd_amount_picos: String,
    pub capture_source: UsdCaptureSource,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsdValuationView {
    Available {
        coverage: UsdCostCoverage,
        source_currency_code: String,
        source_amount_picos: String,
        usd_amount_picos: String,
        fx: UsdFxSnapshotView,
    },
    Unavailable {
        coverage: UsdCostCoverage,
        source_currency_code: Option<String>,
        source_amount_picos: Option<String>,
        reason: UsdUnavailableReason,
        fx: Option<UsdFxSnapshotView>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsdInitialCaptureView {
    pub source: UsdSourceCostView,
    pub valuation: UsdValuationView,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsdCostEvidenceView {
    pub status: UsdCostEvidenceStatus,
    pub fact: Option<UsdCostFactView>,
    pub initial: Option<UsdInitialCaptureView>,
}

fn exact_ratio(value: cyder_domain::fx::FxRatio) -> ExactRatioView {
    ExactRatioView {
        numerator: value.numerator().to_string(),
        denominator: value.denominator().to_string(),
    }
}

fn bytes_hex(value: &[u8; 32]) -> String {
    value.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn usd_fx_view(value: &UsdFxSnapshot) -> UsdFxSnapshotView {
    UsdFxSnapshotView {
        source_currency_code: value.source_currency().as_str().to_string(),
        ratio: exact_ratio(value.ratio()),
        fact_id: value.fact_id(),
        observation_id: value.observation_id(),
        derivation: value.derivation(),
        provider: value.provider(),
        published_at: value.published_at(),
        observed_at: value.observed_at(),
        effective_at: value.effective_at(),
    }
}

fn usd_source_view(value: &cyder_domain::cost::UsdSourceCost) -> UsdSourceCostView {
    UsdSourceCostView {
        coverage: value.coverage(),
        currency_code: value
            .currency()
            .map(|currency| currency.as_str().to_string()),
        amount_picos: value.amount_picos().map(|amount| amount.to_string()),
        pricing_at: value.pricing_at(),
        rating_fingerprint: value.rating_fingerprint().as_hex(),
        detail_sha256: bytes_hex(&value.detail_sha256()),
    }
}

fn usd_valuation_view(value: &UsdValuation) -> UsdValuationView {
    match value {
        UsdValuation::Available(value) => UsdValuationView::Available {
            coverage: value.coverage(),
            source_currency_code: value.source_currency().as_str().to_string(),
            source_amount_picos: value.source_amount_picos().to_string(),
            usd_amount_picos: value.usd_amount_picos().to_string(),
            fx: usd_fx_view(value.fx()),
        },
        UsdValuation::Unavailable(value) => UsdValuationView::Unavailable {
            coverage: value.coverage(),
            source_currency_code: value
                .source_currency()
                .map(|currency| currency.as_str().to_string()),
            source_amount_picos: value.source_amount_picos().map(|amount| amount.to_string()),
            reason: value.reason(),
            fx: value.fx().map(usd_fx_view),
        },
    }
}

impl From<&PersistedUsdCostFact> for UsdCostFactView {
    fn from(value: &PersistedUsdCostFact) -> Self {
        let fact = &value.fact;
        Self {
            schema_version: fact.schema_version(),
            request_record_id: value.request_record_id,
            source: usd_source_view(fact.source()),
            fx: usd_fx_view(fact.fx()),
            usd_amount_picos: fact.usd_amount_picos().to_string(),
            capture_source: fact.capture_source(),
            created_at: fact.created_at(),
        }
    }
}

impl From<&PersistedUsdInitialPayload> for UsdInitialCaptureView {
    fn from(value: &PersistedUsdInitialPayload) -> Self {
        Self {
            source: usd_source_view(value.payload.source()),
            valuation: usd_valuation_view(value.payload.valuation()),
        }
    }
}

impl From<RequestUsdEvidence> for UsdCostEvidenceView {
    fn from(value: RequestUsdEvidence) -> Self {
        let fact = value.fact.as_ref().map(UsdCostFactView::from);
        let initial = value
            .initial_payload
            .as_ref()
            .map(UsdInitialCaptureView::from);
        let status = if fact.is_some() {
            UsdCostEvidenceStatus::Available
        } else if initial.as_ref().is_some_and(|initial| {
            matches!(initial.valuation, UsdValuationView::Unavailable { .. })
        }) {
            UsdCostEvidenceStatus::Unavailable
        } else {
            UsdCostEvidenceStatus::Missing
        };
        Self {
            status,
            fact,
            initial,
        }
    }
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
        let usd = RequestRecordRepository::get_usd_evidence_by_request_id(
            &self.mutation_runner.database(),
            request_id,
        )
        .await
        .map_err(|error| map_request_read_error(error, request_id))?
        .into();
        let local = CostFactRepository::load(&self.mutation_runner.database(), request_record_id)
            .await?
            .map(|persisted| LocalCostFactView {
                created_at: persisted.created_at,
                fact: CostFactDetailView::from(&persisted.fact),
            });
        let settlement = CreditAccountRepository::load_settlement_by_request(
            &self.mutation_runner.database(),
            request_record_id,
        )
        .await?
        .map(CreditSettlementView::from_persisted);
        Ok(CostFactView {
            request_id: request_id.to_string(),
            local,
            settlement,
            usd,
        })
    }
}

fn map_request_read_error(error: PersistenceError, request_id: &str) -> CostFactAdminError {
    match error {
        PersistenceError::NotFound(_) => CostFactAdminError::RequestNotFound {
            request_id: request_id.to_string(),
        },
        _ => CostFactAdminError::Database,
    }
}

#[cfg(test)]
mod tests;
