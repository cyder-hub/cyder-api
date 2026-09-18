use std::sync::Arc;

use chrono::NaiveDate;
use uuid::Uuid;

use super::*;
use {
    crate::service::app_state::create_test_app_state,
    cyder_database::{
        TestDatabase,
        credit_account::{CreateCreditAccountInput, CreditAccountRepository},
        fx_rate::FxManualObservationInput,
        model::{ModelVersionedRepository, ModelVersionedWriter},
        rate_card::RateCardV1Writer,
    },
    cyder_domain::enums::ModelKind,
    cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity,
            ChannelType, FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
        },
        cost::rate_card::{
            CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1,
            RateCardRootV1, RateCardVersionPlanV1, RateCardVersionV1, ValidatedPricingPayloadV1,
        },
        credit::AccountCurrency,
        fx::{FxRatePair, FxRatio},
        usage::UsageMeter,
    },
};

#[derive(Clone, Copy)]
struct SeedOptions {
    billing_mode: BillingMode,
    binding: bool,
    version: bool,
    rate_currency: &'static str,
    fx_pair: Option<(&'static str, &'static str)>,
    account: Option<(&'static str, i64)>,
}

async fn seeded_app(
    name: &str,
    options: SeedOptions,
) -> (Arc<AppState>, BillingDispatchTarget, i64) {
    let database = TestDatabase::new_sqlite_default(name).await;
    let runtime = database.runtime();
    database.seed_terminal_evidence_identity_fixture().await;
    let provider_id = 201;
    let model_id = 301;
    let card_id = 72_001;
    if options.binding || options.version {
        RateCardV1Writer::create_root(
            &runtime,
            RateCardRootV1 {
                id: card_id,
                name_key: "billing preflight".into(),
                name: "Billing preflight".into(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: CurrencyCode::parse(options.rate_currency).unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
        )
        .await
        .unwrap();
        if options.version {
            let pricing = ValidatedPricingPayloadV1::try_new(
                ModelKind::Chat,
                PricingPayloadV1 {
                    standard: Some(PriceProfileV1 {
                        base: PriceBandV1 {
                            min_total_input_tokens: 0,
                            items: vec![PriceItemV1 {
                                meter: UsageMeter::TokenUncachedInput,
                                amount_picos: 0,
                                pricing_quantity: 1_000,
                                charge_trigger: None,
                            }],
                        },
                        tiers: Vec::new(),
                    }),
                    scheduled: None,
                },
            )
            .unwrap();
            RateCardV1Writer::create_version(
                &runtime,
                card_id,
                RateCardVersionPlanV1::Create {
                    expected_revision: 0,
                    new_revision: 1,
                    version: RateCardVersionV1 {
                        id: 72_101,
                        rate_card_id: card_id,
                        version_no: 1,
                        effective_from: 100,
                        pricing_schema_version: 1,
                        pricing_payload: pricing.canonical().into(),
                        payload_hash: pricing.digest(),
                        cancelled_at: None,
                        cancellation_reason: None,
                        created_at: 100,
                    },
                },
            )
            .await
            .unwrap();
        }
    }
    let model = ModelVersionedRepository::get(&runtime, model_id)
        .await
        .unwrap();
    let governance = model
        .plan_governance_update(
            model.root.revision,
            options.billing_mode,
            options.binding.then_some(card_id),
        )
        .unwrap();
    ModelVersionedWriter::commit_governance(
        &runtime,
        model_id,
        governance,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let current_model = ModelVersionedRepository::get(&runtime, model_id)
        .await
        .unwrap();
    let model_revision = current_model.root.revision;
    let api_key_id = 101;
    if let Some((currency, available)) = options.account {
        assert!(
            available >= 0,
            "terminal CreditAccount balances cannot be negative"
        );
        let account_id = 73_101;
        CreditAccountRepository::create(
            &runtime,
            CreateCreditAccountInput {
                account_id,
                api_key_id,
                currency: match currency {
                    "CNY" => AccountCurrency::Cny,
                    "USD" => AccountCurrency::Usd,
                    _ => panic!("unsupported test account currency"),
                },
                opening_amount_picos: available,
                created_at: 1,
            },
        )
        .await
        .unwrap();
    }
    if let Some((base, quote)) = options.fx_pair {
        let input = FxManualObservationInput::try_new(
            Uuid::from_u128(0x00000000000040008000000000000002),
            FxRatePair::try_new(
                CurrencyCode::parse(base).unwrap(),
                CurrencyCode::parse(quote).unwrap(),
            )
            .unwrap(),
            FxRatio::try_new(7, 1).unwrap(),
            "billing preflight fixture",
            100,
            NaiveDate::from_ymd_opt(2026, 8, 26).unwrap(),
        )
        .unwrap();
        FxRateRepository::append_manual(&runtime, input)
            .await
            .unwrap();
    }
    let app_state = create_test_app_state(database).await;
    if options.account.is_some_and(|(_, available)| available > 0) {
        let lease = app_state
            .credit_runtime()
            .admit(73_101)
            .await
            .expect("positive-balance fixture should warm the credit runtime");
        lease.release().await;
    }
    let target = BillingDispatchTarget {
        api_key_id,
        billing_mode: options.billing_mode,
        rating: RatingDispatchTarget {
            channel_api: FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
                provider_id,
                provider_version_id: 202,
                model_id,
                model_version_id: current_model.current.id,
                api: ChannelApiIdentity {
                    channel_type: ChannelType::Openai,
                    api_id: ChannelApiId::ChatCompletions,
                },
                request_contract: ApiRequestContractId::ChatCompletions,
                rules_version: CHANNEL_RULES_VERSION,
            })
            .expect("billing fixture channel identity should be valid"),
            model_kind: ModelKind::Chat,
            rate_card_binding: options.binding.then_some(CacheModelRateCardBinding {
                rate_card_id: card_id,
                revision: model_revision,
            }),
        },
    };
    (app_state, target, 73_101)
}

#[test]
fn readiness_uses_model_mode_and_free_ignores_binding() {
    let binding = Some(CacheModelRateCardBinding {
        rate_card_id: 1,
        revision: 2,
    });
    assert_eq!(
        project_model_billing_readiness(BillingMode::Free, None),
        ModelBillingReadiness::Free
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Free, binding),
        ModelBillingReadiness::Free
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Metered, None),
        ModelBillingReadiness::MissingRateCardBinding
    );
    assert_eq!(
        project_model_billing_readiness(BillingMode::Metered, binding),
        ModelBillingReadiness::MeteredReady
    );
}

#[test]
fn controlled_failure_registry_is_stable_and_unique() {
    let all = [
        BillingPreflightFailureKind::MissingRateCardBinding,
        BillingPreflightFailureKind::MissingRateCardVersion,
        BillingPreflightFailureKind::InvalidRateCardBinding,
        BillingPreflightFailureKind::RateCardUnavailable,
        BillingPreflightFailureKind::InvalidRateCardSnapshot,
        BillingPreflightFailureKind::ModelKindMismatch,
        BillingPreflightFailureKind::PricingAdjustmentUnavailable,
        BillingPreflightFailureKind::InvalidRatingContext,
        BillingPreflightFailureKind::GlobalFxMissing,
        BillingPreflightFailureKind::FxPairMissing,
        BillingPreflightFailureKind::FxUnavailable,
        BillingPreflightFailureKind::FxIntegrity,
        BillingPreflightFailureKind::CreditAccountMissing,
        BillingPreflightFailureKind::CreditAccountClosed,
        BillingPreflightFailureKind::CreditBalanceExhausted,
        BillingPreflightFailureKind::CreditUnavailable,
        BillingPreflightFailureKind::CreditIntegrity,
        BillingPreflightFailureKind::CreditCurrencyMismatch,
        BillingPreflightFailureKind::LookupTimeout,
        BillingPreflightFailureKind::PricingBoundaryCrossed,
    ];
    let names = all.map(BillingPreflightFailureKind::as_str);
    let unique = names.into_iter().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(unique.len(), all.len());
    assert!(unique.iter().all(|name| !name.is_empty()));
}

#[tokio::test]
async fn free_resolves_without_rate_fx_account_or_credit_lease() {
    let (app_state, target, _) = seeded_app(
        "billing-preflight-free.sqlite",
        SeedOptions {
            billing_mode: BillingMode::Free,
            binding: false,
            version: false,
            rate_currency: "USD",
            fx_pair: None,
            account: None,
        },
    )
    .await;
    let mut resolution = resolve_dispatch_billing_context(&app_state, target, 200)
        .await
        .unwrap();
    assert_eq!(resolution.snapshot().billing_mode(), BillingMode::Free);
    assert!(resolution.snapshot().rating_context().is_none());
    assert!(resolution.snapshot().fx().is_none());
    assert!(resolution.snapshot().credit().is_none());
    assert!(resolution.take_credit_lease().is_none());
    app_state.shutdown_persistence().await;
}

#[tokio::test]
async fn metered_all_zero_card_freezes_same_time_fx_account_and_lease() {
    let (app_state, target, account_id) = seeded_app(
        "billing-preflight-ready.sqlite",
        SeedOptions {
            billing_mode: BillingMode::Metered,
            binding: true,
            version: true,
            rate_currency: "USD",
            fx_pair: Some(("USD", "CNY")),
            account: Some(("CNY", 10)),
        },
    )
    .await;
    let pricing_at = Utc::now().timestamp_millis().max(0);
    let mut resolution = resolve_dispatch_billing_context(&app_state, target, pricing_at)
        .await
        .unwrap();
    let snapshot = resolution.snapshot();
    assert_eq!(snapshot.pricing_at(), pricing_at);
    assert_eq!(snapshot.billing_mode(), BillingMode::Metered);
    assert_eq!(snapshot.rating_context().unwrap().pricing_at(), pricing_at);
    assert_eq!(
        snapshot.fx().unwrap().ratio,
        FxRatio::try_new(7, 1).unwrap()
    );
    assert_eq!(snapshot.credit().unwrap().facts.account_id, account_id);
    assert_eq!(snapshot.credit().unwrap().in_flight_count, 1);
    assert_eq!(
        app_state
            .credit_runtime()
            .in_flight_count(account_id)
            .await
            .unwrap(),
        1
    );
    resolution.release_credit_lease().await;
    assert_eq!(
        app_state
            .credit_runtime()
            .in_flight_count(account_id)
            .await
            .unwrap(),
        0
    );
    app_state.shutdown_persistence().await;
}

#[tokio::test]
async fn dispatch_pricing_refreshes_fx_against_the_request_sent_timestamp() {
    let (app_state, target, _) = seeded_app(
        "billing-dispatch-fx-refresh.sqlite",
        SeedOptions {
            billing_mode: BillingMode::Metered,
            binding: true,
            version: true,
            rate_currency: "USD",
            fx_pair: Some(("USD", "CNY")),
            account: Some(("CNY", 10)),
        },
    )
    .await;
    let pricing_at = Utc::now().timestamp_millis().max(0);
    let mut resolution = resolve_dispatch_billing_context(&app_state, target, pricing_at)
        .await
        .unwrap();
    let initial_fact_id = resolution.snapshot().fx().unwrap().fact_id;

    FxRateRepository::append_manual(
        &app_state.database(),
        FxManualObservationInput::try_new(
            Uuid::from_u128(0x00000000000040008000000000000003),
            FxRatePair::try_new(
                CurrencyCode::parse("USD").unwrap(),
                CurrencyCode::parse("CNY").unwrap(),
            )
            .unwrap(),
            FxRatio::try_new(8, 1).unwrap(),
            "dispatch-time FX fixture",
            pricing_at.saturating_add(100),
            NaiveDate::from_ymd_opt(2026, 8, 26).unwrap(),
        )
        .unwrap(),
    )
    .await
    .unwrap();

    let dispatch = resolution
        .at_pricing_time(&app_state.database(), pricing_at.saturating_add(200))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(dispatch.pricing_at(), pricing_at.saturating_add(200));
    assert_ne!(dispatch.fx().unwrap().fact_id, initial_fact_id);
    assert_eq!(
        dispatch.fx().unwrap().ratio,
        FxRatio::try_new(8, 1).unwrap()
    );
    resolution.release_credit_lease().await;
    app_state.shutdown_persistence().await;
}

#[tokio::test]
async fn dispatch_finalization_retimes_prepared_facts_after_async_lookup() {
    let (app_state, target, _) = seeded_app(
        "billing-dispatch-final-timestamp.sqlite",
        SeedOptions {
            billing_mode: BillingMode::Metered,
            binding: true,
            version: true,
            rate_currency: "USD",
            fx_pair: Some(("USD", "CNY")),
            account: Some(("CNY", 10)),
        },
    )
    .await;
    let pricing_at = Utc::now().timestamp_millis().max(0);
    let mut resolution = resolve_dispatch_billing_context(&app_state, target, pricing_at)
        .await
        .unwrap();
    let prepared = resolution
        .at_pricing_time(&app_state.database(), pricing_at.saturating_add(100))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(prepared.pricing_at(), pricing_at.saturating_add(100));

    let dispatch = resolution
        .finalize_dispatch_context(prepared, pricing_at.saturating_add(150))
        .unwrap()
        .expect("the selected pricing facts remain valid at dispatch");
    assert_eq!(dispatch.pricing_at(), pricing_at.saturating_add(150));
    assert_eq!(
        dispatch.rating_context().unwrap().pricing_at(),
        pricing_at.saturating_add(150)
    );
    assert!(dispatch.fx().unwrap().fetched_at <= dispatch.pricing_at());
    assert!(dispatch.fx().unwrap().created_at <= dispatch.pricing_at());

    let before_dispatch_lookup = Utc::now().timestamp_millis().max(0);
    let observed = resolution
        .at_dispatch_boundary(&app_state.database())
        .await
        .unwrap();
    let after_dispatch_lookup = Utc::now().timestamp_millis().max(0);
    assert!(observed.pricing_at >= before_dispatch_lookup);
    assert!(observed.pricing_at <= after_dispatch_lookup);
    assert_eq!(
        observed.snapshot.as_ref().unwrap().pricing_at(),
        observed.pricing_at
    );
    assert_eq!(
        observed.usd_fx.as_ref().unwrap().ratio(),
        FxRatio::same_currency()
    );
    assert!(!observed.usd_fx_lookup_failed);

    resolution.release_credit_lease().await;
    app_state.shutdown_persistence().await;
}

#[tokio::test]
async fn dispatch_usd_lookup_failure_is_best_effort_after_account_fx_is_ready() {
    let (app_state, target, _) = seeded_app(
        "billing-dispatch-usd-fx-missing.sqlite",
        SeedOptions {
            billing_mode: BillingMode::Metered,
            binding: true,
            version: true,
            rate_currency: "CNY",
            // The JPY/CNY observation is enough for the same-currency account
            // readiness anchor, while the requested CNY/USD pair is absent.
            fx_pair: Some(("JPY", "CNY")),
            account: Some(("CNY", 10)),
        },
    )
    .await;
    let pricing_at = Utc::now().timestamp_millis().max(0);
    let mut resolution = resolve_dispatch_billing_context(&app_state, target, pricing_at)
        .await
        .unwrap();

    let observed = resolution
        .at_dispatch_boundary(&app_state.database())
        .await
        .unwrap();
    assert!(observed.snapshot.is_some());
    assert!(observed.usd_fx.is_none());
    assert!(observed.usd_fx_lookup_failed);

    resolution.release_credit_lease().await;
    app_state.shutdown_persistence().await;
}

#[tokio::test]
async fn metered_configuration_fx_and_balance_gaps_fail_closed() {
    let cases = [
        (
            "billing-preflight-missing-binding.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: false,
                version: false,
                rate_currency: "USD",
                fx_pair: None,
                account: None,
            },
            BillingPreflightFailureKind::MissingRateCardBinding,
        ),
        (
            "billing-preflight-missing-version.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: true,
                version: false,
                rate_currency: "USD",
                fx_pair: None,
                account: None,
            },
            BillingPreflightFailureKind::MissingRateCardVersion,
        ),
        (
            "billing-preflight-missing-account.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: true,
                version: true,
                rate_currency: "USD",
                fx_pair: None,
                account: None,
            },
            BillingPreflightFailureKind::CreditAccountMissing,
        ),
        (
            "billing-preflight-global-fx.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: true,
                version: true,
                rate_currency: "CNY",
                fx_pair: None,
                account: Some(("CNY", 10)),
            },
            BillingPreflightFailureKind::GlobalFxMissing,
        ),
        (
            "billing-preflight-pair-fx.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: true,
                version: true,
                rate_currency: "USD",
                fx_pair: Some(("EUR", "USD")),
                account: Some(("CNY", 10)),
            },
            BillingPreflightFailureKind::FxPairMissing,
        ),
        (
            "billing-preflight-zero.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: true,
                version: true,
                rate_currency: "USD",
                fx_pair: Some(("USD", "CNY")),
                account: Some(("CNY", 0)),
            },
            BillingPreflightFailureKind::CreditBalanceExhausted,
        ),
    ];
    for (name, options, expected) in cases {
        let (app_state, target, _) = seeded_app(name, options).await;
        let failure = match resolve_dispatch_billing_context(&app_state, target, 200).await {
            Ok(mut resolution) => {
                resolution.release_credit_lease().await;
                panic!("{name} unexpectedly passed billing preflight")
            }
            Err(failure) => failure,
        };
        assert_eq!(failure.kind, expected, "{name}");
        if expected == BillingPreflightFailureKind::CreditBalanceExhausted {
            assert!(failure.credit_snapshot.is_some());
        }
        app_state.shutdown_persistence().await;
    }
}
