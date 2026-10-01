use super::*;
use crate::{
    cost::{
        pricing_schedule::{
            BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingSchedulePayloadV1,
            PricingScheduleVersionV1, ValidatedPricingScheduleV1,
        },
        rate_card::{
            ChargeTrigger,
            v2::{
                DaySelectorV2, ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2,
                PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, PricingPayloadV2,
                ScheduleWindowV2, ScheduledPricingV2, UnitPriceV2, ValidatedPricingPayloadV2,
            },
            v3::{PricingPayloadV3, ScheduledPricingV3, ValidatedPricingPayloadV3},
        },
        rating::v5::FrozenRateCardV3,
    },
    usage::v2::{
        IMAGE_OUTPUT_FINAL, ImageResultClass, ImageResultIdentity, ImageResultSource, ImageSpec,
        ImageSpecSource, ImageSpecValue, RequestUsageObservation, TOKEN_INPUT_STANDARD,
        TOKEN_INPUT_TOTAL, TOKEN_OUTPUT_STANDARD, UsageAccountingRole, UsageCache,
        UsageComponentObservation, UsageFactFinality, UsageObservationSemantics,
        UsageProducerProfileV2, UsageQuantityKey, UsageQuantitySource,
    },
};

pub(crate) const REQUEST_ID: &str = "00000000-0000-0000-0000-000000006001";
pub(crate) const PRICING_AT: i64 = 1_790_128_800_000; // 2026-09-23 10:00 Asia/Shanghai
pub(crate) fn currency() -> CurrencyCode {
    CurrencyCode::parse("USD").unwrap()
}
pub(crate) fn identity() -> UsageComponentIdentity {
    UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        10,
        20,
        21,
        "public",
        "native",
    )
    .unwrap()
}

fn item(key: UsageQuantityKey, amount: i64) -> PriceItemV2 {
    PriceItemV2 {
        selector: PriceSelectorV2::Usage { key },
        unit_price: UnitPriceV2::Flat {
            amount_picos: amount,
            pricing_quantity: 1,
        },
        charge_trigger: None,
    }
}
fn profile(amount: i64) -> PriceProfileV2 {
    PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![
                item(TOKEN_INPUT_STANDARD, amount),
                item(TOKEN_OUTPUT_STANDARD, 0),
            ],
        },
        tiers: vec![],
    }
}
fn card_for(identity: &UsageComponentIdentity, profile: PriceProfileV2) -> FrozenRateCardAny {
    FrozenRateCardAny::V2(
        FrozenRateCardV2::try_new(
            100,
            101,
            1,
            1,
            currency(),
            ValidatedPricingPayloadV2::try_new(
                identity.scene,
                PricingPayloadV2 {
                    standard: Some(profile),
                    scheduled: None,
                },
            )
            .unwrap(),
            identity.scene,
        )
        .unwrap(),
    )
}
pub(crate) fn component(mode: AccountingMode) -> ComponentRatingContextV5 {
    ComponentRatingContextV5 {
        identity: identity(),
        profile: FrozenAccountingProfileV1 {
            profile_id: 30,
            profile_version_id: 31,
            model_id: 20,
            scene: BillingScene::Conversation,
            accounting_mode: mode,
            rate_card_id: Some(100),
        },
        pricing: FrozenComponentPricingV1::Ready(FrozenValuationPrice {
            dispatch_price_issues: vec![],
            rate_card: card_for(&identity(), profile(1)),
            adjustment: None,
        }),
        wallet_fx: None,
    }
}
pub(crate) fn context(mode: AccountingMode) -> RatingContextV5 {
    RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![component(mode)]).unwrap()
}
pub(crate) fn observe(
    identity: UsageComponentIdentity,
    input: Option<u64>,
    output: Option<u64>,
) -> UsageComponentObservation {
    let mut value =
        UsageComponentObservation::new(identity, UsageProducerProfileV2::OpenAiConversation)
            .unwrap();
    for (key, quantity) in [
        (TOKEN_INPUT_STANDARD, input),
        (TOKEN_OUTPUT_STANDARD, output),
    ] {
        if let Some(quantity) = quantity {
            value
                .observe_quantity(
                    key,
                    quantity,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
    }
    value.observe_terminal();
    value
}
fn freeze(components: Vec<UsageComponentObservation>) -> RequestUsageFact {
    let mut usage = RequestUsageObservation::default();
    for component in components {
        usage.add_component(component).unwrap();
    }
    usage.freeze(UsageFactFinality::Final).unwrap()
}
pub(crate) fn usage(input: Option<u64>, output: Option<u64>) -> RequestUsageFact {
    freeze(vec![observe(identity(), input, output)])
}

#[test]
fn retained_price_calculation_canonical_golden() {
    let fact =
        rate_cost_fact_v6(&usage(Some(7), Some(3)), &context(AccountingMode::CostOnly)).unwrap();
    assert_eq!(
        serde_json::to_value(&fact).unwrap(),
        serde_json::from_str::<serde_json::Value>(include_str!(
            "../goldens/v6-price-calculation.json"
        ))
        .unwrap(),
        "pre-extraction retained fact, including canonical digests"
    );
}

#[test]
fn all_modes_value_identically_without_wallet_fx_and_keep_different_fingerprints() {
    let mut digests = BTreeSet::new();
    for mode in AccountingMode::ALL {
        let mut component = component(mode);
        let FrozenComponentPricingV1::Ready(price) = &mut component.pricing else {
            unreachable!()
        };
        price.adjustment = Some(FrozenPricingAdjustmentV2::try_new(50, 20, 500_000).unwrap());
        let context =
            RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![component]).unwrap();
        let fact = rate_cost_fact_v6(&usage(Some(10), Some(0)), &context).unwrap();
        assert_eq!(fact.status(), CostFactStatusV4::Rated);
        assert_eq!(fact.components()[0].adjusted_amount_picos, Some(5));
        assert_eq!(fact.components()[0].accounting_mode(), mode);
        assert_eq!(
            fact.original_currency_subtotals(),
            &[CurrencySubtotalV4 {
                currency: currency(),
                amount_picos: 5
            }]
        );
        assert_eq!(context.is_dispatch_ready(), !mode.requires_wallet());
        assert!(context.account_currency().is_none());
        assert!(digests.insert(fact.input_digest().to_owned()));
        assert_eq!(fact.rating_context_digest(), context.fingerprint().unwrap());
    }
}

#[test]
fn missing_price_context_is_typed_unknown_in_every_mode() {
    for mode in AccountingMode::ALL {
        for reason in [
            PricingUnavailableReason::MissingBinding,
            PricingUnavailableReason::MissingEffectiveRateCardVersion,
            PricingUnavailableReason::RateCardUnavailable,
            PricingUnavailableReason::InvalidRateCard,
            PricingUnavailableReason::BillingSceneMismatch,
            PricingUnavailableReason::ScheduleUnavailable,
            PricingUnavailableReason::MissingEffectiveScheduleVersion,
            PricingUnavailableReason::PricingAdjustmentUnavailable,
            PricingUnavailableReason::LookupTimeout,
        ] {
            let mut value = component(mode);
            value.pricing = FrozenComponentPricingV1::Unavailable(reason);
            if reason == PricingUnavailableReason::MissingBinding {
                value.profile.rate_card_id = None;
            }
            let context =
                RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![value]).unwrap();
            let fact = rate_cost_fact_v6(&usage(Some(10), Some(0)), &context).unwrap();
            assert_eq!(fact.status(), CostFactStatusV4::Unrated);
            assert_eq!(fact.components()[0].adjusted_amount_picos, None);
            assert!(fact.original_currency_subtotals().is_empty());
            assert_eq!(
                fact.issues(),
                &[CostIssueV6::PriceUnavailable {
                    component_id: 1,
                    reason
                }]
            );
            assert_eq!(context.is_dispatch_ready(), !mode.requires_wallet());
        }
    }
}

#[test]
fn unknown_usage_and_missing_selectors_are_distinct_from_known_zero() {
    for mode in AccountingMode::ALL {
        let context = context(mode);
        let unknown = rate_cost_fact_v6(&usage(None, None), &context).unwrap();
        assert_eq!(unknown.status(), CostFactStatusV4::Unrated);
        assert_eq!(unknown.components()[0].adjusted_amount_picos, None);
        let partial = rate_cost_fact_v6(&usage(Some(10), None), &context).unwrap();
        assert_eq!(partial.status(), CostFactStatusV4::PartiallyRated);
        assert_eq!(partial.components()[0].adjusted_amount_picos, Some(10));
        let zero = rate_cost_fact_v6(&usage(Some(0), Some(0)), &context).unwrap();
        assert_eq!(zero.status(), CostFactStatusV4::Rated);
        assert_eq!(zero.components()[0].adjusted_amount_picos, Some(0));
        let mut missing = component(mode);
        missing.pricing = FrozenComponentPricingV1::Ready(FrozenValuationPrice {
            dispatch_price_issues: vec![],
            rate_card: card_for(
                &identity(),
                PriceProfileV2 {
                    tier_basis: None,
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: vec![item(TOKEN_OUTPUT_STANDARD, 0)],
                    },
                    tiers: vec![],
                },
            ),
            adjustment: None,
        });
        let missing =
            RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![missing]).unwrap();
        let fact = rate_cost_fact_v6(&usage(Some(10), Some(0)), &missing).unwrap();
        assert_eq!(fact.status(), CostFactStatusV4::Unrated);
        assert!(fact.issues().iter().any(|v| matches!(
            v,
            CostIssueV6::Calculation(CostIssueV4 {
                code: CostIssueCodeV4::MissingPrice,
                ..
            })
        )));
    }
}

fn schedule(version_id: i64, start: u16, end: u16) -> PricingScheduleVersionV1 {
    let payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "Asia/Shanghai".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "work".into(),
            name: "Work".into(),
            day_kind: BaseDayKindV1::MondayToFriday,
            intervals: vec![MinuteIntervalV1 {
                start_minute: start,
                end_minute: end,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    PricingScheduleVersionV1 {
        id: version_id,
        schedule_id: 500,
        version_no: version_id - 500,
        effective_from: 1,
        created_at: 1,
        cancelled_at: None,
        cancellation_reason: None,
        schema_version: 1,
        canonical_payload: payload.canonical().into(),
        payload_digest: payload.digest(),
    }
}

#[test]
fn shared_schedule_default_and_alternate_keep_real_card_identity_in_all_modes() {
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(10),
                alternate_profile: profile(6),
                schedule_id: 500,
            }),
        },
    )
    .unwrap();
    for mode in AccountingMode::ALL {
        let mut fingerprints = BTreeSet::new();
        for (schedule, amount, matched, selected) in [
            (
                schedule(501, 540, 720),
                60,
                true,
                SelectedPriceProfileV3::PeriodicAlternate,
            ),
            (
                schedule(502, 840, 1080),
                100,
                false,
                SelectedPriceProfileV3::PeriodicDefault,
            ),
        ] {
            let card = FrozenRateCardAny::V3(
                FrozenRateCardV3::try_new(
                    100,
                    101,
                    1,
                    1,
                    currency(),
                    pricing.clone(),
                    Some(&schedule),
                    BillingScene::Conversation,
                    PRICING_AT,
                )
                .unwrap(),
            );
            let mut value = component(mode);
            value.pricing = FrozenComponentPricingV1::Ready(FrozenValuationPrice {
                dispatch_price_issues: vec![],
                rate_card: card,
                adjustment: None,
            });
            let context =
                RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![value]).unwrap();
            let fact = rate_cost_fact_v6(&usage(Some(10), Some(0)), &context).unwrap();
            let c = &fact.components()[0];
            assert_eq!(c.rate_card_id, Some(100));
            assert_eq!(c.rate_card_version_id, Some(101));
            assert_eq!(c.rate_card_schema_version, Some(3));
            assert_eq!(c.price_profile, Some(selected));
            assert_eq!(c.adjusted_amount_picos, Some(amount));
            let selection = c.schedule.as_ref().unwrap();
            assert_eq!(selection.version_id, schedule.id);
            assert_eq!(selection.digest, schedule.payload_digest.to_hex());
            assert_eq!(selection.matched, matched);
            assert!(fingerprints.insert(fact.input_digest().to_owned()));
            let wire = serde_json::to_value(&context).unwrap();
            assert_eq!(
                wire["components"][0]["pricing"]["value"]["pricing_digest"],
                pricing.digest().to_hex()
            );
        }
    }
}

#[test]
fn retained_v2_inline_periods_still_select_prices_without_account_currency() {
    let pricing = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: None,
            scheduled: Some(ScheduledPricingV2 {
                default_profile: profile(10),
                alternate_profile: profile(6),
                timezone: "Asia/Shanghai".into(),
                windows: vec![ScheduleWindowV2 {
                    day_selector: DaySelectorV2::Weekdays,
                    start_minute: 540,
                    end_minute: 720,
                }],
            }),
        },
    )
    .unwrap();
    for mode in AccountingMode::ALL {
        for (pricing_at, amount) in [(PRICING_AT, 60), (PRICING_AT + 7_200_000, 100)] {
            let mut value = component(mode);
            value.pricing = FrozenComponentPricingV1::Ready(FrozenValuationPrice {
                dispatch_price_issues: vec![],
                rate_card: FrozenRateCardAny::V2(
                    FrozenRateCardV2::try_new(
                        100,
                        101,
                        1,
                        1,
                        currency(),
                        pricing.clone(),
                        BillingScene::Conversation,
                    )
                    .unwrap(),
                ),
                adjustment: None,
            });
            let ctx = RatingContextV5::try_new(REQUEST_ID, pricing_at, None, vec![value]).unwrap();
            let fact = rate_cost_fact_v6(&usage(Some(10), Some(0)), &ctx).unwrap();
            assert_eq!(fact.components()[0].adjusted_amount_picos, Some(amount));
            assert!(fact.components()[0].schedule.is_none());
        }
    }
}

#[test]
fn cache_parent_and_detail_observations_do_not_add_to_billable_leaves() {
    let cache_read = UsageQuantityKey {
        cache: UsageCache::Read,
        ..TOKEN_INPUT_STANDARD
    };
    let cache_write = UsageQuantityKey {
        cache: UsageCache::Write,
        ..TOKEN_INPUT_STANDARD
    };
    let mut observed = observe(identity(), Some(10), Some(20));
    for (key, quantity, role) in [
        (cache_read, 50, UsageAccountingRole::Chargeable),
        (cache_write, 40, UsageAccountingRole::Chargeable),
        (TOKEN_INPUT_TOTAL, 100, UsageAccountingRole::Detail),
    ] {
        observed
            .observe_quantity(
                key,
                quantity,
                UsageQuantitySource::ProviderReported,
                role,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
    }
    let mut value = component(AccountingMode::CostOnly);
    let mut prices = profile(1);
    prices.base.items[1] = item(TOKEN_OUTPUT_STANDARD, 1);
    prices
        .base
        .items
        .extend([item(cache_read, 1), item(cache_write, 1)]);
    value.pricing = FrozenComponentPricingV1::Ready(FrozenValuationPrice {
        dispatch_price_issues: vec![],
        rate_card: card_for(&identity(), prices),
        adjustment: None,
    });
    let ctx = RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![value]).unwrap();
    let fact = rate_cost_fact_v6(&freeze(vec![observed]), &ctx).unwrap();
    assert_eq!(fact.status(), CostFactStatusV4::Rated);
    assert_eq!(fact.components()[0].adjusted_amount_picos, Some(120));
    assert_eq!(fact.components()[0].lines.len(), 4);
}

#[test]
fn wallet_fx_readiness_does_not_change_original_currency_valuation() {
    let mut value = component(AccountingMode::WalletOnly);
    value.wallet_fx = Some(
        FrozenFxConversionV2::missing(currency(), CurrencyCode::parse("EUR").unwrap()).unwrap(),
    );
    let ctx = RatingContextV5::try_new(
        REQUEST_ID,
        PRICING_AT,
        Some(CurrencyCode::parse("EUR").unwrap()),
        vec![value],
    )
    .unwrap();
    assert!(!ctx.is_dispatch_ready());
    let cost = rate_cost_fact_v6(&usage(Some(10), Some(0)), &ctx).unwrap();
    assert_eq!(cost.status(), CostFactStatusV4::Rated);
    assert_eq!(cost.components()[0].adjusted_amount_picos, Some(10));
    assert!(cost.issues().is_empty());
    let mut value = component(AccountingMode::CostOnly);
    value.wallet_fx = Some(FrozenFxConversionV2::identity(currency()));
    assert!(
        RatingContextV5::try_new(REQUEST_ID, PRICING_AT, Some(currency()), vec![value]).is_err()
    );
}

#[test]
fn overflow_is_unknown_and_context_rejects_mismatched_profile_and_usage() {
    let mut value = component(AccountingMode::CostOnly);
    value.pricing = FrozenComponentPricingV1::Ready(FrozenValuationPrice {
        dispatch_price_issues: vec![],
        rate_card: card_for(&identity(), profile(i64::MAX)),
        adjustment: None,
    });
    let ctx = RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![value]).unwrap();
    let fact = rate_cost_fact_v6(&usage(Some(2), Some(0)), &ctx).unwrap();
    assert_eq!(fact.status(), CostFactStatusV4::RatingFailed);
    assert_eq!(fact.components()[0].adjusted_amount_picos, None);
    for bad in [0, 999] {
        let mut value = component(AccountingMode::CostOnly);
        value.profile.model_id = bad;
        assert!(RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![value]).is_err());
    }
    let mut other = identity();
    other.model_version_id += 1;
    assert_eq!(
        rate_cost_fact_v6(
            &freeze(vec![observe(other, Some(1), Some(0))]),
            &context(AccountingMode::CostOnly)
        ),
        Err(RatingV6Error::ComponentMismatch)
    );
}

#[test]
fn image_spec_prices_and_request_fees_use_the_same_pure_calculator() {
    let image = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::ImageGeneration,
        10,
        20,
        21,
        "image",
        "native-image",
    )
    .unwrap();
    let spec_profile = PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![
                PriceItemV2 {
                    selector: PriceSelectorV2::Usage {
                        key: IMAGE_OUTPUT_FINAL,
                    },
                    unit_price: UnitPriceV2::SpecTable {
                        pricing_quantity: 1,
                        dimensions: ImageSpecDimensionsV2 {
                            pixel_size: true,
                            resolution_tier: false,
                            quality: false,
                        },
                        rows: vec![ImageSpecPriceRowV2 {
                            spec: ImageSpecKeyV2 {
                                width: Some(1024),
                                height: Some(1024),
                                resolution_tier: None,
                                quality: None,
                            },
                            amount_picos: 25,
                        }],
                        unmatched_spec_default_price: None,
                    },
                    charge_trigger: None,
                },
                PriceItemV2 {
                    selector: PriceSelectorV2::RequestCount,
                    unit_price: UnitPriceV2::Flat {
                        amount_picos: 5,
                        pricing_quantity: 1,
                    },
                    charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                },
            ],
        },
        tiers: vec![],
    };
    let mut observed =
        UsageComponentObservation::new(image.clone(), UsageProducerProfileV2::OpenAiImages)
            .unwrap();
    observed
        .observe_quantity(
            IMAGE_OUTPUT_FINAL,
            1,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    observed
        .observe_image_result(
            ImageResultIdentity::new("openai.images", "image-1").unwrap(),
            ImageResultClass::Final,
            ImageResultSource::ProviderResponse,
            Some(ImageSpec {
                width: Some(ImageSpecValue {
                    value: 1024,
                    source: ImageSpecSource::ProviderReported,
                }),
                height: Some(ImageSpecValue {
                    value: 1024,
                    source: ImageSpecSource::ProviderReported,
                }),
                resolution_tier: None,
                quality: None,
            }),
            true,
            true,
        )
        .unwrap();
    observed.observe_terminal();
    let usage = freeze(vec![observed]);
    for mode in AccountingMode::ALL {
        let mut value = component(mode);
        value.identity = image.clone();
        value.profile.scene = BillingScene::ImageGeneration;
        value.pricing = FrozenComponentPricingV1::Ready(FrozenValuationPrice {
            dispatch_price_issues: vec![],
            rate_card: card_for(&image, spec_profile.clone()),
            adjustment: None,
        });
        let ctx = RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![value]).unwrap();
        let fact = rate_cost_fact_v6(&usage, &ctx).unwrap();
        assert_eq!(fact.status(), CostFactStatusV4::Rated);
        assert_eq!(fact.components()[0].adjusted_amount_picos, Some(30));
        assert_eq!(fact.components()[0].lines.len(), 2);
    }
}

pub(crate) fn mixed_context(
    primary_mode: AccountingMode,
    tool_mode: AccountingMode,
) -> (RequestUsageFact, RatingContextV5) {
    let mut primary = component(primary_mode);
    let FrozenComponentPricingV1::Ready(price) = &mut primary.pricing else {
        unreachable!()
    };
    price.adjustment = Some(FrozenPricingAdjustmentV2::try_new(50, 20, 500_000).unwrap());
    if primary_mode.requires_wallet() {
        primary.wallet_fx = Some(FrozenFxConversionV2::identity(currency()));
    }
    let tool_identity = UsageComponentIdentity::new(
        2,
        UsageComponentRole::HostedImageTool,
        BillingScene::HostedImageTool,
        10,
        30,
        31,
        "tool",
        "native-tool",
    )
    .unwrap();
    let tool_profile = PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![item(IMAGE_OUTPUT_FINAL, 2)],
        },
        tiers: vec![],
    };
    let mut tool_card = card_for(&tool_identity, tool_profile);
    let FrozenRateCardAny::V2(card) = &mut tool_card else {
        unreachable!()
    };
    card.rate_card_id = 200;
    card.rate_card_version_id = 201;
    let tool = ComponentRatingContextV5 {
        identity: tool_identity.clone(),
        profile: FrozenAccountingProfileV1 {
            profile_id: 40,
            profile_version_id: 41,
            model_id: 30,
            scene: BillingScene::HostedImageTool,
            accounting_mode: tool_mode,
            rate_card_id: Some(200),
        },
        pricing: FrozenComponentPricingV1::Ready(FrozenValuationPrice {
            dispatch_price_issues: vec![],
            rate_card: tool_card,
            adjustment: None,
        }),
        wallet_fx: tool_mode
            .requires_wallet()
            .then(|| FrozenFxConversionV2::identity(currency())),
    };
    let mut observation =
        UsageComponentObservation::new(tool_identity, UsageProducerProfileV2::HostedImageTool)
            .unwrap();
    observation
        .observe_quantity(
            IMAGE_OUTPUT_FINAL,
            1,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    observation.observe_terminal();
    let usage = freeze(vec![observe(identity(), Some(10), Some(0)), observation]);
    let account_currency =
        (primary_mode.requires_wallet() || tool_mode.requires_wallet()).then(currency);
    let ctx = RatingContextV5::try_new(
        REQUEST_ID,
        PRICING_AT,
        account_currency,
        vec![primary, tool],
    )
    .unwrap();
    (usage, ctx)
}

#[test]
fn mixed_components_keep_independent_policy_and_non_wallet_missing_price_is_admissible() {
    for primary_mode in AccountingMode::ALL {
        for tool_mode in AccountingMode::ALL {
            let (usage, ctx) = mixed_context(primary_mode, tool_mode);
            let cost = rate_cost_fact_v6(&usage, &ctx).unwrap();
            assert_eq!(cost.status(), CostFactStatusV4::Rated);
            assert_eq!(cost.original_currency_subtotals()[0].amount_picos, 7);
            assert_eq!(cost.components()[0].adjusted_amount_picos, Some(5));
            assert_eq!(cost.components()[1].adjusted_amount_picos, Some(2));
            assert_eq!(cost.components()[0].accounting_mode(), primary_mode);
            assert_eq!(cost.components()[1].accounting_mode(), tool_mode);
            assert!(ctx.is_dispatch_ready());
        }
    }
    let (usage, ctx) = mixed_context(AccountingMode::WalletAndCost, AccountingMode::CostOnly);
    let mut components = ctx.components().to_vec();
    components[1].profile.rate_card_id = None;
    components[1].pricing =
        FrozenComponentPricingV1::Unavailable(PricingUnavailableReason::MissingBinding);
    let ctx =
        RatingContextV5::try_new(REQUEST_ID, PRICING_AT, Some(currency()), components).unwrap();
    assert!(ctx.is_dispatch_ready());
    let cost = rate_cost_fact_v6(&usage, &ctx).unwrap();
    assert_eq!(cost.status(), CostFactStatusV4::PartiallyRated);
    assert_eq!(cost.original_currency_subtotals()[0].amount_picos, 5);
    assert_eq!(cost.components()[1].adjusted_amount_picos, None);
}

#[test]
fn tier_selection_and_explicit_zero_prices_are_independent_of_wallet_mode() {
    for mode in AccountingMode::ALL {
        let mut prices = profile(2);
        prices.tier_basis = Some(TOKEN_INPUT_STANDARD);
        prices.tiers.push(PriceBandV2 {
            min_basis_quantity: 10,
            items: profile(1).base.items,
        });
        let mut value = component(mode);
        value.pricing = FrozenComponentPricingV1::Ready(FrozenValuationPrice {
            dispatch_price_issues: vec![],
            rate_card: card_for(&identity(), prices),
            adjustment: None,
        });
        let ctx = RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![value]).unwrap();
        assert_eq!(
            rate_cost_fact_v6(&usage(Some(9), Some(0)), &ctx)
                .unwrap()
                .components()[0]
                .adjusted_amount_picos,
            Some(18)
        );
        assert_eq!(
            rate_cost_fact_v6(&usage(Some(10), Some(0)), &ctx)
                .unwrap()
                .components()[0]
                .adjusted_amount_picos,
            Some(10)
        );
        let mut value = component(mode);
        value.pricing = FrozenComponentPricingV1::Ready(FrozenValuationPrice {
            dispatch_price_issues: vec![],
            rate_card: card_for(&identity(), profile(0)),
            adjustment: None,
        });
        let ctx = RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, vec![value]).unwrap();
        let free_price = rate_cost_fact_v6(&usage(Some(10), Some(5)), &ctx).unwrap();
        assert_eq!(free_price.status(), CostFactStatusV4::Rated);
        assert_eq!(free_price.components()[0].adjusted_amount_picos, Some(0));
        assert_eq!(free_price.components()[0].lines.len(), 2);
    }
}
