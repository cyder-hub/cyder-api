//! Native owner pricing resolution; FX belongs to the request, never an owner.

use super::{CatalogService, RatingContextFailureKind, resolve_valuation_price};
use crate::service::billing_context::{BillingPreflightFailure, BillingPreflightFailureKind};
use cyder_database::runtime::DatabaseRuntime;
use cyder_domain::{
    cost::rating::{FrozenAccountingProfile, PricingUnavailableReason},
    usage::observation::UsageComponentIdentity,
};
use tokio::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountingRatingDispatchTarget {
    pub(crate) identity: UsageComponentIdentity,
    pub(crate) profile: FrozenAccountingProfile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ComponentPrice {
    Ready(super::FrozenValuationPrice),
    Unavailable(PricingUnavailableReason),
    CostDisabled,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ComponentPricing {
    pub(crate) identity: UsageComponentIdentity,
    pub(crate) profile: FrozenAccountingProfile,
    pub(crate) pricing: ComponentPrice,
    pub(crate) diagnostic: bool,
}
impl ComponentPricing {
    pub(crate) fn accounting_mode(&self) -> cyder_domain::cost::accounting::AccountingMode {
        self.profile.accounting_mode
    }
    pub(crate) fn requires_wallet(&self) -> bool {
        !self.diagnostic && self.accounting_mode().requires_wallet()
    }
    #[cfg(test)]
    pub(crate) fn valuation_ready(&self) -> bool {
        matches!(self.pricing, ComponentPrice::Ready(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountingRatingResolution {
    pub(crate) component: ComponentPricing,
    pub(crate) valid_until: Option<i64>,
}

pub(crate) async fn resolve_dispatch_accounting_rating_context(
    catalog: &CatalogService,
    database: &DatabaseRuntime,
    target: AccountingRatingDispatchTarget,
    pricing_at: i64,
    lookup_deadline: Instant,
    diagnostic: bool,
) -> Result<AccountingRatingResolution, BillingPreflightFailure> {
    target
        .profile
        .validate_for(&target.identity)
        .map_err(|_| failure(BillingPreflightFailureKind::InvalidRateCardBinding))?;
    if diagnostic && !target.profile.accounting_mode.includes_cost() {
        return Ok(AccountingRatingResolution {
            component: ComponentPricing {
                identity: target.identity,
                profile: target.profile,
                pricing: ComponentPrice::CostDisabled,
                diagnostic,
            },
            valid_until: None,
        });
    }
    let needs_wallet = !diagnostic && target.profile.accounting_mode.requires_wallet();
    let price = match target.profile.rate_card_id {
        None => Err((PricingUnavailableReason::MissingBinding, None)),
        Some(_) if Instant::now() >= lookup_deadline => {
            Err((PricingUnavailableReason::LookupTimeout, None))
        }
        Some(id) => match tokio::time::timeout_at(
            lookup_deadline,
            resolve_valuation_price(catalog, database, &target.identity, id, pricing_at),
        )
        .await
        {
            Ok(Ok(resolution)) => Ok(resolution),
            Ok(Err(error)) => Err((valuation_failure(error.kind), error.valid_until)),
            Err(_) => Err((PricingUnavailableReason::LookupTimeout, None)),
        },
    };
    let (pricing, valid_until) = match price {
        Ok(resolution) => (
            ComponentPrice::Ready(resolution.price),
            resolution.valid_until,
        ),
        Err((reason, _)) if needs_wallet => return Err(failure(admission_failure(reason))),
        Err((reason, boundary)) => (ComponentPrice::Unavailable(reason), boundary),
    };
    Ok(AccountingRatingResolution {
        component: ComponentPricing {
            identity: target.identity,
            profile: target.profile,
            pricing,
            diagnostic,
        },
        valid_until,
    })
}

fn failure(kind: BillingPreflightFailureKind) -> BillingPreflightFailure {
    BillingPreflightFailure::new(kind)
}

fn valuation_failure(kind: RatingContextFailureKind) -> PricingUnavailableReason {
    match kind {
        RatingContextFailureKind::MissingEffectiveRateCardVersion => {
            PricingUnavailableReason::MissingEffectiveRateCardVersion
        }
        RatingContextFailureKind::BillingSceneMismatch => {
            PricingUnavailableReason::BillingSceneMismatch
        }
        RatingContextFailureKind::PricingAdjustmentStore => {
            PricingUnavailableReason::PricingAdjustmentUnavailable
        }
        RatingContextFailureKind::ScheduleUnavailable => {
            PricingUnavailableReason::ScheduleUnavailable
        }
        RatingContextFailureKind::MissingEffectiveScheduleVersion => {
            PricingUnavailableReason::MissingEffectiveScheduleVersion
        }
        RatingContextFailureKind::RateCardStore => PricingUnavailableReason::RateCardUnavailable,
        _ => PricingUnavailableReason::InvalidRateCard,
    }
}

pub(crate) fn admission_failure(reason: PricingUnavailableReason) -> BillingPreflightFailureKind {
    match reason {
        PricingUnavailableReason::MissingBinding => {
            BillingPreflightFailureKind::MissingRateCardBinding
        }
        PricingUnavailableReason::MissingEffectiveRateCardVersion => {
            BillingPreflightFailureKind::MissingRateCardVersion
        }
        PricingUnavailableReason::RateCardUnavailable => {
            BillingPreflightFailureKind::RateCardUnavailable
        }
        PricingUnavailableReason::InvalidRateCard => {
            BillingPreflightFailureKind::InvalidRateCardSnapshot
        }
        PricingUnavailableReason::BillingSceneMismatch => {
            BillingPreflightFailureKind::BillingSceneMismatch
        }
        PricingUnavailableReason::ScheduleUnavailable
        | PricingUnavailableReason::MissingEffectiveScheduleVersion => {
            BillingPreflightFailureKind::ScheduleUnavailable
        }
        PricingUnavailableReason::PricingAdjustmentUnavailable => {
            BillingPreflightFailureKind::PricingAdjustmentUnavailable
        }
        PricingUnavailableReason::LookupTimeout => BillingPreflightFailureKind::LookupTimeout,
    }
}

#[cfg(test)]
pub(crate) mod tests;
