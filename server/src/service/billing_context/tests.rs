use std::sync::Arc;

use chrono::NaiveDate;
use uuid::Uuid;

use super::*;
use {
    crate::service::app_state::create_test_app_state,
    cyder_database::{
        TestDatabase,
        fx_rate::FxManualObservationInput,
        provider::{NewProvider, NewUpstreamSource},
    },
    cyder_domain::enums::{ModelKind, ProviderApiKeyMode, UpstreamProfileType},
    cyder_domain::{
        cost::rate_card::CurrencyCode,
        fx::{FxRatePair, FxRatio},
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
    let provider_id = 71_001;
    let source_id = 71_002;
    cyder_database::provider::ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: provider_id,
            provider_key: "billing-preflight-provider".to_string(),
            name: "Billing Preflight Provider".to_string(),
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
    let model = cyder_database::model::ModelRepository::create(
        &runtime,
        provider_id,
        "billing-preflight-model",
        None,
        ModelKind::Chat,
        options.billing_mode,
        true,
    )
    .await
    .unwrap();
    let card_id = 72_001;
    if options.binding || options.version {
        let version_sql = options
            .version
            .then(|| {
                format!(
                    "INSERT INTO rate_card_version (
                        id, rate_card_id, version_number, state, revision, effective_from,
                        created_at, updated_at
                     ) VALUES (72101, {card_id}, 1, 'PUBLISHED', 1, 100, 1, 1);
                     INSERT INTO rate_card_price_band (
                        id, version_id, min_total_input_tokens, created_at, updated_at
                     ) VALUES (72102, 72101, 0, 1, 1);
                     INSERT INTO rate_card_price_item (
                        id, price_band_id, meter, amount_picos, pricing_quantity,
                        charge_trigger, created_at, updated_at
                     ) VALUES (72103, 72102, 'token.uncached_input', 0, 1000, NULL, 1, 1);"
                )
            })
            .unwrap_or_default();
        let binding_sql = options
            .binding
            .then(|| {
                format!(
                    "INSERT INTO model_rate_card_binding (
                    model_id, rate_card_id, revision, created_at, updated_at
                 ) VALUES ({}, {card_id}, 1, 1, 1);",
                    model.id,
                )
            })
            .unwrap_or_default();
        database
            .execute_sqlite_batch(format!(
                "INSERT INTO rate_card (
                        id, name, name_key, description, model_kind, currency_code,
                        state, revision, created_at, updated_at
                     ) VALUES (
                        {card_id}, 'Billing preflight', 'billing preflight', NULL, 'CHAT', '{}',
                        'ACTIVE', 0, 1, 1
                     );
                     {version_sql}
                     {binding_sql}",
                options.rate_currency,
            ))
            .await
            .unwrap();
    }
    let api_key_id = 73_001;
    if let Some((currency, available)) = options.account {
        let account_id = 73_101;
        let (transaction_sql, revision, last_transaction) = if available == 0 {
            (String::new(), 0, "NULL".to_string())
        } else if available > 0 {
            (
                format!(
                    "INSERT INTO credit_transaction (
                            id, credit_account_id, kind, amount_picos, created_at
                         ) VALUES (73102, {account_id}, 'OPENING_GRANT', {available}, 1);"
                ),
                1,
                "73102".to_string(),
            )
        } else {
            (
                    format!(
                        "INSERT INTO credit_transaction (
                            id, credit_account_id, kind, amount_picos, operation_id, reason, created_at
                         ) VALUES (
                            73102, {account_id}, 'MANUAL_DEDUCT', {available},
                            '00000000-0000-4000-8000-000000000001', 'negative test balance', 1
                         );"
                    ),
                    1,
                    "73102".to_string(),
                )
        };
        database
            .execute_sqlite_batch(format!(
                "INSERT INTO api_key (
                        id, api_key_hash, key_prefix, key_last4, name,
                        created_at, updated_at
                     ) VALUES (
                        {api_key_id}, 'hash', 'sk-test', 'test', 'billing test key', 1, 1
                     );
                     INSERT INTO credit_account (
                        id, api_key_id, currency, status, revision, created_at, updated_at
                     ) VALUES ({account_id}, {api_key_id}, '{currency}', 'OPEN', 0, 1, 1);
                     {transaction_sql}
                     INSERT INTO credit_balance_projection (
                        credit_account_id, revision, available_amount_picos,
                        consumed_amount_picos, unknown_exposure_count,
                        last_transaction_id, updated_at
                     ) VALUES (
                        {account_id}, {revision}, {available}, 0, 0, {last_transaction}, 1
                     );"
            ))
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
    let target = BillingDispatchTarget {
        api_key_id,
        billing_mode: options.billing_mode,
        rating: RatingDispatchTarget {
            provider_id,
            model_id: model.id,
            model_kind: ModelKind::Chat,
            upstream_source_id: source_id,
            rate_card_binding: options.binding.then_some(CacheModelRateCardBinding {
                rate_card_id: card_id,
                revision: 1,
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
        BillingPreflightFailureKind::PromotionUnavailable,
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
    assert_eq!(resolution.snapshot().billing_mode, BillingMode::Free);
    assert!(resolution.snapshot().rating_context.is_none());
    assert!(resolution.snapshot().fx.is_none());
    assert!(resolution.snapshot().credit.is_none());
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
    let mut resolution = resolve_dispatch_billing_context(&app_state, target, 200)
        .await
        .unwrap();
    let snapshot = resolution.snapshot();
    assert_eq!(snapshot.pricing_at, 200);
    assert_eq!(snapshot.billing_mode, BillingMode::Metered);
    assert_eq!(snapshot.rating_context.as_ref().unwrap().pricing_at(), 200);
    assert_eq!(
        snapshot.fx.as_ref().unwrap().ratio,
        FxRatio::try_new(7, 1).unwrap()
    );
    assert_eq!(
        snapshot.credit.as_ref().unwrap().facts.account_id,
        account_id
    );
    assert_eq!(snapshot.credit.as_ref().unwrap().in_flight_count, 1);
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
    let mut resolution = resolve_dispatch_billing_context(&app_state, target, 200)
        .await
        .unwrap();
    let initial_fact_id = resolution.snapshot().fx.as_ref().unwrap().fact_id;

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
            250,
            NaiveDate::from_ymd_opt(2026, 8, 26).unwrap(),
        )
        .unwrap(),
    )
    .await
    .unwrap();

    let dispatch = resolution
        .at_pricing_time(&app_state.database(), 300)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(dispatch.pricing_at, 300);
    assert_ne!(dispatch.fx.as_ref().unwrap().fact_id, initial_fact_id);
    assert_eq!(
        dispatch.fx.as_ref().unwrap().ratio,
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
    let mut resolution = resolve_dispatch_billing_context(&app_state, target, 200)
        .await
        .unwrap();
    let prepared = resolution
        .at_pricing_time(&app_state.database(), 300)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(prepared.pricing_at, 300);

    let dispatch = resolution
        .finalize_dispatch_context(prepared, 350)
        .unwrap()
        .expect("the selected pricing facts remain valid at dispatch");
    assert_eq!(dispatch.pricing_at, 350);
    assert_eq!(dispatch.rating_context.as_ref().unwrap().pricing_at(), 350);
    assert!(dispatch.fx.as_ref().unwrap().fetched_at <= dispatch.pricing_at);
    assert!(dispatch.fx.as_ref().unwrap().created_at <= dispatch.pricing_at);

    let before_dispatch_lookup = Utc::now().timestamp_millis().max(0);
    let observed = resolution
        .at_dispatch_boundary(&app_state.database())
        .await
        .unwrap();
    let after_dispatch_lookup = Utc::now().timestamp_millis().max(0);
    assert!(observed.pricing_at >= before_dispatch_lookup);
    assert!(observed.pricing_at <= after_dispatch_lookup);
    assert_eq!(
        observed.snapshot.as_ref().unwrap().pricing_at,
        observed.pricing_at
    );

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
        (
            "billing-preflight-negative.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: true,
                version: true,
                rate_currency: "USD",
                fx_pair: Some(("USD", "CNY")),
                account: Some(("CNY", -1)),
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
