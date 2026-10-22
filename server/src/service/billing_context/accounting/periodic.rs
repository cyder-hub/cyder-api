use super::tests::boundary_fx;
use super::*;
use crate::service::rating_context::{
    FrozenValuationPriceV5, ResolvedRateCardV5, accounting::ComponentPricingV22,
};
use cyder_database::{
    TestDatabase,
    pricing_schedule::{
        PricingScheduleRepository, historical::PricingScheduleRepository as SourceSchedule,
    },
};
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
            v2::PriceSelectorV2,
            v5::{PriceBandV5, PriceItemV5, UnitPriceV5},
            v5::{
                PriceProfileV5, PricingPayloadV5, ScheduledPricingV5, TierModeV5,
                ValidatedPricingPayloadV5,
            },
        },
    },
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

fn profile(amount_picos: i64) -> PriceProfileV5 {
    PriceProfileV5 {
        tier_mode: TierModeV5::None,
        base: PriceBandV5 {
            min_basis_quantity: 0,
            items: vec![PriceItemV5 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV5::Flat { amount_picos },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: Vec::new(),
    }
}

fn frozen_resolution(
    catalog: &CatalogService,
    version: &cyder_domain::cost::pricing_schedule::v2::PricingScheduleVersionV2,
    pricing_at: i64,
) -> AccountingContextResolution {
    let currency = CurrencyCode::parse("USD").unwrap();
    let pricing = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        Some(100),
        PricingPayloadV5 {
            standard: None,
            scheduled: Some(ScheduledPricingV5 {
                default_profile: profile(20),
                alternate_profile: profile(30),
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
    let card = ResolvedRateCardV5::try_new(
        200,
        201,
        20,
        currency.clone(),
        pricing,
        Some(version),
        BillingScene::Conversation,
        pricing_at,
    )
    .unwrap();
    let components = vec![ComponentPricingV22 {
        profile: FrozenAccountingProfileV1 {
            profile_id: 30,
            profile_version_id: 31,
            model_id: identity.model_id,
            scene: identity.scene,
            accounting_mode: AccountingMode::WalletAndCost,
            rate_card_id: Some(200),
        },
        identity,
        pricing: ComponentPriceV22::Ready(FrozenValuationPriceV5 {
            rate_card: card,
            adjustment: None,
            dispatch_price_issues: vec![],
        }),
    }];
    AccountingContextResolution {
        pricing: FrozenDispatchPricingV22::try_new(
            "00000000-0000-0000-0000-000000001001".into(),
            pricing_at,
            components,
            Some(FrozenUserCreditAdmissionV22 {
                user_id: 70,
                api_key_id: 50,
                currency,
                revision: 0,
                available_amount_picos: 1000,
                verified_at: pricing_at,
            }),
            Some((pricing_at / 1000 + 1) * 1000),
            &[],
            boundary_fx(),
        )
        .unwrap(),
        lookup_deadline: Instant::now() + std::time::Duration::from_secs(5),
        credit_lease: None,
        pricing_generation: catalog.pricing_generation(),
        accounting_generation: catalog.accounting_generation(),
    }
}

fn selected_amount(snapshot: &FrozenDispatchPricingV22) -> i64 {
    let ComponentPriceV22::Ready(price) = &snapshot.rating.components()[0].pricing else {
        panic!("price must be ready")
    };
    price
        .rate_card
        .pricing()
        .selected_profile(price.schedule().map(|s| s.matched))
        .unwrap()
        .1
        .select_price_for_dispatch(PriceSelectorV2::RequestCount, None, None)
        .unwrap()
        .amount_picos
}
fn native_schedule(
    source: &PricingScheduleAggregateV1,
) -> cyder_domain::cost::pricing_schedule::v2::PricingScheduleAggregateV2 {
    use cyder_domain::cost::pricing_schedule::v2::*;
    PricingScheduleAggregateV2 {
        root: PricingScheduleRootV2 {
            id: source.root.id,
            name: source.root.name.clone(),
            description: source.root.description.clone(),
            revision: source.root.revision,
            created_at: source.root.created_at,
            updated_at: source.root.updated_at,
            archived_at: source.root.archived_at,
        },
        versions: source
            .versions
            .iter()
            .map(|v| PricingScheduleVersionV2 {
                id: v.id,
                schedule_id: v.schedule_id,
                effective_from: v.effective_from,
                schema_version: v.schema_version,
                canonical_payload: v.canonical_payload.clone(),
                payload_digest: v.payload_digest,
                created_at: v.created_at,
                cancelled_at: v.cancelled_at,
                cancellation_reason: v.cancellation_reason.clone(),
            })
            .collect(),
    }
}

#[tokio::test]
async fn schedule_publication_in_same_second_expires_frozen_dispatch_and_reprices() {
    let db = TestDatabase::new_sqlite_default("billing-schedule-boundary.sqlite").await;
    let first = payload(0, 1440);
    let initial = PricingScheduleAggregateV1 {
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
    };
    PricingScheduleRepository::insert_with_initial_version(
        &db.runtime(),
        native_schedule(&initial),
        10,
    )
    .await
    .unwrap();
    let historical_initial = initial.versions[0].clone();
    // A deliberately historical database verifies retained schedule identity/hash.
    let historical_db =
        TestDatabase::new_sqlite_facts_only27("billing-frozen-v5-source.sqlite").await;
    SourceSchedule::insert_with_initial_version(&historical_db.runtime(), initial, 10)
        .await
        .unwrap();
    let source = SourceSchedule::get(&historical_db.runtime(), 100, 100)
        .await
        .unwrap();
    let source_plan = source
        .plan_version(0, 102, 101, payload(60, 120), 100)
        .unwrap();
    SourceSchedule::commit_version(&historical_db.runtime(), 100, source_plan, 100)
        .await
        .unwrap();
    let historical_fresh = SourceSchedule::get(&historical_db.runtime(), 100, 101)
        .await
        .unwrap()
        .effective_version(101)
        .unwrap()
        .clone();
    historical_db.runtime().close_and_drain().await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    let (timeline, _) = catalog
        .get_pricing_schedule_timeline(100, 100)
        .await
        .unwrap();
    assert_eq!(
        timeline.versions[0].payload_digest,
        historical_initial.payload_digest
    );
    let current_initial = timeline.effective_version(100).unwrap().clone();
    let old = frozen_resolution(&catalog, &current_initial, 100);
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
    let refreshed = frozen_resolution(&catalog, &current_initial, 1000);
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
    assert_eq!(
        timeline.effective_version(101).unwrap().id,
        historical_fresh.id
    );
    assert_eq!(
        timeline.effective_version(101).unwrap().payload_digest,
        historical_fresh.payload_digest
    );
    let fresh = frozen_resolution(&catalog, timeline.effective_version(101).unwrap(), 101);
    let dispatch = fresh
        .at_dispatch_boundary_with_clock(&catalog, 101, || 101)
        .await
        .unwrap();
    assert_eq!(selected_amount(dispatch.snapshot.as_ref().unwrap()), 20);
    drop(dispatch);
    db.runtime().close_and_drain().await;
}
