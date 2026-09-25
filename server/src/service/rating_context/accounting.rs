//! Four-state component resolution for V19 dispatch.

use super::{CatalogService, RatingContextFailureKind, resolve_valuation_price};
use crate::service::billing_context::{BillingPreflightFailure, BillingPreflightFailureKind};
use cyder_database::{fx_rate::FxRateRepository, runtime::DatabaseRuntime};
use cyder_domain::{
    cost::{
        rate_card::CurrencyCode,
        rating::{
            v4::FrozenFxConversionV2,
            v6::{
                ComponentRatingContextV5, FrozenAccountingProfileV1, FrozenComponentPricingV1,
                PricingUnavailableReason,
            },
        },
    },
    usage::v2::UsageComponentIdentity,
};
use tokio::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountingRatingDispatchTarget {
    pub(crate) identity: UsageComponentIdentity,
    pub(crate) profile: FrozenAccountingProfileV1,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountingRatingResolution {
    pub(crate) component: ComponentRatingContextV5,
    pub(crate) valid_until: Option<i64>,
}

pub(crate) async fn resolve_dispatch_accounting_rating_context(
    catalog: &CatalogService,
    database: &DatabaseRuntime,
    target: AccountingRatingDispatchTarget,
    account_currency: Option<&CurrencyCode>,
    pricing_at: i64,
    lookup_deadline: Instant,
) -> Result<AccountingRatingResolution, BillingPreflightFailure> {
    target
        .profile
        .validate_for(&target.identity)
        .map_err(|_| failure(BillingPreflightFailureKind::InvalidRateCardBinding))?;
    let needs_wallet = target.profile.accounting_mode.requires_wallet();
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
            FrozenComponentPricingV1::Ready(resolution.price),
            resolution.valid_until,
        ),
        Err((reason, _)) if needs_wallet => return Err(failure(admission_failure(reason))),
        Err((reason, boundary)) => (FrozenComponentPricingV1::Unavailable(reason), boundary),
    };
    let wallet_fx = if needs_wallet {
        let target_currency = account_currency
            .ok_or_else(|| failure(BillingPreflightFailureKind::CreditCurrencyMismatch))?;
        let FrozenComponentPricingV1::Ready(price) = &pricing else {
            unreachable!("wallet price failures return above")
        };
        if price.currency() == target_currency {
            Some(FrozenFxConversionV2::identity(target_currency.clone()))
        } else {
            let fx = tokio::time::timeout_at(
                lookup_deadline,
                FxRateRepository::resolve(
                    database,
                    price.currency().clone(),
                    target_currency.clone(),
                    pricing_at,
                ),
            )
            .await
            .map_err(|_| failure(BillingPreflightFailureKind::LookupTimeout))?
            .map_err(|_| failure(BillingPreflightFailureKind::FxUnavailable))?;
            Some(
                FrozenFxConversionV2::rate(
                    fx.fact_id,
                    fx.source_currency,
                    fx.account_currency,
                    fx.ratio,
                    fx.observed_at,
                )
                .map_err(|_| failure(BillingPreflightFailureKind::FxIntegrity))?,
            )
        }
    } else {
        None
    };
    Ok(AccountingRatingResolution {
        component: ComponentRatingContextV5 {
            identity: target.identity,
            profile: target.profile,
            pricing,
            wallet_fx,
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
