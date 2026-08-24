use crate::{
    cost::{
        rate_card::PublishedVersionResolutionError,
        rating::{
            RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
            RatingContextState,
        },
    },
    schema::enum_def::ModelKind,
    service::{
        cache::types::{CacheModelRateCardBinding, CachePublishedVersionSnapshot},
        catalog::CatalogService,
    },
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
    LookupTimeout,
}

impl RatingContextFailureKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidBindingSnapshot => "invalid_binding_snapshot",
            Self::RateCardStore => "rate_card_store",
            Self::RateCardSnapshotMissing => "rate_card_snapshot_missing",
            Self::InvalidRateCardSnapshot => "invalid_rate_card_snapshot",
            Self::ModelKindMismatch => "model_kind_mismatch",
            Self::PromotionStore => "promotion_store",
            Self::InvalidContextSnapshot => "invalid_context_snapshot",
            Self::LookupTimeout => "lookup_timeout",
        }
    }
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

    pub(crate) fn lookup_timed_out(target: RatingDispatchTarget, pricing_at: i64) -> Self {
        Self::failed(
            target,
            pricing_at,
            target.rate_card_binding.and_then(|cached| {
                RateCardBindingSnapshot::try_new(
                    target.model_id,
                    cached.revision,
                    cached.rate_card_id,
                )
                .ok()
            }),
            RatingContextFailureKind::LookupTimeout,
        )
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
mod tests {
    use super::*;
    use crate::{
        database::{
            TestDatabase,
            model::Model,
            provider::{NewProvider, Provider},
            upstream_source::NewUpstreamSource,
        },
        schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType},
    };

    async fn seeded_catalog(
        name: &str,
    ) -> (TestDatabase, CatalogService, RatingDispatchTarget, i64, i64) {
        let database = TestDatabase::new_sqlite_default(name).await;
        let runtime = database.runtime();
        let provider_id = 61_001;
        let source_id = 61_002;
        let provider = Provider::create(
            &runtime,
            &NewProvider {
                id: provider_id,
                provider_key: "rating-context-provider".to_string(),
                name: "Rating Context Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://api.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .unwrap();
        let model = Model::create(
            &runtime,
            provider.id,
            "rating-context-model",
            None,
            ModelKind::Chat,
            true,
        )
        .await
        .unwrap();
        let card_id = 62_001;
        let first_version_id = 62_101;
        let second_version_id = 62_102;
        database
            .execute_sqlite_batch(format!(
                "INSERT INTO rate_card (
                    id, name, name_key, description, model_kind, currency_code,
                    state, revision, created_at, updated_at
                 ) VALUES (
                    {card_id}, 'Rating context', 'rating context', NULL, 'CHAT', 'USD',
                    'ACTIVE', 0, 1, 1
                 );
                 INSERT INTO rate_card_version (
                    id, rate_card_id, version_number, state, revision, effective_from,
                    created_at, updated_at
                 ) VALUES
                    ({first_version_id}, {card_id}, 1, 'PUBLISHED', 2, 100, 1, 1),
                    ({second_version_id}, {card_id}, 2, 'PUBLISHED', 3, 200, 1, 1);
                 INSERT INTO rate_card_price_band (
                    id, version_id, min_total_input_tokens, created_at, updated_at
                 ) VALUES
                    (62101, {first_version_id}, 0, 1, 1),
                    (62102, {second_version_id}, 0, 1, 1);
                 INSERT INTO rate_card_price_item (
                    id, price_band_id, meter, amount_picos, pricing_quantity,
                    charge_trigger, created_at, updated_at
                 ) VALUES
                    (621001, 62101, 'token.uncached_input', 10, 1000, NULL, 1, 1),
                    (621002, 62102, 'token.uncached_input', 20, 1000, NULL, 1, 1);
                 INSERT INTO model_rate_card_binding (
                    model_id, rate_card_id, revision, created_at, updated_at
                 ) VALUES ({}, {card_id}, 7, 1, 1);
                 INSERT INTO promotion (
                    id, name, description, scope, provider_id, model_id,
                    multiplier_ppm, starts_at, ends_at, revision,
                    cancelled_at, terminated_at, created_at, updated_at
                 ) VALUES
                    (62301, 'Provider promotion', NULL, 'PROVIDER', {provider_id}, NULL,
                     900000, 100, 500, 4, NULL, NULL, 1, 1),
                    (62302, 'Model promotion', NULL, 'MODEL', NULL, {},
                     800000, 200, 400, 5, NULL, NULL, 1, 1);",
                model.id, model.id,
            ))
            .await
            .unwrap();
        let catalog = CatalogService::new(runtime, true).await;
        let cached_model = catalog.get_model_by_id(model.id).await.unwrap().unwrap();
        let target = RatingDispatchTarget {
            provider_id,
            model_id: model.id,
            model_kind: ModelKind::Chat,
            upstream_source_id: source_id,
            rate_card_binding: cached_model.rate_card_binding,
        };
        (
            database,
            catalog,
            target,
            first_version_id,
            second_version_id,
        )
    }

    #[tokio::test]
    async fn memory_catalog_freezes_binding_version_and_model_over_provider_promotion() {
        let (_database, catalog, target, first_version_id, second_version_id) =
            seeded_catalog("rating-context-memory.sqlite").await;

        let before_boundary = resolve_dispatch_rating_context(&catalog, target, 199).await;
        assert!(before_boundary.failure.is_none());
        assert_eq!(before_boundary.valid_until(), Some(200));
        assert_eq!(
            before_boundary
                .at_pricing_time(199)
                .unwrap()
                .snapshot
                .unwrap()
                .pricing_at(),
            199
        );
        assert!(before_boundary.at_pricing_time(200).is_none());
        let before_boundary = before_boundary.snapshot.unwrap();
        assert_eq!(before_boundary.state(), RatingContextState::Resolved);
        assert_eq!(before_boundary.pricing_at(), 199);
        assert_eq!(before_boundary.binding().unwrap().revision(), 7);
        assert_eq!(
            before_boundary.version().unwrap().version_id(),
            first_version_id
        );
        assert_eq!(before_boundary.promotion().unwrap().id(), 62_301);

        let at_boundary = resolve_dispatch_rating_context(&catalog, target, 200).await;
        assert!(at_boundary.failure.is_none());
        assert_eq!(at_boundary.valid_until(), Some(400));
        let at_boundary = at_boundary.snapshot.unwrap();
        assert_eq!(
            at_boundary.version().unwrap().version_id(),
            second_version_id
        );
        assert_eq!(at_boundary.promotion().unwrap().id(), 62_302);
        assert_eq!(
            before_boundary.version().unwrap().version_id(),
            first_version_id,
            "a previously frozen request must not drift across a Version boundary",
        );
        assert_eq!(
            before_boundary.promotion().unwrap().id(),
            62_301,
            "a previously frozen request must not drift across a Promotion boundary",
        );
    }

    #[tokio::test]
    async fn configuration_gaps_are_distinct_from_cache_and_snapshot_failures() {
        let (database, catalog, target, _first_version_id, second_version_id) =
            seeded_catalog("rating-context-fail-open.sqlite").await;

        let missing_binding = resolve_dispatch_rating_context(
            &catalog,
            RatingDispatchTarget {
                rate_card_binding: None,
                ..target
            },
            200,
        )
        .await;
        assert!(missing_binding.failure.is_none());
        assert_eq!(
            missing_binding.snapshot.unwrap().state(),
            RatingContextState::MissingBinding
        );

        let missing_version = resolve_dispatch_rating_context(&catalog, target, 99).await;
        assert!(missing_version.failure.is_none());
        assert_eq!(missing_version.valid_until(), Some(100));
        assert!(missing_version.at_pricing_time(100).is_none());
        let missing_version = missing_version.snapshot.unwrap();
        assert_eq!(
            missing_version.state(),
            RatingContextState::MissingEffectiveVersion
        );
        assert_eq!(missing_version.binding().unwrap().revision(), 7);

        let mut corrupt = catalog
            .get_published_rate_card_version(second_version_id)
            .await
            .unwrap()
            .unwrap()
            .as_ref()
            .clone();
        corrupt.currency_code = "INVALID".to_string();
        catalog
            .invalidate_published_rate_card_version(second_version_id)
            .await
            .unwrap();
        catalog
            .set_published_rate_card_version_for_test(second_version_id, &corrupt)
            .await;
        let bad_cache = resolve_dispatch_rating_context(&catalog, target, 250).await;
        assert_eq!(
            bad_cache.failure,
            Some(RatingContextFailureKind::InvalidRateCardSnapshot)
        );
        assert_eq!(
            bad_cache.snapshot.unwrap().state(),
            RatingContextState::ResolutionFailed
        );

        let broken_catalog = CatalogService::new(database.runtime(), true).await;
        database
            .execute_sqlite_batch("DROP TABLE rate_card_price_item;")
            .await
            .unwrap();
        let store_failure = resolve_dispatch_rating_context(&broken_catalog, target, 250).await;
        assert_eq!(
            store_failure.failure,
            Some(RatingContextFailureKind::RateCardStore)
        );
        assert_eq!(
            store_failure.snapshot.unwrap().state(),
            RatingContextState::ResolutionFailed
        );
    }

    #[test]
    fn lookup_timeout_remains_fail_open_and_reprices_to_actual_dispatch() {
        let target = RatingDispatchTarget {
            provider_id: 1,
            model_id: 2,
            model_kind: ModelKind::Chat,
            upstream_source_id: 3,
            rate_card_binding: Some(CacheModelRateCardBinding {
                rate_card_id: 4,
                revision: 5,
            }),
        };
        let timed_out = RatingContextResolution::lookup_timed_out(target, 100);
        assert_eq!(
            timed_out.failure,
            Some(RatingContextFailureKind::LookupTimeout)
        );
        let at_dispatch = timed_out.at_pricing_time(250).unwrap().snapshot.unwrap();
        assert_eq!(at_dispatch.pricing_at(), 250);
        assert_eq!(at_dispatch.state(), RatingContextState::ResolutionFailed);
        assert_eq!(at_dispatch.binding().unwrap().revision(), 5);
    }
}
