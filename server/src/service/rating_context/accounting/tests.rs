use super::*;
use cyder_database::TestDatabase;
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::{
            ChargeTrigger,
            v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
            v4::*,
        },
    },
    model::BillingScene,
    usage::v2::UsageComponentRole,
};
use std::time::Duration;

pub(crate) fn target(mode: AccountingMode, binding: Option<i64>) -> AccountingRatingDispatchTarget {
    AccountingRatingDispatchTarget {
        identity: UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            10,
            11,
            "model",
            "native",
        )
        .unwrap(),
        profile: FrozenAccountingProfileV1 {
            profile_id: 30,
            profile_version_id: 31,
            model_id: 10,
            scene: BillingScene::Conversation,
            accounting_mode: mode,
            rate_card_id: binding,
        },
    }
}

pub(crate) async fn card(db: &TestDatabase, currency: &str, effective_from: i64) {
    let payload = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV4 {
            standard: Some(PriceProfileV4 {
                tier_mode: TierModeV4::None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV2 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV2::Flat {
                            amount_picos: 10,
                            pricing_quantity: 1,
                        },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    cyder_database::catalog_v2::rate_card_json::RateCardJsonRepository::insert_with_initial_version(
        db,
        RateCardAggregateV4 {
            root: RateCardRootV4 {
                id: 100,
                name_key: "accounting".into(),
                name: "Accounting".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse(currency).unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV4 {
                id: 101,
                rate_card_id: 100,
                effective_from,
                pricing_schema_version: 4,
                schedule_id:None,
                pricing_payload: payload.canonical().into(),
                payload_hash: payload.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        10,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn missing_binding_card_and_timeout_are_strict_only_for_wallet_policies() {
    let db = TestDatabase::new_sqlite_phase1_for_test(
        "accounting-price-failures.sqlite",
        1_800_000_000_000,
    )
    .await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    for mode in AccountingMode::ALL {
        for (binding, deadline, reason) in [
            (
                None,
                Instant::now() + Duration::from_secs(1),
                PricingUnavailableReason::MissingBinding,
            ),
            (
                Some(100),
                Instant::now() + Duration::from_secs(1),
                PricingUnavailableReason::RateCardUnavailable,
            ),
            (
                Some(100),
                Instant::now(),
                PricingUnavailableReason::LookupTimeout,
            ),
        ] {
            let result = resolve_dispatch_accounting_rating_context(
                &catalog,
                &db,
                target(mode, binding),
                None,
                100,
                deadline,
            )
            .await;
            if mode.requires_wallet() {
                assert_eq!(result.unwrap_err().kind, admission_failure(reason));
            } else {
                let component = result.unwrap().component;
                assert_eq!(
                    component.pricing,
                    FrozenComponentPricingV2::Unavailable(reason)
                );
                assert_eq!(component.wallet_fx, None);
                assert!(component.wallet_admission_ready());
            }
        }
    }
}

#[tokio::test]
async fn non_wallet_valuation_does_not_read_wallet_fx_even_when_its_store_is_unavailable() {
    let db = TestDatabase::new_sqlite_phase1_for_test("accounting-no-fx.sqlite", 1_800_000_000_000)
        .await;
    card(&db, "EUR", 20).await;
    db.execute_batch("DROP TABLE fx_rate_fact").await.unwrap();
    let catalog = CatalogService::new(db.runtime(), true).await;
    for mode in [AccountingMode::CostOnly, AccountingMode::ValuationOnly] {
        let resolved = resolve_dispatch_accounting_rating_context(
            &catalog,
            &db,
            target(mode, Some(100)),
            None,
            100,
            Instant::now() + Duration::from_secs(1),
        )
        .await
        .unwrap();
        let FrozenComponentPricingV2::Ready(price) = resolved.component.pricing else {
            panic!("price is independent of FX")
        };
        assert_eq!(price.currency().as_str(), "EUR");
        assert_eq!(resolved.component.wallet_fx, None);
    }
    let usd = CurrencyCode::parse("USD").unwrap();
    let result = resolve_dispatch_accounting_rating_context(
        &catalog,
        &db,
        target(AccountingMode::WalletOnly, Some(100)),
        Some(&usd),
        100,
        Instant::now() + Duration::from_secs(1),
    )
    .await;
    assert_eq!(
        result.unwrap_err().kind,
        BillingPreflightFailureKind::FxUnavailable
    );
}

#[tokio::test]
async fn missing_effective_price_retains_its_next_boundary_for_non_wallet_refresh() {
    let db = TestDatabase::new_sqlite_phase1_for_test(
        "accounting-future-price.sqlite",
        1_800_000_000_000,
    )
    .await;
    card(&db, "USD", 500).await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    let early = resolve_dispatch_accounting_rating_context(
        &catalog,
        &db,
        target(AccountingMode::CostOnly, Some(100)),
        None,
        100,
        Instant::now() + Duration::from_secs(1),
    )
    .await
    .unwrap();
    assert_eq!(early.valid_until, Some(500));
    assert_eq!(
        early.component.pricing,
        FrozenComponentPricingV2::Unavailable(
            PricingUnavailableReason::MissingEffectiveRateCardVersion
        )
    );
    let current = resolve_dispatch_accounting_rating_context(
        &catalog,
        &db,
        target(AccountingMode::CostOnly, Some(100)),
        None,
        500,
        Instant::now() + Duration::from_secs(1),
    )
    .await
    .unwrap();
    assert!(current.component.valuation_ready());
    let wallet = resolve_dispatch_accounting_rating_context(
        &catalog,
        &db,
        target(AccountingMode::WalletAndCost, Some(100)),
        None,
        100,
        Instant::now() + Duration::from_secs(1),
    )
    .await;
    assert_eq!(
        wallet.unwrap_err().kind,
        BillingPreflightFailureKind::MissingRateCardVersion
    );
}

#[tokio::test]
async fn invalid_component_identity_never_becomes_a_lenient_price_failure() {
    let db = TestDatabase::new_sqlite_default("accounting-invalid-profile.sqlite").await;
    let catalog = CatalogService::new(db.runtime(), true).await;
    let mut target = target(AccountingMode::CostOnly, None);
    target.profile.model_id = 999;
    let result = resolve_dispatch_accounting_rating_context(
        &catalog,
        &db,
        target,
        None,
        100,
        Instant::now() + Duration::from_secs(1),
    )
    .await;
    assert_eq!(
        result.unwrap_err().kind,
        BillingPreflightFailureKind::InvalidRateCardBinding
    );
}
