use crate::service::{
    cache::types::CacheModelRateCardBinding,
    catalog::{CatalogRateCardResolutionError, CatalogService},
};
use cyder_database::fx_rate::{FxRateRepository, FxRateRepositoryError};
use cyder_domain::{
    cost::{
        rate_card::CurrencyCode,
        rating::v4::{
            ComponentBillingContextV3, ComponentRatingContextV3, FrozenFxConversionV2,
            FrozenRateCardV2,
        },
    },
    enums::BillingMode,
    usage::v2::UsageComponentIdentity,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RatingDispatchTarget {
    pub(crate) identity: UsageComponentIdentity,
    pub(crate) rate_card_binding: CacheModelRateCardBinding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RatingContextFailureKind {
    InvalidBindingSnapshot,
    MissingEffectiveRateCardVersion,
    RateCardStore,
    RateCardSnapshotMissing,
    InvalidRateCardSnapshot,
    BillingSceneMismatch,
    PricingAdjustmentStore,
    InvalidContextSnapshot,
    FxUnavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RatingContextResolution {
    pub(crate) component: ComponentRatingContextV3,
    pub(crate) valid_until: Option<i64>,
}

pub(crate) async fn resolve_dispatch_rating_context(
    catalog: &CatalogService,
    database: &cyder_database::runtime::DatabaseRuntime,
    target: RatingDispatchTarget,
    account_currency: &CurrencyCode,
    pricing_at: i64,
) -> Result<RatingContextResolution, RatingContextFailureKind> {
    let binding = target.rate_card_binding;
    let billing = match binding.billing_mode {
        BillingMode::Free => ComponentBillingContextV3::Free {
            retained_rate_card_id: None,
            retained_rate_card_version_id: None,
        },
        BillingMode::Metered => {
            let rate_card_id = binding
                .rate_card_id
                .ok_or(RatingContextFailureKind::InvalidBindingSnapshot)?;
            let cached = catalog
                .resolve_published_rate_card_version(rate_card_id, pricing_at)
                .await
                .map_err(map_rate_card_resolution_error)?;
            let pricing = cached
                .as_ref()
                .clone()
                .try_into_rating_snapshot()
                .map_err(|_| RatingContextFailureKind::InvalidRateCardSnapshot)?;
            if pricing.scene() != target.identity.scene {
                return Err(RatingContextFailureKind::BillingSceneMismatch);
            }
            let currency = CurrencyCode::parse(&cached.currency_code)
                .map_err(|_| RatingContextFailureKind::InvalidRateCardSnapshot)?;
            let rate_card = FrozenRateCardV2::try_new(
                cached.rate_card_id,
                cached.version_id,
                cached.version_number,
                cached.effective_from,
                currency,
                pricing,
                target.identity.scene,
            )
            .map_err(|_| RatingContextFailureKind::InvalidRateCardSnapshot)?;
            let adjustment = catalog
                .resolve_effective_pricing_adjustment(target.identity.model_id, pricing_at)
                .await
                .map_err(|_| RatingContextFailureKind::PricingAdjustmentStore)?
                .winner;
            ComponentBillingContextV3::Metered {
                rate_card: Some(rate_card),
                adjustment,
            }
        }
    };

    let (fx, rate_card_id) = match &billing {
        ComponentBillingContextV3::Free { .. } => (None, None),
        ComponentBillingContextV3::Metered {
            rate_card: Some(rate_card),
            ..
        } => {
            let fx = if &rate_card.currency == account_currency {
                FrozenFxConversionV2::identity(account_currency.clone())
            } else {
                let snapshot = FxRateRepository::resolve(
                    database,
                    rate_card.currency.clone(),
                    account_currency.clone(),
                    pricing_at,
                )
                .await
                .map_err(map_fx_error)?;
                FrozenFxConversionV2::rate(
                    snapshot.fact_id,
                    snapshot.source_currency,
                    snapshot.account_currency,
                    snapshot.ratio,
                    snapshot.observed_at,
                )
                .map_err(|_| RatingContextFailureKind::FxUnavailable)?
            };
            (Some(fx), Some(rate_card.rate_card_id))
        }
        ComponentBillingContextV3::Metered {
            rate_card: None, ..
        } => return Err(RatingContextFailureKind::RateCardSnapshotMissing),
    };

    let next_rate_version = match rate_card_id {
        Some(rate_card_id) => catalog
            .get_rate_card_timeline(rate_card_id)
            .await
            .map_err(|_| RatingContextFailureKind::RateCardStore)?
            .and_then(|timeline| {
                timeline
                    .versions
                    .iter()
                    .map(|version| version.effective_from)
                    .filter(|boundary| *boundary > pricing_at)
                    .min()
            }),
        None => None,
    };
    let next_adjustment = catalog
        .get_pricing_adjustment_timeline(target.identity.model_id)
        .await
        .map_err(|_| RatingContextFailureKind::PricingAdjustmentStore)?
        .and_then(|timeline| timeline.next_change_after(pricing_at));

    let component = ComponentRatingContextV3::try_new(
        target.identity,
        billing,
        fx,
        account_currency,
        pricing_at,
    )
    .map_err(|_| RatingContextFailureKind::InvalidContextSnapshot)?;
    Ok(RatingContextResolution {
        component,
        valid_until: next_rate_version.into_iter().chain(next_adjustment).min(),
    })
}

fn map_fx_error(_error: FxRateRepositoryError) -> RatingContextFailureKind {
    RatingContextFailureKind::FxUnavailable
}

fn map_rate_card_resolution_error(
    error: CatalogRateCardResolutionError,
) -> RatingContextFailureKind {
    match error {
        CatalogRateCardResolutionError::Resolution(
            cyder_domain::cost::rate_card::PublishedVersionResolutionError::NoEffectiveVersion {
                ..
            },
        ) => RatingContextFailureKind::MissingEffectiveRateCardVersion,
        CatalogRateCardResolutionError::Resolution(
            cyder_domain::cost::rate_card::PublishedVersionResolutionError::NegativePricingAt,
        ) => RatingContextFailureKind::InvalidBindingSnapshot,
        CatalogRateCardResolutionError::SnapshotMissing { .. } => {
            RatingContextFailureKind::RateCardSnapshotMissing
        }
        CatalogRateCardResolutionError::Store(_) => RatingContextFailureKind::RateCardStore,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_effective_rate_card_version_is_a_fail_closed_pricing_gap() {
        let failure = CatalogRateCardResolutionError::Resolution(
            cyder_domain::cost::rate_card::PublishedVersionResolutionError::NoEffectiveVersion {
                rate_card_id: 7,
                pricing_at: 99,
            },
        );
        assert_eq!(
            map_rate_card_resolution_error(failure),
            RatingContextFailureKind::MissingEffectiveRateCardVersion
        );
    }
}
