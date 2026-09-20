use std::time::Duration;

use serde::Serialize;

use crate::service::{
    app_state::AppState,
    cache::types::CacheModelRateCardBinding,
    rating_context::{
        RatingContextFailureKind, RatingContextResolution, RatingDispatchTarget,
        resolve_dispatch_rating_context,
    },
    runtime::credit::{CreditAdmissionError, CreditRuntimeLease, CreditRuntimeSnapshot},
};
use cyder_database::{
    credit_account::CreditAccountRepository, credit_replenishment::CreditReplenishmentRepository,
};
use cyder_domain::{
    cost::{
        preflight::{FrozenCreditAdmissionV2, FrozenDispatchPricingV3, KnownDispatchPriceFactV3},
        rate_card::CurrencyCode,
        rating::v4::RatingContextV3,
    },
    enums::BillingMode,
    usage::v2::UsageComponentIdentity,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModelBillingReadiness {
    Free,
    MeteredReady,
    MissingRateCardBinding,
}

pub(crate) fn project_model_billing_readiness(
    rate_card_binding: Option<&CacheModelRateCardBinding>,
) -> ModelBillingReadiness {
    match rate_card_binding.map(|binding| binding.billing_mode) {
        Some(BillingMode::Free) => ModelBillingReadiness::Free,
        Some(BillingMode::Metered)
            if rate_card_binding
                .and_then(|binding| binding.rate_card_id)
                .is_some() =>
        {
            ModelBillingReadiness::MeteredReady
        }
        Some(BillingMode::Metered) | None => ModelBillingReadiness::MissingRateCardBinding,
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
    BillingSceneMismatch,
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
            Self::BillingSceneMismatch => "billing_scene_mismatch",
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BillingDispatchTarget {
    pub(crate) request_id: String,
    pub(crate) api_key_id: i64,
    pub(crate) channel_api: cyder_domain::channel::FrozenChannelApiIdentity,
    pub(crate) primary: UsageComponentIdentity,
    pub(crate) primary_profile: CacheModelRateCardBinding,
    pub(crate) additional_components: Vec<(UsageComponentIdentity, CacheModelRateCardBinding)>,
    pub(crate) known_price_facts: Vec<KnownDispatchPriceFactV3>,
}

pub(crate) struct BillingContextResolution {
    pricing: FrozenDispatchPricingV3,
    billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
    credit_lease: Option<CreditRuntimeLease>,
}

pub(crate) struct BillingDispatchResolution {
    pub(crate) pricing_at: i64,
    pub(crate) snapshot: Option<FrozenDispatchPricingV3>,
    pub(crate) billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
}

impl BillingContextResolution {
    pub(crate) fn snapshot(&self) -> &FrozenDispatchPricingV3 {
        &self.pricing
    }

    pub(crate) fn take_credit_lease(&mut self) -> Option<CreditRuntimeLease> {
        self.credit_lease.take()
    }

    pub(crate) async fn release_credit_lease(&mut self) {
        if let Some(lease) = self.credit_lease.take() {
            lease.release().await;
        }
    }

    pub(crate) async fn at_dispatch_boundary(
        &self,
        _database: &cyder_database::runtime::DatabaseRuntime,
    ) -> Result<BillingDispatchResolution, BillingPreflightFailure> {
        let pricing_at = chrono::Utc::now().timestamp_millis().max(0);
        Ok(BillingDispatchResolution {
            pricing_at,
            snapshot: (!self.pricing.requires_refresh(pricing_at)).then(|| self.pricing.clone()),
            billing_profiles: self.billing_profiles.clone(),
        })
    }
}

pub(crate) async fn resolve_dispatch_billing_context(
    app_state: &AppState,
    target: BillingDispatchTarget,
    pricing_at: i64,
) -> Result<BillingContextResolution, BillingPreflightFailure> {
    let mut pricing_at = pricing_at;
    let mut components = Vec::with_capacity(1 + target.additional_components.len());
    components.push((target.primary, target.primary_profile));
    components.extend(target.additional_components);
    if components.iter().any(|(_, profile)| {
        project_model_billing_readiness(Some(profile))
            == ModelBillingReadiness::MissingRateCardBinding
    }) {
        return Err(BillingPreflightFailure::new(
            BillingPreflightFailureKind::MissingRateCardBinding,
        ));
    }
    let has_metered = components
        .iter()
        .any(|(_, profile)| profile.billing_mode == BillingMode::Metered);
    let billing_profiles = components
        .iter()
        .map(
            |(identity, profile)| cyder_database::terminal_v17::BillingProfileSnapshotV17 {
                component_id: identity.component_id,
                profile_id: profile.profile_id,
                profile_version_id: profile.profile_version_id,
            },
        )
        .collect::<Vec<_>>();

    let mut credit_lease = None;
    let (account_currency, credit) = if has_metered {
        let account =
            CreditAccountRepository::load_by_api_key(&app_state.database(), target.api_key_id)
                .await
                .map_err(|_| {
                    BillingPreflightFailure::new(BillingPreflightFailureKind::CreditUnavailable)
                })?
                .ok_or_else(|| {
                    BillingPreflightFailure::new(BillingPreflightFailureKind::CreditAccountMissing)
                })?;
        let currency = CurrencyCode::parse(account.currency.as_str()).map_err(|_| {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditCurrencyMismatch)
        })?;
        let lease = match app_state.credit_runtime().admit(account.id).await {
            Ok(lease) => lease,
            Err(error) => {
                let failure = map_credit_failure(error);
                if failure.kind != BillingPreflightFailureKind::CreditBalanceExhausted {
                    return Err(failure);
                }
                let next_replenishment_at = CreditReplenishmentRepository::load_by_account(
                    &app_state.database(),
                    account.id,
                )
                .await
                .ok()
                .flatten()
                .and_then(|plan| plan.enabled.then_some(plan.next_scheduled_at).flatten());
                return Err(failure.with_next_replenishment_at(next_replenishment_at));
            }
        };
        let snapshot = lease.snapshot();
        // Credit verification can complete in a later millisecond than the
        // caller's initial pricing instant, especially with a remote database.
        // The frozen rating graph must never predate the evidence used to
        // admit its credit account.
        pricing_at = pricing_at.max(snapshot.verified_at);
        let frozen = FrozenCreditAdmissionV2 {
            account_id: snapshot.facts.account_id,
            api_key_id: snapshot.facts.api_key_id,
            currency: currency.clone(),
            status: snapshot.facts.status,
            revision: snapshot.facts.revision.projection,
            available_amount_picos: snapshot.facts.available_amount_picos,
            verified_at: snapshot.verified_at,
        };
        credit_lease = Some(lease);
        (currency, Some(frozen))
    } else {
        (
            CurrencyCode::parse("USD").expect("USD is a valid currency"),
            None,
        )
    };

    let mut rating_components = Vec::with_capacity(components.len());
    let mut valid_until: Option<i64> = None;
    for (identity, rate_card_binding) in components {
        let resolution = resolve_dispatch_rating_context(
            &app_state.catalog(),
            &app_state.database(),
            RatingDispatchTarget {
                identity,
                rate_card_binding,
            },
            &account_currency,
            pricing_at,
        )
        .await
        .map_err(|failure| BillingPreflightFailure::new(map_rating_failure(failure)))?;
        valid_until = valid_until.into_iter().chain(resolution.valid_until).min();
        rating_components.push(resolution.component);
    }
    let rating = RatingContextV3::try_new(
        target.request_id,
        pricing_at,
        account_currency,
        rating_components,
    )
    .map_err(|_| BillingPreflightFailure::new(BillingPreflightFailureKind::InvalidRatingContext))?;
    // Materialization records facts that are known before dispatch (for
    // example the requested image specification) independently of billing
    // mode. FREE components have no price-selection contract, so those facts
    // must not be presented to the metered preflight selector.
    let metered_known_price_facts = target
        .known_price_facts
        .iter()
        .filter(|fact| {
            rating
                .component(fact.component_id)
                .is_some_and(|component| component.billing.mode() == BillingMode::Metered)
        })
        .cloned()
        .collect::<Vec<_>>();
    let pricing = match FrozenDispatchPricingV3::try_new(
        rating,
        credit,
        valid_until,
        &metered_known_price_facts,
    ) {
        Ok(value) => value,
        Err(error) => {
            if let Some(lease) = credit_lease.take() {
                lease.release().await;
            }
            let kind = match error {
                cyder_domain::cost::preflight::DispatchPricingAdmissionError::CreditClosed => {
                    BillingPreflightFailureKind::CreditAccountClosed
                }
                cyder_domain::cost::preflight::DispatchPricingAdmissionError::CreditExhausted => {
                    BillingPreflightFailureKind::CreditBalanceExhausted
                }
                _ => BillingPreflightFailureKind::InvalidRatingContext,
            };
            return Err(BillingPreflightFailure::new(kind));
        }
    };
    Ok(BillingContextResolution {
        pricing,
        billing_profiles,
        credit_lease,
    })
}

const fn map_rating_failure(failure: RatingContextFailureKind) -> BillingPreflightFailureKind {
    match failure {
        RatingContextFailureKind::InvalidBindingSnapshot => {
            BillingPreflightFailureKind::InvalidRateCardBinding
        }
        RatingContextFailureKind::MissingEffectiveRateCardVersion => {
            BillingPreflightFailureKind::MissingRateCardVersion
        }
        RatingContextFailureKind::RateCardStore
        | RatingContextFailureKind::RateCardSnapshotMissing => {
            BillingPreflightFailureKind::RateCardUnavailable
        }
        RatingContextFailureKind::InvalidRateCardSnapshot => {
            BillingPreflightFailureKind::InvalidRateCardSnapshot
        }
        RatingContextFailureKind::BillingSceneMismatch => {
            BillingPreflightFailureKind::BillingSceneMismatch
        }
        RatingContextFailureKind::PricingAdjustmentStore => {
            BillingPreflightFailureKind::PricingAdjustmentUnavailable
        }
        RatingContextFailureKind::InvalidContextSnapshot => {
            BillingPreflightFailureKind::InvalidRatingContext
        }
        RatingContextFailureKind::FxUnavailable => BillingPreflightFailureKind::FxUnavailable,
    }
}

fn map_credit_failure(error: CreditAdmissionError) -> BillingPreflightFailure {
    match error {
        CreditAdmissionError::AccountNotFound => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditAccountMissing)
        }
        CreditAdmissionError::Closed(snapshot) => BillingPreflightFailure::with_credit(
            BillingPreflightFailureKind::CreditAccountClosed,
            snapshot,
        ),
        CreditAdmissionError::Exhausted(snapshot) => BillingPreflightFailure::with_credit(
            BillingPreflightFailureKind::CreditBalanceExhausted,
            snapshot,
        ),
        CreditAdmissionError::StateUnavailable(_) => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditUnavailable)
        }
        CreditAdmissionError::Integrity(_) => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditIntegrity)
        }
    }
}

pub(crate) const RATING_CONTEXT_LOOKUP_TIMEOUT: Duration = Duration::from_millis(250);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_effective_version_becomes_a_rate_card_preflight_rejection() {
        assert_eq!(
            map_rating_failure(RatingContextFailureKind::MissingEffectiveRateCardVersion),
            BillingPreflightFailureKind::MissingRateCardVersion
        );
    }
}
