//! Frozen USD valuation contracts derived from an immutable CostFact.
//!
//! USD valuation is deliberately separate from account settlement.  The
//! source amount remains in its original currency, while this module records
//! an independent, exact USD view using the FX snapshot that was visible at
//! `pricing_at`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    cost::{rate_card::CurrencyCode, rating::RatingFingerprint},
    enums::{FxRateDerivation, FxRateProvider},
    fx::{FxRatio, FxRatioError},
};

pub const COST_USD_SCHEMA_VERSION: u16 = 1;
pub const USD_CURRENCY_CODE: &str = "USD";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsdCostCoverage {
    Complete,
    Partial,
    Unknown,
}

impl UsdCostCoverage {
    pub const fn has_known_amount(self) -> bool {
        !matches!(self, Self::Unknown)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsdCaptureSource {
    Realtime,
    HistoricalBackfill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsdUnavailableReason {
    MissingSourceCost,
    MissingFx,
    FxLookupFailed,
    ConversionOverflow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsdSourceCost {
    coverage: UsdCostCoverage,
    currency: Option<CurrencyCode>,
    amount_picos: Option<i64>,
    pricing_at: i64,
    rating_fingerprint: RatingFingerprint,
    detail_sha256: [u8; 32],
}

impl UsdSourceCost {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        coverage: UsdCostCoverage,
        currency: Option<CurrencyCode>,
        amount_picos: Option<i64>,
        pricing_at: i64,
        rating_fingerprint: RatingFingerprint,
        detail_sha256: [u8; 32],
    ) -> Result<Self, UsdCostError> {
        if pricing_at < 0 {
            return Err(UsdCostError::InvalidPricingAt);
        }
        if amount_picos.is_some_and(|amount| amount < 0) {
            return Err(UsdCostError::NegativeSourceAmount);
        }
        let valid_shape = match coverage {
            UsdCostCoverage::Complete | UsdCostCoverage::Partial => {
                currency.is_some() && amount_picos.is_some()
            }
            UsdCostCoverage::Unknown => amount_picos.is_none(),
        };
        if !valid_shape {
            return Err(UsdCostError::InvalidSourceShape);
        }
        Ok(Self {
            coverage,
            currency,
            amount_picos,
            pricing_at,
            rating_fingerprint,
            detail_sha256,
        })
    }

    pub const fn coverage(&self) -> UsdCostCoverage {
        self.coverage
    }

    pub fn currency(&self) -> Option<&CurrencyCode> {
        self.currency.as_ref()
    }

    pub const fn amount_picos(&self) -> Option<i64> {
        self.amount_picos
    }

    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }

    pub const fn rating_fingerprint(&self) -> RatingFingerprint {
        self.rating_fingerprint
    }

    pub const fn detail_sha256(&self) -> [u8; 32] {
        self.detail_sha256
    }
}

/// A frozen source-currency-to-USD conversion.  `ratio` always means
/// `USD / source_currency`; it is never an account-settlement ratio.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsdFxSnapshot {
    source_currency: CurrencyCode,
    ratio: FxRatio,
    fact_id: Option<i64>,
    observation_id: Option<i64>,
    derivation: Option<FxRateDerivation>,
    provider: Option<FxRateProvider>,
    published_at: Option<i64>,
    observed_at: Option<i64>,
    effective_at: Option<i64>,
}

impl UsdFxSnapshot {
    /// Construct the explicit 1:1 USD source case. It has no FX readiness
    /// requirement and therefore no persisted FX fact identity.
    pub fn same_currency(pricing_at: i64) -> Result<Self, UsdCostError> {
        if pricing_at < 0 {
            return Err(UsdCostError::InvalidPricingAt);
        }
        Ok(Self {
            source_currency: usd_currency(),
            ratio: FxRatio::same_currency(),
            fact_id: None,
            observation_id: None,
            derivation: None,
            provider: None,
            published_at: None,
            observed_at: None,
            effective_at: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        source_currency: CurrencyCode,
        ratio: FxRatio,
        fact_id: i64,
        observation_id: i64,
        derivation: FxRateDerivation,
        provider: Option<FxRateProvider>,
        published_at: Option<i64>,
        observed_at: i64,
        effective_at: i64,
        pricing_at: i64,
    ) -> Result<Self, UsdCostError> {
        if pricing_at < 0
            || fact_id <= 0
            || observation_id <= 0
            || observed_at < 0
            || effective_at < 0
            || observed_at > pricing_at
            || effective_at > pricing_at
            || published_at.is_some_and(|value| value < 0 || value > observed_at)
            || source_currency == usd_currency()
        {
            return Err(UsdCostError::InvalidFxSnapshot);
        }
        Ok(Self {
            source_currency,
            ratio,
            fact_id: Some(fact_id),
            observation_id: Some(observation_id),
            derivation: Some(derivation),
            provider,
            published_at,
            observed_at: Some(observed_at),
            effective_at: Some(effective_at),
        })
    }

    pub fn validate_at(&self, pricing_at: i64) -> Result<(), UsdCostError> {
        if pricing_at < 0 {
            return Err(UsdCostError::InvalidPricingAt);
        }
        let same_currency = self.source_currency == usd_currency();
        let valid_same_currency_shape = same_currency
            && self.ratio == FxRatio::same_currency()
            && self.fact_id.is_none()
            && self.observation_id.is_none()
            && self.derivation.is_none()
            && self.provider.is_none()
            && self.published_at.is_none()
            && self.observed_at.is_none()
            && self.effective_at.is_none();
        let valid_external_shape = !same_currency
            && self.fact_id.is_some_and(|value| value > 0)
            && self.observation_id.is_some_and(|value| value > 0)
            && self.derivation.is_some()
            && self
                .observed_at
                .is_some_and(|value| value >= 0 && value <= pricing_at)
            && self
                .effective_at
                .is_some_and(|value| value >= 0 && value <= pricing_at)
            && self
                .published_at
                .is_none_or(|value| value >= 0 && Some(value) <= self.observed_at);
        if valid_same_currency_shape || valid_external_shape {
            Ok(())
        } else {
            Err(UsdCostError::InvalidFxSnapshot)
        }
    }

    pub fn source_currency(&self) -> &CurrencyCode {
        &self.source_currency
    }

    pub const fn ratio(&self) -> FxRatio {
        self.ratio
    }

    pub const fn fact_id(&self) -> Option<i64> {
        self.fact_id
    }

    pub const fn observation_id(&self) -> Option<i64> {
        self.observation_id
    }

    pub const fn derivation(&self) -> Option<FxRateDerivation> {
        self.derivation
    }

    pub const fn provider(&self) -> Option<FxRateProvider> {
        self.provider
    }

    pub const fn published_at(&self) -> Option<i64> {
        self.published_at
    }

    pub const fn observed_at(&self) -> Option<i64> {
        self.observed_at
    }

    pub const fn effective_at(&self) -> Option<i64> {
        self.effective_at
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsdAvailableValuation {
    coverage: UsdCostCoverage,
    source_currency: CurrencyCode,
    source_amount_picos: i64,
    usd_amount_picos: i64,
    fx: UsdFxSnapshot,
}

impl UsdAvailableValuation {
    pub const fn coverage(&self) -> UsdCostCoverage {
        self.coverage
    }

    pub fn source_currency(&self) -> &CurrencyCode {
        &self.source_currency
    }

    pub const fn source_amount_picos(&self) -> i64 {
        self.source_amount_picos
    }

    pub const fn usd_amount_picos(&self) -> i64 {
        self.usd_amount_picos
    }

    pub fn fx(&self) -> &UsdFxSnapshot {
        &self.fx
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsdUnavailableValuation {
    coverage: UsdCostCoverage,
    source_currency: Option<CurrencyCode>,
    source_amount_picos: Option<i64>,
    reason: UsdUnavailableReason,
    fx: Option<UsdFxSnapshot>,
}

impl UsdUnavailableValuation {
    pub const fn coverage(&self) -> UsdCostCoverage {
        self.coverage
    }

    pub fn source_currency(&self) -> Option<&CurrencyCode> {
        self.source_currency.as_ref()
    }

    pub const fn source_amount_picos(&self) -> Option<i64> {
        self.source_amount_picos
    }

    pub const fn reason(&self) -> UsdUnavailableReason {
        self.reason
    }

    pub fn fx(&self) -> Option<&UsdFxSnapshot> {
        self.fx.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsdValuation {
    Available(UsdAvailableValuation),
    Unavailable(UsdUnavailableValuation),
}

impl UsdValuation {
    /// Preserve a source amount when an FX lookup was attempted but could not
    /// produce a usable snapshot. This is an evidence result, not a persisted
    /// successful USD fact.
    pub fn unavailable_due_to_fx_failure(source: &UsdSourceCost) -> Result<Self, UsdCostError> {
        let Some(source_amount_picos) = source.amount_picos else {
            return Err(UsdCostError::InvalidSourceShape);
        };
        Ok(Self::Unavailable(UsdUnavailableValuation {
            coverage: source.coverage,
            source_currency: source.currency.clone(),
            source_amount_picos: Some(source_amount_picos),
            reason: UsdUnavailableReason::FxLookupFailed,
            fx: None,
        }))
    }

    pub fn from_source(
        source: &UsdSourceCost,
        fx: Option<UsdFxSnapshot>,
    ) -> Result<Self, UsdCostError> {
        let Some(source_amount_picos) = source.amount_picos else {
            if fx.is_some() {
                return Err(UsdCostError::FxPresentWithoutSourceCost);
            }
            return Ok(Self::Unavailable(UsdUnavailableValuation {
                coverage: source.coverage,
                source_currency: source.currency.clone(),
                source_amount_picos: None,
                reason: UsdUnavailableReason::MissingSourceCost,
                fx: None,
            }));
        };
        let Some(fx) = fx else {
            return Ok(Self::Unavailable(UsdUnavailableValuation {
                coverage: source.coverage,
                source_currency: source.currency.clone(),
                source_amount_picos: Some(source_amount_picos),
                reason: UsdUnavailableReason::MissingFx,
                fx: None,
            }));
        };
        fx.validate_at(source.pricing_at)?;
        let source_currency = source
            .currency
            .as_ref()
            .ok_or(UsdCostError::InvalidSourceShape)?;
        if source_currency != fx.source_currency() {
            return Err(UsdCostError::SourceCurrencyMismatch);
        }
        match fx.ratio().convert_picos(source_amount_picos) {
            Ok(usd_amount_picos) => Ok(Self::Available(UsdAvailableValuation {
                coverage: source.coverage,
                source_currency: source_currency.clone(),
                source_amount_picos,
                usd_amount_picos,
                fx,
            })),
            Err(FxRatioError::ArithmeticOverflow) => {
                Ok(Self::Unavailable(UsdUnavailableValuation {
                    coverage: source.coverage,
                    source_currency: Some(source_currency.clone()),
                    source_amount_picos: Some(source_amount_picos),
                    reason: UsdUnavailableReason::ConversionOverflow,
                    fx: Some(fx),
                }))
            }
            Err(FxRatioError::NegativeAmount | FxRatioError::NonPositiveRate) => {
                Err(UsdCostError::InvalidFxSnapshot)
            }
        }
    }

    pub const fn available(&self) -> Option<&UsdAvailableValuation> {
        match self {
            Self::Available(value) => Some(value),
            Self::Unavailable(_) => None,
        }
    }

    pub const fn unavailable(&self) -> Option<&UsdUnavailableValuation> {
        match self {
            Self::Available(_) => None,
            Self::Unavailable(value) => Some(value),
        }
    }
}

/// The USD result captured with a terminal request.  The source cost and its
/// valuation are kept together so the evidence envelope can validate that a
/// later persistence attempt is still describing the same immutable input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsdInitialCapture {
    source: UsdSourceCost,
    valuation: UsdValuation,
}

impl UsdInitialCapture {
    pub fn try_new(source: UsdSourceCost, valuation: UsdValuation) -> Result<Self, UsdCostError> {
        let expected = match &valuation {
            UsdValuation::Available(value) => {
                UsdValuation::from_source(&source, Some(value.fx().clone()))?
            }
            UsdValuation::Unavailable(value) => {
                if value.reason() == UsdUnavailableReason::FxLookupFailed {
                    UsdValuation::unavailable_due_to_fx_failure(&source)?
                } else {
                    UsdValuation::from_source(&source, value.fx().cloned())?
                }
            }
        };
        if expected != valuation {
            return Err(UsdCostError::InitialCaptureMismatch);
        }
        Ok(Self { source, valuation })
    }

    pub fn source(&self) -> &UsdSourceCost {
        &self.source
    }

    pub fn valuation(&self) -> &UsdValuation {
        &self.valuation
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsdCostFact {
    schema_version: u16,
    request_record_id: i64,
    source: UsdSourceCost,
    fx: UsdFxSnapshot,
    usd_amount_picos: i64,
    capture_source: UsdCaptureSource,
    created_at: i64,
}

impl UsdCostFact {
    pub fn try_new(
        request_record_id: i64,
        source: UsdSourceCost,
        valuation: UsdValuation,
        capture_source: UsdCaptureSource,
        created_at: i64,
    ) -> Result<Self, UsdCostError> {
        if request_record_id <= 0 {
            return Err(UsdCostError::InvalidRequestRecordId);
        }
        if created_at < 0 {
            return Err(UsdCostError::InvalidCreatedAt);
        }
        let UsdValuation::Available(available) = valuation else {
            return Err(UsdCostError::UnavailableValuation);
        };
        let Some(source_currency) = source.currency() else {
            return Err(UsdCostError::InvalidSourceShape);
        };
        if source.coverage == UsdCostCoverage::Unknown
            || source_currency != available.source_currency()
            || source.amount_picos != Some(available.source_amount_picos)
            || source.coverage != available.coverage
        {
            return Err(UsdCostError::SourceValuationMismatch);
        }
        available.fx.validate_at(source.pricing_at)?;
        Ok(Self {
            schema_version: COST_USD_SCHEMA_VERSION,
            request_record_id,
            source,
            fx: available.fx,
            usd_amount_picos: available.usd_amount_picos,
            capture_source,
            created_at,
        })
    }

    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }

    pub const fn request_record_id(&self) -> i64 {
        self.request_record_id
    }

    pub fn source(&self) -> &UsdSourceCost {
        &self.source
    }

    pub fn fx(&self) -> &UsdFxSnapshot {
        &self.fx
    }

    pub const fn usd_amount_picos(&self) -> i64 {
        self.usd_amount_picos
    }

    pub const fn capture_source(&self) -> UsdCaptureSource {
        self.capture_source
    }

    pub const fn created_at(&self) -> i64 {
        self.created_at
    }
}

fn usd_currency() -> CurrencyCode {
    CurrencyCode::parse(USD_CURRENCY_CODE).expect("USD is in the frozen currency registry")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum UsdCostError {
    #[error("USD source pricing time must be non-negative")]
    InvalidPricingAt,
    #[error("USD fact creation time must be non-negative")]
    InvalidCreatedAt,
    #[error("USD fact request identity must be positive")]
    InvalidRequestRecordId,
    #[error("USD source amount must be non-negative")]
    NegativeSourceAmount,
    #[error("USD source coverage and amount fields are inconsistent")]
    InvalidSourceShape,
    #[error("USD FX snapshot is invalid at the source pricing time")]
    InvalidFxSnapshot,
    #[error("USD FX snapshot is present without a source cost")]
    FxPresentWithoutSourceCost,
    #[error("USD source currency and FX snapshot currency differ")]
    SourceCurrencyMismatch,
    #[error("USD valuation does not match its immutable source cost")]
    SourceValuationMismatch,
    #[error("USD valuation is unavailable and cannot become a persisted fact")]
    UnavailableValuation,
    #[error("USD initial capture does not match the source cost and valuation")]
    InitialCaptureMismatch,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn currency(value: &str) -> CurrencyCode {
        CurrencyCode::parse(value).unwrap()
    }

    fn fingerprint() -> RatingFingerprint {
        RatingFingerprint::from_bytes([7; 32])
    }

    fn source(
        coverage: UsdCostCoverage,
        currency_code: &str,
        amount_picos: Option<i64>,
    ) -> UsdSourceCost {
        UsdSourceCost::try_new(
            coverage,
            Some(currency(currency_code)),
            amount_picos,
            1_000,
            fingerprint(),
            [9; 32],
        )
        .unwrap()
    }

    fn cny_fx() -> UsdFxSnapshot {
        UsdFxSnapshot::try_new(
            currency("CNY"),
            FxRatio::try_new(1, 7).unwrap(),
            20,
            21,
            FxRateDerivation::Direct,
            Some(FxRateProvider::Ecb),
            Some(90),
            100,
            99,
            1_000,
        )
        .unwrap()
    }

    #[test]
    fn complete_and_partial_costs_are_exact_and_keep_their_coverage() {
        let complete = source(UsdCostCoverage::Complete, "CNY", Some(7));
        let complete_value = UsdValuation::from_source(&complete, Some(cny_fx())).unwrap();
        let available = complete_value.available().unwrap();
        assert_eq!(available.coverage(), UsdCostCoverage::Complete);
        assert_eq!(available.usd_amount_picos(), 1);

        let partial = source(UsdCostCoverage::Partial, "CNY", Some(7));
        let partial_value = UsdValuation::from_source(&partial, Some(cny_fx())).unwrap();
        assert_eq!(
            partial_value.available().unwrap().coverage(),
            UsdCostCoverage::Partial
        );
        let fact = UsdCostFact::try_new(
            42,
            partial,
            partial_value,
            UsdCaptureSource::Realtime,
            1_001,
        )
        .unwrap();
        assert_eq!(fact.source().coverage(), UsdCostCoverage::Partial);
        assert_eq!(fact.source().rating_fingerprint(), fingerprint());
    }

    #[test]
    fn non_usd_parity_rate_remains_an_external_fx_snapshot() {
        let source = source(UsdCostCoverage::Complete, "EUR", Some(7));
        let fx = UsdFxSnapshot::try_new(
            currency("EUR"),
            FxRatio::same_currency(),
            30,
            31,
            FxRateDerivation::Direct,
            None,
            None,
            100,
            99,
            1_000,
        )
        .unwrap();

        fx.validate_at(1_000).unwrap();
        let valuation = UsdValuation::from_source(&source, Some(fx)).unwrap();
        let available = valuation.available().unwrap();
        assert_eq!(available.source_currency(), &currency("EUR"));
        assert_eq!(available.usd_amount_picos(), 7);
        assert_eq!(available.fx().fact_id(), Some(30));
    }

    #[test]
    fn usd_zero_is_available_without_fx_but_non_usd_zero_keeps_missing_fx() {
        let usd = source(UsdCostCoverage::Complete, "USD", Some(0));
        let usd_value =
            UsdValuation::from_source(&usd, Some(UsdFxSnapshot::same_currency(1_000).unwrap()))
                .unwrap();
        assert_eq!(usd_value.available().unwrap().usd_amount_picos(), 0);

        let cny = source(UsdCostCoverage::Complete, "CNY", Some(0));
        let cny_value = UsdValuation::from_source(&cny, None).unwrap();
        assert_eq!(
            cny_value.unavailable().unwrap().reason(),
            UsdUnavailableReason::MissingFx
        );
        assert_eq!(
            cny_value.unavailable().unwrap().source_amount_picos(),
            Some(0)
        );
    }

    #[test]
    fn unknown_cost_cannot_become_zero_or_a_persisted_fact() {
        let unknown = UsdSourceCost::try_new(
            UsdCostCoverage::Unknown,
            Some(currency("CNY")),
            None,
            1_000,
            fingerprint(),
            [9; 32],
        )
        .unwrap();
        let valuation = UsdValuation::from_source(&unknown, None).unwrap();
        let unavailable = valuation.unavailable().unwrap();
        assert_eq!(
            unavailable.reason(),
            UsdUnavailableReason::MissingSourceCost
        );
        assert_eq!(unavailable.source_amount_picos(), None);
        assert_eq!(
            UsdCostFact::try_new(
                42,
                unknown,
                valuation,
                UsdCaptureSource::HistoricalBackfill,
                1_001,
            ),
            Err(UsdCostError::UnavailableValuation)
        );
    }

    #[test]
    fn fx_time_and_currency_binding_are_enforced() {
        let source = source(UsdCostCoverage::Complete, "CNY", Some(7));
        let mut fx = cny_fx();
        assert_eq!(fx.validate_at(99), Err(UsdCostError::InvalidFxSnapshot));
        fx = UsdFxSnapshot::try_new(
            currency("EUR"),
            FxRatio::try_new(1, 8).unwrap(),
            20,
            21,
            FxRateDerivation::Direct,
            None,
            None,
            100,
            99,
            1_000,
        )
        .unwrap();
        assert_eq!(
            UsdValuation::from_source(&source, Some(fx)),
            Err(UsdCostError::SourceCurrencyMismatch)
        );
    }

    #[test]
    fn negative_amounts_and_conversion_overflow_fail_closed() {
        assert_eq!(
            UsdSourceCost::try_new(
                UsdCostCoverage::Complete,
                Some(currency("CNY")),
                Some(-1),
                1,
                fingerprint(),
                [0; 32],
            ),
            Err(UsdCostError::NegativeSourceAmount)
        );
        let source = source(UsdCostCoverage::Complete, "CNY", Some(i64::MAX));
        let huge = UsdFxSnapshot::try_new(
            currency("CNY"),
            FxRatio::try_new(i64::MAX, 1).unwrap(),
            20,
            21,
            FxRateDerivation::Direct,
            None,
            None,
            100,
            99,
            1_000,
        )
        .unwrap();
        let valuation = UsdValuation::from_source(&source, Some(huge)).unwrap();
        let unavailable = valuation.unavailable().unwrap();
        assert_eq!(
            unavailable.reason(),
            UsdUnavailableReason::ConversionOverflow
        );
        assert!(unavailable.fx().is_some());
    }

    #[test]
    fn persisted_fact_requires_matching_immutable_source_and_keeps_capture_metadata() {
        let original_source = source(UsdCostCoverage::Complete, "CNY", Some(7));
        let valuation = UsdValuation::from_source(&original_source, Some(cny_fx())).unwrap();
        let fact = UsdCostFact::try_new(
            42,
            original_source.clone(),
            valuation.clone(),
            UsdCaptureSource::HistoricalBackfill,
            2_000,
        )
        .unwrap();
        assert_eq!(fact.schema_version(), COST_USD_SCHEMA_VERSION);
        assert_eq!(fact.request_record_id(), 42);
        assert_eq!(fact.capture_source(), UsdCaptureSource::HistoricalBackfill);
        assert_eq!(fact.created_at(), 2_000);
        assert_eq!(fact.usd_amount_picos(), 1);

        let mismatched = source(UsdCostCoverage::Complete, "CNY", Some(8));
        assert_eq!(
            UsdCostFact::try_new(42, mismatched, valuation, UsdCaptureSource::Realtime, 2_000,),
            Err(UsdCostError::SourceValuationMismatch)
        );
    }

    #[test]
    fn initial_capture_revalidates_available_and_unavailable_shapes() {
        let source = source(UsdCostCoverage::Complete, "CNY", Some(7));
        let valuation = UsdValuation::from_source(&source, Some(cny_fx())).unwrap();
        let capture = UsdInitialCapture::try_new(source.clone(), valuation.clone()).unwrap();
        assert_eq!(capture.source(), &source);
        assert_eq!(capture.valuation(), &valuation);

        let unavailable = UsdValuation::from_source(&source, None).unwrap();
        assert!(UsdInitialCapture::try_new(source.clone(), unavailable).is_ok());
        let failed = UsdValuation::unavailable_due_to_fx_failure(&source).unwrap();
        assert!(UsdInitialCapture::try_new(source.clone(), failed).is_ok());

        let wrong = UsdSourceCost::try_new(
            UsdCostCoverage::Complete,
            Some(currency("CNY")),
            Some(8),
            1_000,
            fingerprint(),
            [9; 32],
        )
        .unwrap();
        assert_eq!(
            UsdInitialCapture::try_new(wrong, valuation),
            Err(UsdCostError::InitialCaptureMismatch)
        );
    }
}
