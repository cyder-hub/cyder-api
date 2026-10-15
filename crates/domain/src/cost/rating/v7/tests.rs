use super::*;
use crate::cost::rating::v6::tests::{PRICING_AT, REQUEST_ID, currency, identity, usage};
use crate::{
    cost::rate_card::{
        v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
        v4::{PriceProfileV4, PricingPayloadV4, TierModeV4},
    },
    usage::v2::{TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD},
};
fn price(version: i64) -> FrozenValuationPriceV2 {
    let items = [(TOKEN_INPUT_STANDARD, 1), (TOKEN_OUTPUT_STANDARD, 0)]
        .into_iter()
        .map(|(key, n)| PriceItemV2 {
            selector: PriceSelectorV2::Usage { key },
            unit_price: UnitPriceV2::Flat {
                amount_picos: n,
                pricing_quantity: 1,
            },
            charge_trigger: None,
        })
        .collect();
    let p = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV4 {
            standard: Some(PriceProfileV4 {
                tier_mode: TierModeV4::None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items,
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    FrozenValuationPriceV2 {
        rate_card: FrozenRateCardV4::try_new(
            100,
            version,
            1,
            currency(),
            p,
            None,
            BillingScene::Conversation,
            PRICING_AT,
        )
        .unwrap(),
        adjustment: None,
        dispatch_price_issues: vec![],
    }
}
pub(crate) fn context(mode: AccountingMode, version: i64) -> RatingContextV6 {
    RatingContextV6::try_new(
        REQUEST_ID,
        PRICING_AT,
        mode.requires_wallet().then(currency),
        vec![ComponentRatingContextV6 {
            identity: identity(),
            profile: FrozenAccountingProfileV1 {
                profile_id: 30,
                profile_version_id: 31,
                model_id: 20,
                scene: BillingScene::Conversation,
                accounting_mode: mode,
                rate_card_id: Some(100),
            },
            pricing: FrozenComponentPricingV2::Ready(price(version)),
            wallet_fx: mode
                .requires_wallet()
                .then(|| FrozenFxConversionV2::identity(currency())),
        }],
    )
    .unwrap()
}
#[test]
fn four_modes_share_valuation_and_real_versions_change_identity() {
    let u = usage(Some(7), Some(3));
    let mut digests = BTreeSet::new();
    for mode in AccountingMode::ALL {
        let ctx = context(mode, 101);
        let f = rate_cost_fact_v7(&u, &ctx).unwrap();
        assert_eq!(f.schema_version(), 7);
        assert_eq!(f.engine_version(), 7);
        assert_eq!(f.components()[0].adjusted_amount_picos, Some(7));
        assert_eq!(f.components()[0].profile.accounting_mode, mode);
        assert_eq!(f.components()[0].rate_card_version_id, Some(101));
        assert_eq!(f.components()[0].rate_card_schema_version, Some(4));
        assert_eq!(f, rate_cost_fact_v7(&u, &ctx).unwrap());
        digests.insert(f.input_digest().to_owned());
    }
    assert_eq!(digests.len(), 4);
    let a = rate_cost_fact_v7(&u, &context(AccountingMode::CostOnly, 101)).unwrap();
    let b = rate_cost_fact_v7(&u, &context(AccountingMode::CostOnly, 102)).unwrap();
    assert_ne!(a.input_digest(), b.input_digest());
    assert_ne!(a.rating_context_digest(), b.rating_context_digest());
}
#[test]
fn current_wire_has_no_publication_counter_and_keeps_original_price_bytes() {
    let c = context(AccountingMode::CostOnly, 101);
    let wire = serde_json::to_value(&c).unwrap();
    assert_eq!(wire["schema_version"], 6);
    let text = serde_json::to_string(&wire).unwrap();
    assert!(!text.contains("version_no"));
    let p = &wire["components"][0]["pricing"]["value"];
    assert_eq!(p["schema_version"], 4);
    assert!(p["schedule_id"].is_null());
    assert!(
        p["pricing_canonical"]
            .as_str()
            .unwrap()
            .contains("tier_mode")
    );
}
#[test]
fn missing_binding_remains_unrated_and_wrong_model_binding_is_rejected() {
    let mut c = context(AccountingMode::ValuationOnly, 101).components()[0].clone();
    c.profile.rate_card_id = None;
    c.pricing = FrozenComponentPricingV2::Unavailable(PricingUnavailableReason::MissingBinding);
    let ctx = RatingContextV6::try_new(REQUEST_ID, PRICING_AT, None, vec![c.clone()]).unwrap();
    let f = rate_cost_fact_v7(&usage(Some(7), Some(3)), &ctx).unwrap();
    assert_eq!(f.status(), CostFactStatusV4::Unrated);
    assert!(f.components()[0].adjusted_amount_picos.is_none());
    c.profile.model_id = 99;
    assert!(RatingContextV6::try_new(REQUEST_ID, PRICING_AT, None, vec![c]).is_err());
}

#[test]
fn new_cost_wire_golden() {
    let c = context(AccountingMode::CostOnly, 101);
    let f = rate_cost_fact_v7(&usage(Some(7), Some(3)), &c).unwrap();
    assert_eq!(f.components()[0].adjusted_amount_picos, Some(7));
    assert_eq!(
        serde_json::to_value(&f).unwrap(),
        serde_json::from_str::<serde_json::Value>(include_str!(
            "../goldens/v7-price-calculation.json"
        ))
        .unwrap()
    );
}

#[test]
fn host_and_tool_tier_totals_are_independent_for_all_sixteen_modes() {
    use crate::usage::v2::{
        IMAGE_OUTPUT_FINAL, RequestUsageObservation, UsageAccountingRole,
        UsageComponentObservation, UsageFactFinality, UsageObservationSemantics,
        UsageProducerProfileV2, UsageQuantitySource,
    };
    let host = identity();
    let tool = UsageComponentIdentity::new(
        2,
        UsageComponentRole::HostedImageTool,
        BillingScene::HostedImageTool,
        10,
        40,
        41,
        "tool",
        "tool-native",
    )
    .unwrap();
    let mut usage = RequestUsageObservation::default();
    for (identity, producer, total) in [
        (
            host.clone(),
            UsageProducerProfileV2::OpenAiConversation,
            100,
        ),
        (tool.clone(), UsageProducerProfileV2::HostedImageTool, 10),
    ] {
        let mut o = UsageComponentObservation::new(identity.clone(), producer).unwrap();
        for (key, n, role) in [
            (
                crate::usage::v2::TOKEN_INPUT_TOTAL,
                total,
                UsageAccountingRole::Detail,
            ),
            (
                if identity.role == UsageComponentRole::Primary {
                    TOKEN_INPUT_STANDARD
                } else {
                    IMAGE_OUTPUT_FINAL
                },
                if identity.role == UsageComponentRole::Primary {
                    100
                } else {
                    1
                },
                UsageAccountingRole::Chargeable,
            ),
        ] {
            o.observe_quantity(
                key,
                n,
                UsageQuantitySource::ProviderReported,
                role,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        }
        if identity.role == UsageComponentRole::Primary {
            o.observe_quantity(
                TOKEN_OUTPUT_STANDARD,
                0,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        }
        o.observe_terminal();
        usage.add_component(o).unwrap();
    }
    let usage = usage.freeze(UsageFactFinality::Final).unwrap();
    let make = |i: &UsageComponentIdentity, mode: AccountingMode| {
        let key = if i.role == UsageComponentRole::Primary {
            TOKEN_INPUT_STANDARD
        } else {
            IMAGE_OUTPUT_FINAL
        };
        let items = |n| {
            vec![PriceItemV2 {
                selector: PriceSelectorV2::Usage { key },
                unit_price: UnitPriceV2::Flat {
                    amount_picos: n,
                    pricing_quantity: 1,
                },
                charge_trigger: None,
            }]
        };
        let mut base = items(100);
        let mut tier = items(1);
        if i.role == UsageComponentRole::Primary {
            for band in [&mut base, &mut tier] {
                band.push(PriceItemV2 {
                    selector: PriceSelectorV2::Usage {
                        key: TOKEN_OUTPUT_STANDARD,
                    },
                    unit_price: UnitPriceV2::Flat {
                        amount_picos: 0,
                        pricing_quantity: 1,
                    },
                    charge_trigger: None,
                });
            }
        }
        let pricing = ValidatedPricingPayloadV4::try_new(
            i.scene,
            None,
            PricingPayloadV4 {
                standard: Some(PriceProfileV4 {
                    tier_mode: TierModeV4::InputTotalTokens,
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: base,
                    },
                    tiers: vec![PriceBandV2 {
                        min_basis_quantity: 50,
                        items: tier,
                    }],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let card_id = i64::from(i.component_id) * 100;
        ComponentRatingContextV6 {
            identity: i.clone(),
            profile: FrozenAccountingProfileV1 {
                profile_id: card_id + 30,
                profile_version_id: card_id + 31,
                model_id: i.model_id,
                scene: i.scene,
                accounting_mode: mode,
                rate_card_id: Some(card_id),
            },
            pricing: FrozenComponentPricingV2::Ready(FrozenValuationPriceV2 {
                rate_card: FrozenRateCardV4::try_new(
                    card_id,
                    card_id + 1,
                    0,
                    currency(),
                    pricing,
                    None,
                    i.scene,
                    PRICING_AT,
                )
                .unwrap(),
                adjustment: None,
                dispatch_price_issues: vec![],
            }),
            wallet_fx: mode
                .requires_wallet()
                .then(|| FrozenFxConversionV2::identity(currency())),
        }
    };
    for primary in AccountingMode::ALL {
        for secondary in AccountingMode::ALL {
            let needs = primary.requires_wallet() || secondary.requires_wallet();
            let ctx = RatingContextV6::try_new(
                REQUEST_ID,
                PRICING_AT,
                needs.then(currency),
                vec![make(&tool, secondary), make(&host, primary)],
            )
            .unwrap();
            let cost = rate_cost_fact_v7(&usage, &ctx).unwrap();
            assert_eq!(cost.components()[0].adjusted_amount_picos, Some(100));
            assert_eq!(cost.components()[1].adjusted_amount_picos, Some(100));
            assert_eq!(cost.original_currency_subtotals()[0].amount_picos, 200);
            assert_eq!(cost.status(), CostFactStatusV4::Rated);
        }
    }
}
fn calendar(root: i64, version: i64) -> PricingScheduleVersionV2 {
    use crate::cost::pricing_schedule::{
        BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingSchedulePayloadV1,
        ValidatedPricingScheduleV1,
    };
    let content = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "daily".into(),
            name: "Daily".into(),
            day_kind: BaseDayKindV1::EveryDay,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 0,
                end_minute: 60,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    PricingScheduleVersionV2 {
        id: version,
        schedule_id: root,
        effective_from: 0,
        created_at: 0,
        cancelled_at: None,
        cancellation_reason: None,
        schema_version: 1,
        canonical_payload: content.canonical().into(),
        payload_digest: content.digest(),
    }
}
#[test]
fn schedule_actual_versions_and_binding_change_digest_with_identical_selected_prices() {
    use crate::cost::rate_card::v4::ScheduledPricingV4;
    let standard = price(101).profile().clone();
    let payload = PricingPayloadV4 {
        standard: None,
        scheduled: Some(ScheduledPricingV4 {
            default_profile: standard.clone(),
            alternate_profile: standard,
        }),
    };
    let mut input_digests = BTreeSet::new();
    for (root, version) in [(10, 11), (10, 12), (20, 21)] {
        let schedule = calendar(root, version);
        let pricing = ValidatedPricingPayloadV4::try_new(
            BillingScene::Conversation,
            Some(root),
            payload.clone(),
        )
        .unwrap();
        let price = FrozenValuationPriceV2 {
            rate_card: FrozenRateCardV4::try_new(
                100,
                101,
                0,
                currency(),
                pricing,
                Some(&schedule),
                BillingScene::Conversation,
                PRICING_AT,
            )
            .unwrap(),
            adjustment: None,
            dispatch_price_issues: vec![],
        };
        let mut c = context(AccountingMode::CostOnly, 101).components()[0].clone();
        c.pricing = FrozenComponentPricingV2::Ready(price);
        let context = RatingContextV6::try_new(REQUEST_ID, PRICING_AT, None, vec![c]).unwrap();
        let f = rate_cost_fact_v7(&usage(Some(7), Some(3)), &context).unwrap();
        assert_eq!(f.components()[0].adjusted_amount_picos, Some(7));
        assert_eq!(
            f.components()[0].schedule.as_ref().unwrap().version_id,
            version
        );
        input_digests.insert(f.input_digest().to_owned());
    }
    assert_eq!(input_digests.len(), 3);
}
