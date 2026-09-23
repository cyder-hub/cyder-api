use std::time::Duration;

use serde::Serialize;

use crate::service::{
    app_state::AppState,
    cache::types::CacheModelRateCardBinding,
    catalog::CatalogService,
    rating_context::{
        RatingContextFailureKind, RatingDispatchTarget, resolve_dispatch_rating_context,
    },
    runtime::credit::{CreditAdmissionError, CreditRuntimeLease, CreditRuntimeSnapshot},
};
use cyder_database::{
    credit_account::CreditAccountRepository, credit_replenishment::CreditReplenishmentRepository,
};
use cyder_domain::{
    cost::{
        preflight::{FrozenCreditAdmissionV2, FrozenDispatchPricingV4, KnownDispatchPriceFactV3},
        rate_card::CurrencyCode,
        rating::v5::{FrozenRateCardAny, RatingContextV4},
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
    ScheduleUnavailable,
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
            Self::ScheduleUnavailable => "schedule_unavailable",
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
    pricing: FrozenDispatchPricingV4,
    billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
    credit_lease: Option<CreditRuntimeLease>,
    pricing_generation: u64,
}

pub(crate) struct BillingDispatchResolution {
    pub(crate) pricing_at: i64,
    pub(crate) snapshot: Option<FrozenDispatchPricingV4>,
    pub(crate) billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
    _publication_guard: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
}

impl BillingContextResolution {
    pub(crate) fn snapshot(&self) -> &FrozenDispatchPricingV4 {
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
        catalog: &CatalogService,
        pricing_at: i64,
    ) -> Result<BillingDispatchResolution, BillingPreflightFailure> {
        self.at_dispatch_boundary_with_clock(catalog, pricing_at, || {
            chrono::Utc::now().timestamp_millis().max(0)
        })
        .await
    }

    async fn at_dispatch_boundary_with_clock(
        &self,
        catalog: &CatalogService,
        pricing_at: i64,
        mut clock: impl FnMut() -> i64,
    ) -> Result<BillingDispatchResolution, BillingPreflightFailure> {
        let expired = |pricing_at| BillingDispatchResolution {
            pricing_at,
            snapshot: None,
            billing_profiles: self.billing_profiles.clone(),
            _publication_guard: None,
        };
        if self.pricing.requires_refresh(pricing_at)
            || catalog.pricing_generation() != self.pricing_generation
        {
            return Ok(expired(pricing_at));
        }
        let selections = self
            .pricing
            .rating
            .components()
            .iter()
            .filter_map(|component| match &component.billing {
                cyder_domain::cost::rating::v5::ComponentBillingContextV4::Metered {
                    rate_card: Some(FrozenRateCardAny::V3(card)),
                    ..
                } => card.schedule().cloned(),
                _ => None,
            })
            .collect::<Vec<_>>();
        let publication_guard = catalog.lock_pricing_dispatch().await;
        let pricing_at = clock();
        if self.pricing.requires_refresh(pricing_at)
            || catalog.pricing_generation() != self.pricing_generation
        {
            return Ok(expired(pricing_at));
        }
        for selection in &selections {
            let (timeline, _) = catalog
                .get_pricing_schedule_timeline(selection.schedule_id, pricing_at)
                .await
                .map_err(|_| {
                    BillingPreflightFailure::new(BillingPreflightFailureKind::ScheduleUnavailable)
                })?;
            let Ok(version) = timeline.effective_version(pricing_at) else {
                return Ok(expired(clock()));
            };
            if version.id != selection.version_id
                || version.payload_digest.to_hex() != selection.digest
            {
                return Ok(expired(clock()));
            }
            let preview = version.preview_at(pricing_at).map_err(|_| {
                BillingPreflightFailure::new(BillingPreflightFailureKind::ScheduleUnavailable)
            })?;
            if preview.matched != selection.matched || preview.reason != selection.reason {
                return Ok(expired(clock()));
            }
        }
        // Schedule cache reads can wait across a pricing boundary too. There
        // must be no further await between this check and freezing dispatch.
        let pricing_at = clock();
        if self.pricing.requires_refresh(pricing_at) {
            return Ok(expired(pricing_at));
        }
        Ok(BillingDispatchResolution {
            pricing_at,
            snapshot: Some(self.pricing.clone()),
            billing_profiles: self.billing_profiles.clone(),
            _publication_guard: Some(publication_guard),
        })
    }
}

pub(crate) async fn resolve_dispatch_billing_context(
    app_state: &AppState,
    target: BillingDispatchTarget,
    pricing_at: i64,
) -> Result<BillingContextResolution, BillingPreflightFailure> {
    let pricing_generation = app_state.catalog().pricing_generation();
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
    let rating = RatingContextV4::try_new(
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
    let pricing = match FrozenDispatchPricingV4::try_new(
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
        pricing_generation,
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
        RatingContextFailureKind::ScheduleUnavailable
        | RatingContextFailureKind::MissingEffectiveScheduleVersion => {
            BillingPreflightFailureKind::ScheduleUnavailable
        }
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
    use cyder_database::{TestDatabase, pricing_schedule::PricingScheduleRepository};
    use cyder_domain::{
        cost::{
            pricing_schedule::{
                BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingScheduleAggregateV1,
                PricingSchedulePayloadV1, PricingScheduleRootV1, PricingScheduleVersionV1,
                ValidatedPricingScheduleV1,
            },
            rate_card::{
                ChargeTrigger,
                v2::{PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, UnitPriceV2},
                v3::{PricingPayloadV3, ScheduledPricingV3, ValidatedPricingPayloadV3},
            },
            rating::{
                v4::FrozenFxConversionV2,
                v5::{
                    ComponentBillingContextV4, ComponentRatingContextV4, FrozenRateCardAny,
                    FrozenRateCardV3, rate_cost_fact_v5,
                },
            },
        },
        enums::CreditAccountStatus,
        model::BillingScene,
        usage::v2::{
            RequestUsageObservation, UsageComponentIdentity, UsageComponentObservation,
            UsageComponentRole, UsageFactFinality, UsageProducerProfileV2,
        },
    };

    #[test]
    fn missing_effective_version_becomes_a_rate_card_preflight_rejection() {
        assert_eq!(
            map_rating_failure(RatingContextFailureKind::MissingEffectiveRateCardVersion),
            BillingPreflightFailureKind::MissingRateCardVersion
        );
    }

    fn payload(start_minute: u16, end_minute: u16) -> ValidatedPricingScheduleV1 {
        ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
            timezone: "UTC".into(),
            rules: vec![BaseRuleV1 {
                rule_key: "all".into(),
                name: "All".into(),
                day_kind: BaseDayKindV1::EveryDay,
                intervals: vec![MinuteIntervalV1 {
                    start_minute,
                    end_minute,
                }],
            }],
            include_dates: Vec::new(),
            exclude_dates: Vec::new(),
        })
        .unwrap()
    }

    fn profile(amount_picos: i64) -> PriceProfileV2 {
        PriceProfileV2 {
            tier_basis: None,
            base: PriceBandV2 {
                min_basis_quantity: 0,
                items: vec![PriceItemV2 {
                    selector: PriceSelectorV2::RequestCount,
                    unit_price: UnitPriceV2::Flat {
                        amount_picos,
                        pricing_quantity: 1,
                    },
                    charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                }],
            },
            tiers: Vec::new(),
        }
    }

    fn frozen_resolution(
        catalog: &CatalogService,
        version: &PricingScheduleVersionV1,
        pricing_at: i64,
    ) -> BillingContextResolution {
        let currency = CurrencyCode::parse("USD").unwrap();
        let pricing = ValidatedPricingPayloadV3::try_new(
            BillingScene::Conversation,
            PricingPayloadV3 {
                standard: None,
                scheduled: Some(ScheduledPricingV3 {
                    default_profile: profile(20),
                    alternate_profile: profile(30),
                    schedule_id: 100,
                }),
            },
        )
        .unwrap();
        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            10,
            11,
            "model",
            "upstream",
        )
        .unwrap();
        let card = FrozenRateCardV3::try_new(
            200,
            201,
            1,
            20,
            currency.clone(),
            pricing,
            Some(version),
            BillingScene::Conversation,
            pricing_at,
        )
        .unwrap();
        let rating = RatingContextV4::try_new(
            "00000000-0000-0000-0000-000000001001",
            pricing_at,
            currency.clone(),
            vec![ComponentRatingContextV4 {
                identity,
                billing: ComponentBillingContextV4::Metered {
                    rate_card: Some(FrozenRateCardAny::V3(card)),
                    adjustment: None,
                },
                fx: Some(FrozenFxConversionV2::identity(currency.clone())),
            }],
        )
        .unwrap();
        BillingContextResolution {
            pricing: FrozenDispatchPricingV4::try_new(
                rating,
                Some(FrozenCreditAdmissionV2 {
                    account_id: 70,
                    api_key_id: 50,
                    currency,
                    status: CreditAccountStatus::Open,
                    revision: 0,
                    available_amount_picos: 1000,
                    verified_at: pricing_at,
                }),
                Some((pricing_at / 1000 + 1) * 1000),
                &[],
            )
            .unwrap(),
            billing_profiles: Vec::new(),
            credit_lease: None,
            pricing_generation: catalog.pricing_generation(),
        }
    }

    fn selected_amount(snapshot: &FrozenDispatchPricingV4) -> i64 {
        let mut component = UsageComponentObservation::new(
            snapshot.rating.components()[0].identity.clone(),
            UsageProducerProfileV2::OpenAiConversation,
        )
        .unwrap();
        component.observe_terminal();
        let mut usage = RequestUsageObservation::default();
        usage.add_component(component).unwrap();
        let usage = usage.freeze(UsageFactFinality::Final).unwrap();
        rate_cost_fact_v5(&usage, &snapshot.rating)
            .unwrap()
            .components()[0]
            .cost
            .adjusted_amount_picos
            .unwrap()
    }

    #[tokio::test]
    async fn schedule_publication_in_same_second_expires_frozen_dispatch_and_reprices() {
        let db = TestDatabase::new_sqlite_default("billing-schedule-boundary.sqlite").await;
        let first = payload(0, 1440);
        PricingScheduleRepository::insert_with_initial_version(
            &db.runtime(),
            PricingScheduleAggregateV1 {
                root: PricingScheduleRootV1 {
                    id: 100,
                    name_key: "dispatch".into(),
                    name: "Dispatch".into(),
                    description: None,
                    current_version_id: Some(101),
                    revision: 0,
                    created_at: 1,
                    updated_at: 1,
                    archived_at: None,
                },
                versions: vec![PricingScheduleVersionV1 {
                    id: 101,
                    schedule_id: 100,
                    version_no: 1,
                    effective_from: 20,
                    created_at: 1,
                    cancelled_at: None,
                    cancellation_reason: None,
                    schema_version: 1,
                    canonical_payload: first.canonical().into(),
                    payload_digest: first.digest(),
                }],
            },
            10,
        )
        .await
        .unwrap();
        let catalog = CatalogService::new(db.runtime(), true).await;
        let (timeline, _) = catalog
            .get_pricing_schedule_timeline(100, 100)
            .await
            .unwrap();
        let old = frozen_resolution(&catalog, &timeline.versions[0], 100);
        let dispatch = old
            .at_dispatch_boundary_with_clock(&catalog, 100, || 100)
            .await
            .unwrap();
        assert_eq!(selected_amount(dispatch.snapshot.as_ref().unwrap()), 30);
        drop(dispatch);
        // Advancing while waiting for the publication gate must expire the
        // selection even though the caller supplied a still-valid instant.
        let delayed_gate = old
            .at_dispatch_boundary_with_clock(&catalog, 100, || 1000)
            .await
            .unwrap();
        assert_eq!(delayed_gate.pricing_at, 1000);
        assert!(delayed_gate.snapshot.is_none());
        // The gate check passes, then schedule validation crosses valid_until.
        let mut times = [100, 1000].into_iter();
        let delayed_cache = old
            .at_dispatch_boundary_with_clock(&catalog, 100, || times.next().unwrap())
            .await
            .unwrap();
        assert_eq!(delayed_cache.pricing_at, 1000);
        assert!(delayed_cache.snapshot.is_none());
        assert!(old.snapshot().requires_refresh(delayed_cache.pricing_at));
        let refreshed = frozen_resolution(&catalog, &timeline.versions[0], 1000);
        let refreshed_dispatch = refreshed
            .at_dispatch_boundary_with_clock(&catalog, 1000, || 1001)
            .await
            .unwrap();
        assert_eq!(refreshed_dispatch.pricing_at, 1001);
        assert_eq!(
            selected_amount(refreshed_dispatch.snapshot.as_ref().unwrap()),
            30
        );
        drop(refreshed_dispatch);
        assert!(
            old.at_dispatch_boundary_with_clock(&catalog, 1000, || 1000)
                .await
                .unwrap()
                .snapshot
                .is_none()
        );

        let fence = catalog.begin_pricing_schedule_mutation(100).await;
        let aggregate = PricingScheduleRepository::get(&db.runtime(), 100, 100)
            .await
            .unwrap();
        let plan = aggregate
            .plan_version(0, 102, 101, payload(60, 120), 100)
            .unwrap();
        PricingScheduleRepository::commit_version(&db.runtime(), 100, plan, 100)
            .await
            .unwrap();
        catalog
            .finish_pricing_schedule_mutation_committed(fence, 101)
            .await
            .unwrap();
        assert!(
            old.at_dispatch_boundary_with_clock(&catalog, 101, || 101)
                .await
                .unwrap()
                .snapshot
                .is_none()
        );
        let (timeline, _) = catalog
            .get_pricing_schedule_timeline(100, 101)
            .await
            .unwrap();
        let fresh = frozen_resolution(&catalog, timeline.effective_version(101).unwrap(), 101);
        let dispatch = fresh
            .at_dispatch_boundary_with_clock(&catalog, 101, || 101)
            .await
            .unwrap();
        assert_eq!(selected_amount(dispatch.snapshot.as_ref().unwrap()), 20);
        drop(dispatch);
        db.runtime().close_and_drain().await;
    }
}
