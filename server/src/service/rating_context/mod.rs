use {
    crate::service::{
        cache::types::{CacheModelRateCardBinding, CachePublishedVersionSnapshot},
        catalog::CatalogService,
    },
    cyder_domain::cost::{
        rate_card::PublishedVersionResolutionError,
        rating::{
            RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
            RatingContextState,
        },
    },
    cyder_domain::enums::ModelKind,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RatingDispatchTarget {
    pub(crate) provider_id: i64,
    pub(crate) model_id: i64,
    pub(crate) model_kind: ModelKind,
    pub(crate) upstream_source_id: i64,
    pub(crate) rate_card_binding: Option<CacheModelRateCardBinding>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RatingContextFailureKind {
    InvalidBindingSnapshot,
    RateCardStore,
    RateCardSnapshotMissing,
    InvalidRateCardSnapshot,
    ModelKindMismatch,
    PromotionStore,
    InvalidContextSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RatingContextResolution {
    pub(crate) snapshot: Option<RatingContextSnapshot>,
    pub(crate) failure: Option<RatingContextFailureKind>,
    valid_until: Option<i64>,
}

impl RatingContextResolution {
    fn snapshot(snapshot: RatingContextSnapshot, valid_until: Option<i64>) -> Self {
        Self {
            snapshot: Some(snapshot),
            failure: None,
            valid_until,
        }
    }

    fn failed(
        target: RatingDispatchTarget,
        pricing_at: i64,
        binding: Option<RateCardBindingSnapshot>,
        failure: RatingContextFailureKind,
    ) -> Self {
        let snapshot = RatingContextSnapshot::try_new(
            pricing_at,
            target.provider_id,
            target.model_id,
            target.upstream_source_id,
            binding,
            None,
            None,
            RatingContextState::ResolutionFailed,
        )
        .ok();
        Self {
            snapshot,
            failure: Some(failure),
            valid_until: None,
        }
    }

    pub(crate) fn at_pricing_time(&self, pricing_at: i64) -> Option<Self> {
        let previous_pricing_at = self
            .snapshot
            .as_ref()
            .map(RatingContextSnapshot::pricing_at)?;
        if pricing_at < previous_pricing_at
            || self
                .valid_until
                .is_some_and(|valid_until| pricing_at >= valid_until)
        {
            return None;
        }
        let snapshot = self.snapshot.as_ref()?;
        let repriced = RatingContextSnapshot::try_new(
            pricing_at,
            snapshot.provider_id(),
            snapshot.model_id(),
            snapshot.upstream_source_id(),
            snapshot.binding(),
            snapshot.version().cloned(),
            snapshot.promotion().cloned(),
            snapshot.state(),
        )
        .ok()?;
        Some(Self {
            snapshot: Some(repriced),
            failure: self.failure,
            valid_until: self.valid_until,
        })
    }

    #[cfg(test)]
    fn valid_until(&self) -> Option<i64> {
        self.valid_until
    }
}

pub(crate) async fn resolve_dispatch_rating_context(
    catalog: &CatalogService,
    target: RatingDispatchTarget,
    pricing_at: i64,
) -> RatingContextResolution {
    let Some(cached_binding) = target.rate_card_binding else {
        return match RatingContextSnapshot::try_new(
            pricing_at,
            target.provider_id,
            target.model_id,
            target.upstream_source_id,
            None,
            None,
            None,
            RatingContextState::MissingBinding,
        ) {
            Ok(snapshot) => RatingContextResolution::snapshot(snapshot, None),
            Err(_) => RatingContextResolution::failed(
                target,
                pricing_at,
                None,
                RatingContextFailureKind::InvalidContextSnapshot,
            ),
        };
    };
    let binding = match RateCardBindingSnapshot::try_new(
        target.model_id,
        cached_binding.revision,
        cached_binding.rate_card_id,
    ) {
        Ok(binding) => binding,
        Err(_) => {
            return RatingContextResolution::failed(
                target,
                pricing_at,
                None,
                RatingContextFailureKind::InvalidBindingSnapshot,
            );
        }
    };

    let timeline = match catalog
        .get_rate_card_timeline(cached_binding.rate_card_id)
        .await
    {
        Ok(timeline) => timeline,
        Err(_) => {
            return RatingContextResolution::failed(
                target,
                pricing_at,
                Some(binding),
                RatingContextFailureKind::RateCardStore,
            );
        }
    };
    let next_version_at = timeline.as_ref().and_then(|timeline| {
        timeline
            .versions
            .iter()
            .map(|version| version.effective_from)
            .filter(|effective_from| *effective_from > pricing_at)
            .min()
    });
    let selected_version = match timeline
        .as_ref()
        .map(|timeline| timeline.resolve(pricing_at))
        .transpose()
    {
        Ok(Some(version)) => version,
        Ok(None) | Err(PublishedVersionResolutionError::NoEffectiveVersion { .. }) => {
            return match RatingContextSnapshot::try_new(
                pricing_at,
                target.provider_id,
                target.model_id,
                target.upstream_source_id,
                Some(binding),
                None,
                None,
                RatingContextState::MissingEffectiveVersion,
            ) {
                Ok(snapshot) => RatingContextResolution::snapshot(snapshot, next_version_at),
                Err(_) => RatingContextResolution::failed(
                    target,
                    pricing_at,
                    Some(binding),
                    RatingContextFailureKind::InvalidContextSnapshot,
                ),
            };
        }
        Err(PublishedVersionResolutionError::NegativePricingAt) => {
            return RatingContextResolution::failed(
                target,
                pricing_at,
                Some(binding),
                RatingContextFailureKind::RateCardStore,
            );
        }
    };
    let cached_version = match catalog
        .get_published_rate_card_version(selected_version.version_id)
        .await
    {
        Ok(Some(version)) => version,
        Ok(None) => {
            return RatingContextResolution::failed(
                target,
                pricing_at,
                Some(binding),
                RatingContextFailureKind::RateCardSnapshotMissing,
            );
        }
        Err(_) => {
            return RatingContextResolution::failed(
                target,
                pricing_at,
                Some(binding),
                RatingContextFailureKind::RateCardStore,
            );
        }
    };
    let version = match freeze_rate_card_version(&cached_version) {
        Some(version) => version,
        None => {
            return RatingContextResolution::failed(
                target,
                pricing_at,
                Some(binding),
                RatingContextFailureKind::InvalidRateCardSnapshot,
            );
        }
    };
    if version.model_kind() != target.model_kind {
        return RatingContextResolution::failed(
            target,
            pricing_at,
            Some(binding),
            RatingContextFailureKind::ModelKindMismatch,
        );
    }

    let promotion_resolution = match catalog
        .resolve_effective_promotion(target.provider_id, target.model_id, pricing_at)
        .await
    {
        Ok(resolution) => resolution,
        Err(_) => {
            return RatingContextResolution::failed(
                target,
                pricing_at,
                Some(binding),
                RatingContextFailureKind::PromotionStore,
            );
        }
    };
    let valid_until = next_version_at
        .into_iter()
        .chain(promotion_resolution.next_change_at)
        .min();
    match RatingContextSnapshot::try_new(
        pricing_at,
        target.provider_id,
        target.model_id,
        target.upstream_source_id,
        Some(binding),
        Some(version),
        promotion_resolution.winner,
        RatingContextState::Resolved,
    ) {
        Ok(snapshot) => RatingContextResolution::snapshot(snapshot, valid_until),
        Err(_) => RatingContextResolution::failed(
            target,
            pricing_at,
            Some(binding),
            RatingContextFailureKind::InvalidContextSnapshot,
        ),
    }
}

fn freeze_rate_card_version(
    cached: &CachePublishedVersionSnapshot,
) -> Option<RateCardVersionSnapshot> {
    let published = cached.clone().try_into_domain().ok()?;
    RateCardVersionSnapshot::try_new(
        published.rate_card_id(),
        published.version_id(),
        published.version_number().get(),
        published.revision().get(),
        published.model_kind(),
        published.currency().clone(),
        published.effective_from(),
        published.config().config().clone(),
    )
    .ok()
}

#[cfg(test)]
mod tests;
