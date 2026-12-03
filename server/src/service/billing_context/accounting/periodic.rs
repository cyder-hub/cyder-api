use super::tests::boundary_fx;
use super::*;
use crate::service::rating_context::{
    FrozenValuationPrice, ResolvedRateCard, accounting::ComponentPricing,
};
use cyder_database::{TestDatabase, pricing_schedule::PricingScheduleRepository};
use cyder_domain::cost::accounting::AccountingMode;
use cyder_domain::{
    cost::{
        pricing_schedule::{
            BaseDayKind, BaseRule, MinuteInterval, PricingScheduleAggregate,
            PricingSchedulePayload, PricingScheduleRoot, PricingScheduleVersion,
            ValidatedPricingSchedule,
        },
        rate_card::*,
    },
    model::BillingScene,
    usage::observation::{UsageComponentIdentity, UsageComponentRole},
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

fn payload(start_minute: u16, end_minute: u16) -> ValidatedPricingSchedule {
    ValidatedPricingSchedule::try_new(PricingSchedulePayload {
        timezone: "UTC".into(),
        rules: vec![BaseRule {
            rule_key: "all".into(),
            name: "All".into(),
            day_kind: BaseDayKind::EveryDay,
            intervals: vec![MinuteInterval {
                start_minute,
                end_minute,
            }],
        }],
        include_dates: Vec::new(),
        exclude_dates: Vec::new(),
    })
    .unwrap()
}

fn profile(amount_picos: i64) -> PriceProfile {
    PriceProfile {
        tier_mode: TierMode::None,
        base: PriceBand {
            min_basis_quantity: 0,
            items: vec![PriceItem {
                selector: PriceSelector::RequestCount,
                unit_price: UnitPrice::Flat { amount_picos },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: Vec::new(),
    }
}

#[tokio::test]
async fn diagnostic_effective_card_with_missing_schedule_is_unavailable() {
    use super::tests::{dispatch, seed_fx};
    use crate::service::bootstrap::TestAppStateBuilder;
    use cyder_domain::cost::rating::DiagnosticCostParticipation;
    use std::{sync::Arc, time::Duration};

    let db = TestDatabase::new_sqlite_default("diagnostic-unavailable-calendar.sqlite").await;
    let fx_at = chrono::Utc::now().timestamp_millis();
    let pricing_at = fx_at + 10;
    let calendar_at = pricing_at + 400;
    let calendar = payload(0, 1440);
    let rate = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(100),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
                default_profile: profile(20),
                alternate_profile: profile(30),
            }),
        },
    )
    .unwrap();
    // Project an inconsistent selection in this owned fixture, keeping ordinary schema constraints enabled.
    db.execute_transactional_fixture_batch(format!("INSERT INTO pricing_schedule(id,name,revision,created_at,updated_at) VALUES(100,'Future calendar',0,1,1);
        INSERT INTO pricing_schedule_version(id,schedule_id,effective_from,schedule_payload,created_at) VALUES(101,100,{calendar_at},'{}',1);
        INSERT INTO rate_card(id,name_key,name,billing_scene,currency_code,revision,created_at,updated_at) VALUES(200,'scheduled diagnostic','Scheduled diagnostic','CONVERSATION','USD',0,1,1);
        INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_payload,schedule_id,created_at) VALUES(201,200,20,'{}',100,1);", calendar.canonical(), rate.canonical())).await.unwrap();
    seed_fx(&db, fx_at).await;
    let state = TestAppStateBuilder::new(db)
        .fx_clock(Arc::new(move || pricing_at))
        .build()
        .await;
    let request = AccountingDispatchTarget {
        subject: AccountingSubject::Diagnostic,
        ..dispatch(AccountingMode::WalletAndCost, Some(200))
    };
    let resolution = resolve_dispatch_accounting_context(
        &state,
        request,
        Instant::now() + Duration::from_secs(2),
    )
    .await
    .unwrap();
    let owner = resolution.snapshot().request.primary();
    assert!(owner.includes_cost());
    assert_eq!(
        owner.diagnostic_participation(),
        Some(DiagnosticCostParticipation::PriceUnavailable(
            PricingUnavailableReason::MissingEffectiveScheduleVersion
        ))
    );
    assert_eq!(resolution.snapshot().valid_until, Some(calendar_at));
    assert!(state.evidence_writer().close_and_drain().await.completed);
}

fn frozen_resolution(
    catalog: &CatalogService,
    version: &cyder_domain::cost::pricing_schedule::PricingScheduleVersion,
    pricing_at: i64,
) -> AccountingContextResolution {
    let currency = CurrencyCode::parse("USD").unwrap();
    let pricing = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(100),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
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
    let card = ResolvedRateCard::try_new(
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
    let components = vec![ComponentPricing {
        profile: FrozenAccountingProfile {
            profile_id: 30,
            profile_version_id: 31,
            model_id: identity.model_id,
            scene: identity.scene,
            accounting_mode: AccountingMode::WalletAndCost,
            rate_card_id: Some(200),
        },
        identity,
        diagnostic: false,
        pricing: ComponentPrice::Ready(FrozenValuationPrice {
            rate_card: card,
            adjustment: None,
            dispatch_price_issues: vec![],
        }),
    }];
    AccountingContextResolution {
        pricing: FrozenDispatchPricing::try_new(
            "00000000-0000-0000-0000-000000001001".into(),
            pricing_at,
            components,
            Some(FrozenUserCreditAdmission {
                user_id: 70,
                api_key_id: 50,
                currency,
            }),
            Some((pricing_at / 1000 + 1) * 1000),
            &[],
            boundary_fx(),
        )
        .unwrap(),
        lookup_deadline: Instant::now() + std::time::Duration::from_secs(5),
        pricing_generation: catalog.pricing_generation(),
        accounting_generation: catalog.accounting_generation(),
    }
}

fn selected_amount(snapshot: &FrozenDispatchPricing) -> i64 {
    let ComponentPrice::Ready(price) = &snapshot.rating.components()[0].pricing else {
        panic!("price must be ready")
    };
    price
        .rate_card
        .pricing()
        .selected_profile(price.schedule().map(|s| s.matched))
        .unwrap()
        .1
        .select_price_for_dispatch(PriceSelector::RequestCount, None, None)
        .unwrap()
        .amount_picos
}
#[tokio::test]
async fn schedule_publication_in_same_second_expires_frozen_dispatch_and_reprices() {
    let db = TestDatabase::new_sqlite_default("billing-schedule-boundary.sqlite").await;
    let first = payload(0, 1440);
    let initial = PricingScheduleAggregate {
        root: PricingScheduleRoot {
            id: 100,
            name: "Dispatch".into(),
            description: None,
            revision: 0,
            created_at: 1,
            updated_at: 1,
            archived_at: None,
        },
        versions: vec![PricingScheduleVersion {
            id: 101,
            schedule_id: 100,
            effective_from: 20,
            created_at: 1,
            cancelled_at: None,
            cancellation_reason: None,
            canonical_payload: first.canonical().into(),
        }],
    };
    PricingScheduleRepository::insert_with_initial_version(&db.runtime(), initial.clone(), 10)
        .await
        .unwrap();
    let catalog = CatalogService::new(db.runtime(), true).await;
    let (timeline, _) = catalog
        .get_pricing_schedule_timeline(100, 100)
        .await
        .unwrap();
    assert_eq!(timeline.versions[0], initial.versions[0]);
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
    let selected_version = timeline.effective_version(101).unwrap();
    assert_eq!(selected_version.id, 102);
    assert_eq!(
        selected_version.validated_payload().unwrap(),
        payload(60, 120)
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
