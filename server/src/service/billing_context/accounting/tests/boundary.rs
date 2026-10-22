use super::*;
use crate::service::rating_context::{
    FrozenValuationPriceV5, ResolvedRateCardV5, accounting::ComponentPricingV22,
};
use cyder_database::pricing_schedule::PricingScheduleRepository;
use cyder_domain::cost::{
    pricing_schedule::{
        BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingSchedulePayloadV1,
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
};

async fn schedule(
    db: &TestDatabase,
) -> cyder_domain::cost::pricing_schedule::v2::PricingScheduleVersionV2 {
    let payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "all".into(),
            name: "All".into(),
            day_kind: BaseDayKindV1::EveryDay,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 0,
                end_minute: 1440,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    let version = cyder_domain::cost::pricing_schedule::v2::PricingScheduleVersionV2 {
        id: 101,
        schedule_id: 100,
        effective_from: 20,
        created_at: 1,
        cancelled_at: None,
        cancellation_reason: None,
        schema_version: 1,
        canonical_payload: payload.canonical().into(),
        payload_digest: payload.digest(),
    };
    PricingScheduleRepository::insert_with_initial_version(
        db,
        cyder_domain::cost::pricing_schedule::v2::PricingScheduleAggregateV2 {
            root: cyder_domain::cost::pricing_schedule::v2::PricingScheduleRootV2 {
                id: 100,
                name: "Boundary".into(),
                description: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
                archived_at: None,
            },
            versions: vec![version.clone()],
        },
        10,
    )
    .await
    .unwrap();
    cyder_database::pricing_schedule::PricingScheduleRepository::get(db, 100, 100)
        .await
        .unwrap()
        .effective_version(100)
        .unwrap()
        .clone()
}

fn frozen(
    catalog: &CatalogService,
    version: &cyder_domain::cost::pricing_schedule::v2::PricingScheduleVersionV2,
    mode: AccountingMode,
    deadline: Instant,
) -> AccountingContextResolution {
    let price = |amount| PriceProfileV5 {
        tier_mode: TierModeV5::None,
        base: PriceBandV5 {
            min_basis_quantity: 0,
            items: vec![PriceItemV5 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV5::Flat {
                    amount_picos: amount,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    };
    let pricing = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        Some(100),
        PricingPayloadV5 {
            standard: None,
            scheduled: Some(ScheduledPricingV5 {
                default_profile: price(20),
                alternate_profile: price(30),
            }),
        },
    )
    .unwrap();
    let usd = CurrencyCode::parse("USD").unwrap();
    let card = ResolvedRateCardV5::try_new(
        200,
        201,
        20,
        usd.clone(),
        pricing,
        Some(version),
        BillingScene::Conversation,
        100,
    )
    .unwrap();
    let component = target(mode, Some(200));
    let components = vec![ComponentPricingV22 {
        identity: component.identity,
        profile: component.profile,
        pricing: ComponentPriceV22::Ready(FrozenValuationPriceV5 {
            rate_card: card,
            adjustment: None,
            dispatch_price_issues: vec![],
        }),
    }];
    let credit = mode
        .requires_wallet()
        .then(|| FrozenUserCreditAdmissionV22 {
            user_id: 4,
            api_key_id: 2,
            currency: usd,
            revision: 0,
            available_amount_picos: 100,
            verified_at: 100,
        });
    AccountingContextResolution {
        pricing: FrozenDispatchPricingV22::try_new(
            "00000000-0000-0000-0000-000000006602".into(),
            100,
            components,
            credit,
            Some(1000),
            &[],
            boundary_fx(),
        )
        .unwrap(),
        credit_lease: None,
        pricing_generation: catalog.pricing_generation(),
        accounting_generation: catalog.accounting_generation(),
        lookup_deadline: deadline,
    }
}

#[tokio::test]
async fn async_schedule_validation_cannot_freeze_across_the_final_expiry_boundary() {
    let db = TestDatabase::new_sqlite_default("accounting-final-boundary.sqlite").await;
    let version = schedule(&db).await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    for mode in AccountingMode::ALL {
        let resolution = frozen(
            &catalog,
            &version,
            mode,
            Instant::now() + Duration::from_secs(1),
        );
        let valid = resolution
            .at_dispatch_boundary_with_clock(&catalog, 100, || 100)
            .await
            .unwrap();
        assert!(valid.snapshot.is_some());
        drop(valid);
        let mut times = [100, 1000].into_iter();
        let crossed = resolution
            .at_dispatch_boundary_with_clock(&catalog, 100, || times.next().unwrap())
            .await
            .unwrap();
        assert_eq!(crossed.pricing_at, 1000);
        assert!(crossed.snapshot.is_none());
    }
}

#[tokio::test]
async fn publication_invalidates_pending_selection_without_mutating_the_frozen_graph() {
    let db = TestDatabase::new_sqlite_default("accounting-publish-generation.sqlite").await;
    let version = schedule(&db).await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    let resolution = frozen(
        &catalog,
        &version,
        AccountingMode::CostOnly,
        Instant::now() + Duration::from_secs(1),
    );
    let fingerprint = resolution.pricing.clone();
    let guard = catalog.begin_pricing_write().await;
    drop(guard);
    assert!(
        resolution
            .at_dispatch_boundary_with_clock(&catalog, 100, || 100)
            .await
            .unwrap()
            .snapshot
            .is_none()
    );
    assert_eq!(resolution.pricing.clone(), fingerprint);
    let fresh = frozen(
        &catalog,
        &version,
        AccountingMode::CostOnly,
        Instant::now() + Duration::from_secs(1),
    );
    assert!(
        fresh
            .at_dispatch_boundary_with_clock(&catalog, 100, || 100)
            .await
            .unwrap()
            .snapshot
            .is_some()
    );
}

#[tokio::test]
async fn blocked_publication_fence_has_a_bounded_policy_specific_outcome() {
    let db = TestDatabase::new_sqlite_default("accounting-fence-budget.sqlite").await;
    let version = schedule(&db).await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    let write_guard = catalog.begin_pricing_write().await;
    for mode in AccountingMode::ALL {
        // Capturing the in-progress generation forces the test to await the
        // fence instead of returning early on the generation comparison.
        let resolution = frozen(
            &catalog,
            &version,
            mode,
            Instant::now() + Duration::from_millis(20),
        );
        let outcome = resolution
            .at_dispatch_boundary_with_clock(&catalog, 100, || 100)
            .await;
        if mode.requires_wallet() {
            assert_eq!(
                outcome.err().unwrap().kind,
                BillingPreflightFailureKind::LookupTimeout
            );
        } else {
            let outcome = outcome.unwrap();
            let snapshot = outcome.snapshot.unwrap();
            assert_eq!(
                snapshot.rating.components()[0].pricing,
                ComponentPriceV22::Unavailable(PricingUnavailableReason::LookupTimeout)
            );
            assert!(outcome._publication_guard.is_none());
            assert_eq!(snapshot.credit, None);
        }
    }
    drop(write_guard);
}

#[tokio::test]
async fn expired_lookup_budget_keeps_a_valid_price_when_fence_and_trusted_cache_are_ready() {
    let db = TestDatabase::new_sqlite_default("accounting-ready-after-budget.sqlite").await;
    let version = schedule(&db).await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    catalog
        .get_pricing_schedule_timeline(100, 100)
        .await
        .unwrap();
    let resolution = frozen(&catalog, &version, AccountingMode::CostOnly, Instant::now());
    let ready = resolution
        .at_dispatch_boundary_with_clock(&catalog, 100, || 100)
        .await
        .unwrap();
    assert!(ready.snapshot.unwrap().rating.components()[0].valuation_ready());
    assert!(ready._publication_guard.is_some());
}

#[tokio::test]
async fn policy_publication_cannot_degrade_into_dispatch_with_an_old_non_wallet_policy() {
    let db = TestDatabase::new_sqlite_default("accounting-policy-budget.sqlite").await;
    let version = schedule(&db).await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    let resolution = frozen(&catalog, &version, AccountingMode::CostOnly, Instant::now());
    let writer = catalog.begin_accounting_write().await;
    let blocked = resolution
        .at_dispatch_boundary_with_clock(&catalog, 100, || 100)
        .await;
    assert_eq!(
        blocked.err().unwrap().kind,
        BillingPreflightFailureKind::LookupTimeout
    );
    drop(writer);
    let expired = resolution
        .at_dispatch_boundary_with_clock(&catalog, 100, || 100)
        .await
        .unwrap();
    assert!(
        expired.snapshot.is_none(),
        "changed policy must refresh even with no price budget"
    );
}

#[tokio::test]
async fn degraded_valuation_holds_policy_fence_until_dispatch_is_frozen() {
    let db = TestDatabase::new_sqlite_default("accounting-policy-fence.sqlite").await;
    let version = schedule(&db).await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    let price_writer = catalog.begin_pricing_write().await;
    let resolution = frozen(
        &catalog,
        &version,
        AccountingMode::ValuationOnly,
        Instant::now(),
    );
    let dispatch = resolution
        .at_dispatch_boundary_with_clock(&catalog, 100, || 100)
        .await
        .unwrap();
    assert!(dispatch.snapshot.is_some());
    assert!(dispatch._publication_guard.is_none());
    assert!(dispatch._accounting_guard.is_some());
    drop(price_writer);
    assert!(
        tokio::time::timeout(Duration::from_millis(20), catalog.begin_accounting_write())
            .await
            .is_err()
    );
    drop(dispatch);
    let writer = tokio::time::timeout(Duration::from_secs(1), catalog.begin_accounting_write())
        .await
        .unwrap();
    drop(writer);
}
