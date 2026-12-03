use super::tests::{account, dispatch, seed_fx};
use super::*;
use crate::service::{
    bootstrap::TestAppStateBuilder,
    rating_context::accounting::tests::{card, target},
};
use cyder_database::{TestDatabase, fx_rate::FxRateRepository as Fx};
use cyder_domain::{
    cost::{accounting::AccountingMode, rate_card::*, rating::request::rate_request},
    fx::{FxFactCandidate, FxRatio},
    model::BillingScene,
    usage::{observation::*, owners::normalize_request_usage},
};
use std::{sync::Arc, time::Duration};

#[tokio::test]
async fn all_modes_require_one_eligible_fx_even_for_same_currency_or_missing_optional_price() {
    const AT: i64 = 1_900_000_000_000;
    let db = TestDatabase::new_sqlite_default("dispatch-ineligible-fx.sqlite").await;
    card(&db, "USD", 20).await;
    let _ = account(&db, "OPEN", 100).await;
    let latest = seed_fx(&db, AT + 1).await;
    assert_eq!(latest.effective_at(), AT + 1);
    assert_eq!(
        Fx::effective_at(&db, AT)
            .await
            .unwrap()
            .unwrap()
            .candidate(),
        &FxFactCandidate::preset()
    );
    let state = TestAppStateBuilder::new(db.clone())
        .fx_clock(Arc::new(|| AT))
        .build()
        .await;
    for mode in AccountingMode::ALL {
        let failure = resolve_dispatch_accounting_context(
            &state,
            dispatch(mode, Some(100)),
            Instant::now() + Duration::from_secs(3),
        )
        .await
        .err()
        .expect("a rolled-back clock must reject even with an older effective preset");
        assert_eq!(failure.kind, BillingPreflightFailureKind::FxIntegrity);
        if !mode.requires_wallet() {
            assert_eq!(
                resolve_dispatch_accounting_context(
                    &state,
                    dispatch(mode, None),
                    Instant::now() + Duration::from_secs(3)
                )
                .await
                .err()
                .unwrap()
                .kind,
                BillingPreflightFailureKind::FxIntegrity
            );
        }
    }
    assert!(state.evidence_writer().close_and_drain().await.completed);
}

async fn tool_card(db: &TestDatabase) {
    let key = UsageQuantityKey {
        modality: UsageModality::Image,
        ..TOKEN_OUTPUT_STANDARD
    };
    let payload = ValidatedPricingPayload::try_new(
        BillingScene::HostedImageTool,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: vec![PriceItem {
                        selector: PriceSelector::Usage { key },
                        unit_price: UnitPrice::Flat {
                            amount_picos: 7_000_000,
                        },
                        charge_trigger: None,
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    cyder_database::catalog::rate_card::RateCardPricingRepository::insert_with_initial_version(
        db,
        RateCardAggregate {
            root: RateCardRoot {
                id: 200,
                name_key: "tool".into(),
                name: "Tool".into(),
                description: None,
                scene: BillingScene::HostedImageTool,
                currency_code: CurrencyCode::parse("CNY").unwrap(),
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersion {
                id: 201,
                rate_card_id: 200,
                effective_from: 20,
                pricing_payload: payload.canonical().into(),
                schedule_id: None,
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        20,
    )
    .await
    .unwrap();
}
fn rate(snapshot: &FrozenDispatchPricing) -> cyder_domain::cost::rating::request::RatedRequest {
    let mut request = RequestUsageObservation::default();
    for component in snapshot.rating.components() {
        let tool = component.identity.role == UsageComponentRole::HostedImageTool;
        let mut c = UsageComponentObservation::new(
            component.identity.clone(),
            if tool {
                UsageProducerProfile::HostedImageTool
            } else {
                UsageProducerProfile::OpenAiConversation
            },
        )
        .unwrap();
        if tool {
            c.observe_execution();
        }
        c.observe_quantity(
            if tool {
                UsageQuantityKey {
                    modality: UsageModality::Image,
                    ..TOKEN_OUTPUT_STANDARD
                }
            } else {
                TOKEN_INPUT_STANDARD
            },
            if tool { 1 } else { 0 },
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
        c.observe_terminal();
        request.add_component(c).unwrap();
    }
    rate_request(
        normalize_request_usage(&request.freeze(UsageFactFinality::Final).unwrap()).unwrap(),
        Some(&snapshot.request),
    )
    .unwrap()
}
#[tokio::test]
async fn primary_tool_wallet_and_usd_reuse_the_committed_fact_across_publication_and_price_reload()
{
    let db = TestDatabase::new_sqlite_default("dispatch-one-fx.sqlite").await;
    card(&db, "USD", 20).await;
    tool_card(&db).await;
    account(&db, "OPEN", 100).await;
    let first = seed_fx(&db, chrono::Utc::now().timestamp_millis()).await;
    let state = TestAppStateBuilder::new(db.clone())
        .fx_clock(Arc::new(|| 1_900_000_000_000))
        .build()
        .await;
    let mut request = dispatch(AccountingMode::WalletAndCost, Some(100));
    let mut tool = target(AccountingMode::WalletAndCost, Some(200));
    tool.identity = UsageComponentIdentity::new(
        2,
        UsageComponentRole::HostedImageTool,
        BillingScene::HostedImageTool,
        1,
        20,
        21,
        "tool",
        "native-tool",
    )
    .unwrap();
    tool.profile.model_id = 20;
    tool.profile.scene = BillingScene::HostedImageTool;
    tool.profile.profile_id = 40;
    tool.profile.profile_version_id = 41;
    request.components.push(tool);
    let old = resolve_dispatch_accounting_context(
        &state,
        request.clone(),
        Instant::now() + Duration::from_secs(3),
    )
    .await
    .unwrap();
    let frozen = old.snapshot().clone();
    let rated = rate(&frozen);
    assert_eq!(rated.primary.money.amount_picos.get(), 10);
    assert_eq!(rated.tools[0].owner.money.amount_picos.get(), 7);
    assert_eq!(rated.cost_debit_picos, Some(-11));
    assert_eq!(
        rated.primary.money.usd_amount_picos.get()
            + rated.tools[0].owner.money.usd_amount_picos.get(),
        11
    );
    assert_eq!(rated.fx.len(), 1);
    assert_eq!(rated.fx[0].fx_rate_fact_id.get(), first.id());
    assert_eq!(
        rated.fx[0].uses,
        vec![cyder_domain::request_evidence::facts::FxOwnerUse {
            tool_ordinal: Some(0),
            usage: cyder_domain::request_evidence::facts::FxUse::PricingToUsd,
        }]
    );
    let control = Fx::control(&db).await.unwrap();
    let new = state
        .fx_rate()
        .manual(
            control.pair(),
            FxFactCandidate::manual(FxRatio::try_new(21, 1).unwrap(), None).unwrap(),
        )
        .await
        .unwrap()
        .state
        .current()
        .unwrap()
        .clone();
    assert_ne!(new.id(), first.id());
    assert_eq!(rate(&frozen), rated);
    let at = frozen.rating.pricing_at();
    let boundary = old
        .at_dispatch_boundary_with_clock(&state.catalog(), at, || at)
        .await
        .unwrap();
    assert_eq!(boundary.snapshot.as_ref().unwrap().fx_fact, first);
    drop(boundary);

    let refreshed = resolve_dispatch_accounting_context_with_fx(
        &state,
        request.clone(),
        Instant::now() + Duration::from_secs(3),
        Some(old.frozen_fx()),
    )
    .await
    .unwrap();
    assert_eq!(refreshed.snapshot().fx_fact, first);
    assert_eq!(rate(refreshed.snapshot()), rated);

    let next = resolve_dispatch_accounting_context(
        &state,
        request,
        Instant::now() + Duration::from_secs(3),
    )
    .await
    .unwrap();
    assert_eq!(next.snapshot().fx_fact, new);
    assert_ne!(
        rate(next.snapshot()).tools[0].owner.money.usd_amount_picos,
        rated.tools[0].owner.money.usd_amount_picos
    );

    assert!(state.evidence_writer().close_and_drain().await.completed);
}

#[test]
fn dispatch_snapshot_has_bounded_stack_size() {
    assert!(
        std::mem::size_of::<FrozenDispatchPricing>() <= 1024,
        "native price payloads must not inflate every asynchronous dispatch frame"
    );
    assert!(std::mem::size_of::<AccountingContextResolution>() <= 2048);
}
