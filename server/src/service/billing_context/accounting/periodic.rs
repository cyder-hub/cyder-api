use super::*;
use cyder_database::{TestDatabase, pricing_schedule::PricingScheduleRepository};
use cyder_domain::cost::accounting::AccountingMode;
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
            v5::{FrozenRateCardAny, FrozenRateCardV3},
            v6::{ComponentRatingContextV5, FrozenValuationPrice, rate_cost_fact_v6},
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
        crate::service::rating_context::accounting::admission_failure(
            PricingUnavailableReason::MissingEffectiveRateCardVersion
        ),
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
) -> AccountingContextResolution {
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
    let rating = RatingContextV5::try_new(
        "00000000-0000-0000-0000-000000001001",
        pricing_at,
        Some(currency.clone()),
        vec![ComponentRatingContextV5 {
            profile: FrozenAccountingProfileV1 {
                profile_id: 30,
                profile_version_id: 31,
                model_id: identity.model_id,
                scene: identity.scene,
                accounting_mode: AccountingMode::WalletAndCost,
                rate_card_id: Some(200),
            },
            identity,
            pricing: FrozenComponentPricingV1::Ready(FrozenValuationPrice {
                rate_card: FrozenRateCardAny::V3(card),
                adjustment: None,
                dispatch_price_issues: vec![],
            }),
            wallet_fx: Some(FrozenFxConversionV2::identity(currency.clone())),
        }],
    )
    .unwrap();
    AccountingContextResolution {
        pricing: FrozenDispatchPricingV5::try_new(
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
        lookup_deadline: Instant::now() + std::time::Duration::from_secs(5),
        credit_lease: None,
        pricing_generation: catalog.pricing_generation(),
        accounting_generation: catalog.accounting_generation(),
    }
}

fn selected_amount(snapshot: &FrozenDispatchPricingV5) -> i64 {
    let mut component = UsageComponentObservation::new(
        snapshot.rating.components()[0].identity.clone(),
        UsageProducerProfileV2::OpenAiConversation,
    )
    .unwrap();
    component.observe_terminal();
    let mut usage = RequestUsageObservation::default();
    usage.add_component(component).unwrap();
    let usage = usage.freeze(UsageFactFinality::Final).unwrap();
    rate_cost_fact_v6(&usage, &snapshot.rating)
        .unwrap()
        .components()[0]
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
