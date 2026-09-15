use chrono::Utc;
use serde::Serialize;
use std::time::Duration;

use {
    crate::service::{
        app_state::AppState,
        cache::types::CacheModelRateCardBinding,
        rating_context::{
            RatingContextFailureKind, RatingContextResolution, RatingDispatchTarget,
            resolve_dispatch_rating_context,
        },
        runtime::credit::{CreditAdmissionError, CreditRuntimeLease, CreditRuntimeSnapshot},
    },
    cyder_database::{
        credit_account::CreditAccountRepository,
        credit_replenishment::CreditReplenishmentRepository,
        fx_rate::{FxRateRepository, FxRateRepositoryError, FxRateSnapshot},
        runtime::DatabaseRuntime,
    },
    cyder_domain::cost::{
        USD_CURRENCY_CODE, UsdFxSnapshot,
        rate_card::CurrencyCode,
        rating::{RatingContextSnapshot, RatingContextState},
    },
    cyder_domain::enums::BillingMode,
    cyder_domain::request_evidence::{
        BILLING_CONTEXT_SCHEMA_VERSION, BillingContextSnapshot, BillingCreditFacts,
        BillingCreditRevision, BillingCreditSnapshot, BillingFxSnapshot,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModelBillingReadiness {
    Free,
    MeteredReady,
    MissingRateCardBinding,
}

pub(crate) const fn project_model_billing_readiness(
    billing_mode: BillingMode,
    rate_card_binding: Option<CacheModelRateCardBinding>,
) -> ModelBillingReadiness {
    match (billing_mode, rate_card_binding) {
        (BillingMode::Free, _) => ModelBillingReadiness::Free,
        (BillingMode::Metered, Some(_)) => ModelBillingReadiness::MeteredReady,
        (BillingMode::Metered, None) => ModelBillingReadiness::MissingRateCardBinding,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum BillingPreflightFailureKind {
    MissingRateCardBinding,
    MissingRateCardVersion,
    InvalidRateCardBinding,
    RateCardUnavailable,
    InvalidRateCardSnapshot,
    ModelKindMismatch,
    PricingAdjustmentUnavailable,
    InvalidRatingContext,
    GlobalFxMissing,
    FxPairMissing,
    FxUnavailable,
    FxIntegrity,
    CreditAccountMissing,
    CreditAccountClosed,
    CreditBalanceExhausted,
    CreditUnavailable,
    CreditIntegrity,
    CreditCurrencyMismatch,
    LookupTimeout,
    PricingBoundaryCrossed,
}

impl BillingPreflightFailureKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::MissingRateCardBinding => "missing_rate_card_binding",
            Self::MissingRateCardVersion => "missing_rate_card_version",
            Self::InvalidRateCardBinding => "invalid_rate_card_binding",
            Self::RateCardUnavailable => "rate_card_unavailable",
            Self::InvalidRateCardSnapshot => "invalid_rate_card_snapshot",
            Self::ModelKindMismatch => "model_kind_mismatch",
            Self::PricingAdjustmentUnavailable => "pricing_adjustment_unavailable",
            Self::InvalidRatingContext => "invalid_rating_context",
            Self::GlobalFxMissing => "global_fx_missing",
            Self::FxPairMissing => "fx_pair_missing",
            Self::FxUnavailable => "fx_unavailable",
            Self::FxIntegrity => "fx_integrity",
            Self::CreditAccountMissing => "credit_account_missing",
            Self::CreditAccountClosed => "credit_account_closed",
            Self::CreditBalanceExhausted => "credit_balance_exhausted",
            Self::CreditUnavailable => "credit_unavailable",
            Self::CreditIntegrity => "credit_integrity",
            Self::CreditCurrencyMismatch => "credit_currency_mismatch",
            Self::LookupTimeout => "lookup_timeout",
            Self::PricingBoundaryCrossed => "pricing_boundary_crossed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BillingPreflightFailure {
    pub(crate) kind: BillingPreflightFailureKind,
    pub(crate) credit_snapshot: Option<CreditRuntimeSnapshot>,
    pub(crate) next_replenishment_at: Option<i64>,
}

impl BillingPreflightFailure {
    pub(crate) const fn new(kind: BillingPreflightFailureKind) -> Self {
        Self {
            kind,
            credit_snapshot: None,
            next_replenishment_at: None,
        }
    }

    fn with_credit(
        kind: BillingPreflightFailureKind,
        credit_snapshot: CreditRuntimeSnapshot,
    ) -> Self {
        Self {
            kind,
            credit_snapshot: Some(credit_snapshot),
            next_replenishment_at: None,
        }
    }

    fn with_next_replenishment_at(mut self, next_replenishment_at: Option<i64>) -> Self {
        self.next_replenishment_at = next_replenishment_at;
        self
    }
}

fn billing_fx_snapshot(snapshot: FxRateSnapshot) -> BillingFxSnapshot {
    BillingFxSnapshot {
        source_currency: snapshot.source_currency,
        account_currency: snapshot.account_currency,
        ratio: snapshot.ratio,
        fact_id: snapshot.fact_id,
        observation_id: snapshot.observation_id,
        derivation: snapshot.derivation,
        readiness_anchor_only: snapshot.readiness_anchor_only,
        provider: snapshot.provider,
        provider_date: snapshot.provider_date.map(|date| date.to_string()),
        published_at: snapshot.published_at,
        fetched_at: snapshot.observed_at,
        effective_at: snapshot.effective_at,
        created_at: snapshot.observed_at,
    }
}

impl From<&CreditRuntimeSnapshot> for BillingCreditSnapshot {
    fn from(snapshot: &CreditRuntimeSnapshot) -> Self {
        Self {
            facts: BillingCreditFacts {
                account_id: snapshot.facts.account_id,
                api_key_id: snapshot.facts.api_key_id,
                currency: snapshot.facts.currency,
                status: snapshot.facts.status,
                revision: BillingCreditRevision {
                    projection: snapshot.facts.revision.projection,
                    account: snapshot.facts.revision.account,
                },
                available_amount_picos: snapshot.facts.available_amount_picos,
                consumed_amount_picos: snapshot.facts.consumed_amount_picos,
                unknown_exposure_count: snapshot.facts.unknown_exposure_count,
                updated_at: snapshot.facts.updated_at,
            },
            verified_at: snapshot.verified_at,
            in_flight_count: snapshot.in_flight_count,
        }
    }
}

trait BillingContextSnapshotExt: Sized {
    fn free(pricing_at: i64) -> Self;

    fn metered(
        pricing_at: i64,
        rating_context: RatingContextSnapshot,
        fx: BillingFxSnapshot,
        credit: BillingCreditSnapshot,
    ) -> Result<Self, BillingPreflightFailure>;
}

impl BillingContextSnapshotExt for BillingContextSnapshot {
    fn free(pricing_at: i64) -> Self {
        Self {
            schema_version: BILLING_CONTEXT_SCHEMA_VERSION,
            pricing_at,
            billing_mode: BillingMode::Free,
            rating_context: None,
            fx: None,
            credit: None,
        }
    }

    fn metered(
        pricing_at: i64,
        rating_context: RatingContextSnapshot,
        fx: BillingFxSnapshot,
        credit: BillingCreditSnapshot,
    ) -> Result<Self, BillingPreflightFailure> {
        let version = rating_context.version().ok_or_else(|| {
            BillingPreflightFailure::new(BillingPreflightFailureKind::MissingRateCardVersion)
        })?;
        let account_currency = credit.facts.currency.as_str();
        if rating_context.pricing_at() != pricing_at
            || rating_context.state() != RatingContextState::Resolved
            || fx.validate_at(pricing_at).is_err()
            || fx.source_currency != *version.currency()
            || fx.account_currency.as_str() != account_currency
        {
            return Err(BillingPreflightFailure::new(
                BillingPreflightFailureKind::CreditCurrencyMismatch,
            ));
        }
        Ok(Self {
            schema_version: BILLING_CONTEXT_SCHEMA_VERSION,
            pricing_at,
            billing_mode: BillingMode::Metered,
            rating_context: Some(rating_context),
            fx: Some(fx),
            credit: Some(credit),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BillingDispatchTarget {
    pub(crate) api_key_id: i64,
    pub(crate) billing_mode: BillingMode,
    pub(crate) rating: RatingDispatchTarget,
}

pub(crate) struct BillingContextResolution {
    snapshot: BillingContextSnapshot,
    rating_resolution: Option<RatingContextResolution>,
    credit_lease: Option<CreditRuntimeLease>,
}

pub(crate) struct BillingDispatchResolution {
    pub(crate) pricing_at: i64,
    pub(crate) snapshot: Option<BillingContextSnapshot>,
    pub(crate) usd_fx: Option<UsdFxSnapshot>,
    pub(crate) usd_fx_lookup_failed: bool,
}

const USD_FX_LOOKUP_TIMEOUT: Duration = Duration::from_millis(100);

impl BillingContextResolution {
    pub(crate) fn snapshot(&self) -> &BillingContextSnapshot {
        &self.snapshot
    }

    pub(crate) fn take_credit_lease(&mut self) -> Option<CreditRuntimeLease> {
        self.credit_lease.take()
    }

    pub(crate) async fn release_credit_lease(&mut self) {
        if let Some(lease) = self.credit_lease.take() {
            lease.release().await;
        }
    }

    pub(crate) async fn at_pricing_time(
        &self,
        database: &DatabaseRuntime,
        pricing_at: i64,
    ) -> Result<Option<BillingContextSnapshot>, BillingPreflightFailure> {
        match self.snapshot.billing_mode {
            BillingMode::Free => Ok(Some(BillingContextSnapshot::free(pricing_at))),
            BillingMode::Metered => {
                let Some(rating_context) = self
                    .rating_resolution
                    .as_ref()
                    .and_then(|resolution| resolution.at_pricing_time(pricing_at))
                    .and_then(|resolution| resolution.snapshot)
                else {
                    return Ok(None);
                };
                let rate_currency = rating_context
                    .version()
                    .ok_or_else(|| {
                        BillingPreflightFailure::new(
                            BillingPreflightFailureKind::MissingRateCardVersion,
                        )
                    })?
                    .currency()
                    .clone();
                let credit = self.snapshot.credit.clone().ok_or_else(|| {
                    BillingPreflightFailure::new(BillingPreflightFailureKind::InvalidRatingContext)
                })?;
                let account_currency = credit.facts.currency.as_str().parse().map_err(|_| {
                    BillingPreflightFailure::new(
                        BillingPreflightFailureKind::CreditCurrencyMismatch,
                    )
                })?;
                let fx = FxRateRepository::resolve(
                    database,
                    rate_currency,
                    account_currency,
                    pricing_at,
                )
                .await
                .map_err(map_fx_failure)?;
                BillingContextSnapshot::metered(
                    pricing_at,
                    rating_context,
                    billing_fx_snapshot(fx),
                    credit,
                )
                .map(Some)
            }
        }
    }

    /// Performs the final asynchronous FX lookup before assigning the dispatch
    /// timestamp. The returned context is then revalidated synchronously at
    /// that timestamp so a Rate Card or Pricing Adjustment boundary crossed during the
    /// lookup cannot be sent with stale pricing facts.
    pub(crate) async fn at_dispatch_boundary(
        &self,
        database: &DatabaseRuntime,
    ) -> Result<BillingDispatchResolution, BillingPreflightFailure> {
        let lookup_at = Utc::now().timestamp_millis().max(0);
        let prepared = self.at_pricing_time(database, lookup_at).await?;
        let (usd_fx, usd_fx_lookup_failed) = match prepared.as_ref() {
            Some(snapshot) => resolve_usd_fx_best_effort(database, snapshot, lookup_at).await,
            None => (None, false),
        };
        let pricing_at = Utc::now().timestamp_millis().max(0);
        let snapshot = match prepared {
            Some(prepared) => self.finalize_dispatch_context(prepared, pricing_at)?,
            None => None,
        };
        Ok(BillingDispatchResolution {
            pricing_at,
            snapshot,
            usd_fx,
            usd_fx_lookup_failed,
        })
    }

    fn finalize_dispatch_context(
        &self,
        prepared: BillingContextSnapshot,
        pricing_at: i64,
    ) -> Result<Option<BillingContextSnapshot>, BillingPreflightFailure> {
        if prepared.billing_mode != self.snapshot.billing_mode || prepared.pricing_at > pricing_at {
            return Err(BillingPreflightFailure::new(
                BillingPreflightFailureKind::InvalidRatingContext,
            ));
        }
        match prepared.billing_mode {
            BillingMode::Free => Ok(Some(BillingContextSnapshot::free(pricing_at))),
            BillingMode::Metered => {
                let Some(rating_context) = self
                    .rating_resolution
                    .as_ref()
                    .and_then(|resolution| resolution.at_pricing_time(pricing_at))
                    .and_then(|resolution| resolution.snapshot)
                else {
                    return Ok(None);
                };
                let fx = prepared.fx.ok_or_else(|| {
                    BillingPreflightFailure::new(BillingPreflightFailureKind::FxIntegrity)
                })?;
                let credit = prepared.credit.ok_or_else(|| {
                    BillingPreflightFailure::new(BillingPreflightFailureKind::CreditIntegrity)
                })?;
                BillingContextSnapshot::metered(pricing_at, rating_context, fx, credit).map(Some)
            }
        }
    }
}

async fn resolve_usd_fx_best_effort(
    database: &DatabaseRuntime,
    billing_context: &BillingContextSnapshot,
    pricing_at: i64,
) -> (Option<UsdFxSnapshot>, bool) {
    let Some(source_currency) = billing_context
        .rating_context
        .as_ref()
        .and_then(|context| context.version())
        .map(|version| version.currency().clone())
    else {
        return (None, false);
    };
    if source_currency.as_str() == USD_CURRENCY_CODE {
        return (UsdFxSnapshot::same_currency(pricing_at).ok(), false);
    }
    let usd = match CurrencyCode::parse(USD_CURRENCY_CODE) {
        Ok(currency) => currency,
        Err(_) => return (None, true),
    };
    let resolved = tokio::time::timeout(
        USD_FX_LOOKUP_TIMEOUT,
        FxRateRepository::resolve(database, source_currency, usd, pricing_at),
    )
    .await;
    let Ok(Ok(snapshot)) = resolved else {
        return (None, true);
    };
    let Some(derivation) = snapshot.derivation else {
        return (None, true);
    };
    let usd_snapshot = UsdFxSnapshot::try_new(
        snapshot.source_currency,
        snapshot.ratio,
        snapshot.fact_id,
        snapshot.observation_id,
        derivation,
        snapshot.provider,
        snapshot.published_at,
        snapshot.observed_at,
        snapshot.effective_at,
        pricing_at,
    );
    match usd_snapshot {
        Ok(snapshot) => (Some(snapshot), false),
        Err(_) => (None, true),
    }
}

pub(crate) async fn resolve_dispatch_billing_context(
    app_state: &AppState,
    target: BillingDispatchTarget,
    pricing_at: i64,
) -> Result<BillingContextResolution, BillingPreflightFailure> {
    if target.billing_mode == BillingMode::Free {
        return Ok(BillingContextResolution {
            snapshot: BillingContextSnapshot::free(pricing_at),
            rating_resolution: None,
            credit_lease: None,
        });
    }
    if project_model_billing_readiness(target.billing_mode, target.rating.rate_card_binding)
        == ModelBillingReadiness::MissingRateCardBinding
    {
        return Err(BillingPreflightFailure::new(
            BillingPreflightFailureKind::MissingRateCardBinding,
        ));
    }

    let rating_resolution =
        resolve_dispatch_rating_context(&app_state.catalog(), target.rating, pricing_at).await;
    let rating_context = resolved_rating_context(&rating_resolution)?;
    let account =
        CreditAccountRepository::load_by_api_key(&app_state.database(), target.api_key_id)
            .await
            .map_err(|_| {
                BillingPreflightFailure::new(BillingPreflightFailureKind::CreditUnavailable)
            })?
            .ok_or_else(|| {
                BillingPreflightFailure::new(BillingPreflightFailureKind::CreditAccountMissing)
            })?;
    let account_currency = account.currency.as_str().parse().map_err(|_| {
        BillingPreflightFailure::new(BillingPreflightFailureKind::CreditCurrencyMismatch)
    })?;
    let rate_currency = rating_context
        .version()
        .ok_or_else(|| {
            BillingPreflightFailure::new(BillingPreflightFailureKind::MissingRateCardVersion)
        })?
        .currency()
        .clone();
    let fx = FxRateRepository::resolve(
        &app_state.database(),
        rate_currency,
        account_currency,
        pricing_at,
    )
    .await
    .map_err(map_fx_failure)?;
    let lease = match app_state.credit_runtime().admit(account.id).await {
        Ok(lease) => lease,
        Err(error) => {
            let failure = map_credit_failure(error);
            if failure.kind != BillingPreflightFailureKind::CreditBalanceExhausted {
                return Err(failure);
            }
            let next_replenishment_at =
                CreditReplenishmentRepository::load_by_account(&app_state.database(), account.id)
                    .await
                    .ok()
                    .flatten()
                    .and_then(|plan| plan.enabled.then_some(plan.next_scheduled_at).flatten());
            return Err(failure.with_next_replenishment_at(next_replenishment_at));
        }
    };
    let credit = lease.snapshot().clone();
    if credit.facts.api_key_id != target.api_key_id
        || credit.facts.account_id != account.id
        || credit.facts.currency != account.currency
    {
        lease.release().await;
        return Err(BillingPreflightFailure::new(
            BillingPreflightFailureKind::CreditCurrencyMismatch,
        ));
    }
    let snapshot = match BillingContextSnapshot::metered(
        pricing_at,
        rating_context,
        billing_fx_snapshot(fx),
        BillingCreditSnapshot::from(&credit),
    ) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            lease.release().await;
            return Err(error);
        }
    };
    Ok(BillingContextResolution {
        snapshot,
        rating_resolution: Some(rating_resolution),
        credit_lease: Some(lease),
    })
}

fn resolved_rating_context(
    resolution: &RatingContextResolution,
) -> Result<RatingContextSnapshot, BillingPreflightFailure> {
    if let Some(failure) = resolution.failure {
        return Err(BillingPreflightFailure::new(map_rating_failure(failure)));
    }
    let snapshot = resolution.snapshot.clone().ok_or_else(|| {
        BillingPreflightFailure::new(BillingPreflightFailureKind::InvalidRatingContext)
    })?;
    match snapshot.state() {
        RatingContextState::Resolved if snapshot.version().is_some() => Ok(snapshot),
        RatingContextState::MissingBinding => Err(BillingPreflightFailure::new(
            BillingPreflightFailureKind::MissingRateCardBinding,
        )),
        RatingContextState::MissingEffectiveVersion => Err(BillingPreflightFailure::new(
            BillingPreflightFailureKind::MissingRateCardVersion,
        )),
        RatingContextState::Resolved | RatingContextState::ResolutionFailed => Err(
            BillingPreflightFailure::new(BillingPreflightFailureKind::InvalidRatingContext),
        ),
    }
}

const fn map_rating_failure(failure: RatingContextFailureKind) -> BillingPreflightFailureKind {
    match failure {
        RatingContextFailureKind::InvalidBindingSnapshot => {
            BillingPreflightFailureKind::InvalidRateCardBinding
        }
        RatingContextFailureKind::RateCardStore
        | RatingContextFailureKind::RateCardSnapshotMissing => {
            BillingPreflightFailureKind::RateCardUnavailable
        }
        RatingContextFailureKind::InvalidRateCardSnapshot => {
            BillingPreflightFailureKind::InvalidRateCardSnapshot
        }
        RatingContextFailureKind::ModelKindMismatch => {
            BillingPreflightFailureKind::ModelKindMismatch
        }
        RatingContextFailureKind::PricingAdjustmentStore => {
            BillingPreflightFailureKind::PricingAdjustmentUnavailable
        }
        RatingContextFailureKind::InvalidContextSnapshot => {
            BillingPreflightFailureKind::InvalidRatingContext
        }
    }
}

fn map_fx_failure(error: FxRateRepositoryError) -> BillingPreflightFailure {
    let kind = match error {
        FxRateRepositoryError::GlobalRateMissing { .. } => {
            BillingPreflightFailureKind::GlobalFxMissing
        }
        FxRateRepositoryError::PairMissing { .. } => BillingPreflightFailureKind::FxPairMissing,
        FxRateRepositoryError::Integrity(_)
        | FxRateRepositoryError::InvalidObservation(_)
        | FxRateRepositoryError::Conversion(_) => BillingPreflightFailureKind::FxIntegrity,
        _ => BillingPreflightFailureKind::FxUnavailable,
    };
    BillingPreflightFailure::new(kind)
}

fn map_credit_failure(error: CreditAdmissionError) -> BillingPreflightFailure {
    match error {
        CreditAdmissionError::Exhausted(snapshot) => BillingPreflightFailure::with_credit(
            BillingPreflightFailureKind::CreditBalanceExhausted,
            snapshot,
        ),
        CreditAdmissionError::Closed(snapshot) => BillingPreflightFailure::with_credit(
            BillingPreflightFailureKind::CreditAccountClosed,
            snapshot,
        ),
        CreditAdmissionError::AccountNotFound => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditAccountMissing)
        }
        CreditAdmissionError::StateUnavailable(_) => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditUnavailable)
        }
        CreditAdmissionError::Integrity(_) => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditIntegrity)
        }
    }
}

#[cfg(test)]
mod tests;
