use super::*;
use crate::{
    cost::{
        pricing_schedule::{
            BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingSchedulePayloadV1,
            ValidatedPricingScheduleV1, v2::PricingScheduleVersionV2,
        },
        rate_card::{
            ChargeTrigger, CurrencyCode,
            v2::{ImageSpecDimensionsV2, ImageSpecPriceRowV2, PriceItemV2},
        },
        rating::v7::{FrozenRateCardV4, FrozenScheduleSelectionV2, RatingV7Error},
    },
    usage::v2::{
        IMAGE_OUTPUT_FINAL, ImageSpecSource, ImageSpecValue, TOKEN_INPUT_STANDARD,
        TOKEN_OUTPUT_STANDARD,
    },
};
use serde_json::json;

fn flat(amount: i64) -> PriceItemV2 {
    PriceItemV2 {
        selector: PriceSelectorV2::RequestCount,
        unit_price: UnitPriceV2::Flat {
            amount_picos: amount,
            pricing_quantity: 1_000_000,
        },
        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
    }
}
fn profile() -> PriceProfileV4 {
    PriceProfileV4 {
        tier_mode: TierModeV4::None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![flat(9_007_199_254_740_993)],
        },
        tiers: vec![],
    }
}
fn standard(profile: PriceProfileV4) -> PricingPayloadV4 {
    PricingPayloadV4 {
        standard: Some(profile),
        scheduled: None,
    }
}
fn validated(payload: PricingPayloadV4, schedule_id: Option<i64>) -> ValidatedPricingPayloadV4 {
    ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, schedule_id, payload).unwrap()
}
fn tiered() -> PriceProfileV4 {
    PriceProfileV4 {
        tier_mode: TierModeV4::InputTotalTokens,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![flat(100)],
        },
        tiers: vec![
            PriceBandV2 {
                min_basis_quantity: 100,
                items: vec![flat(80)],
            },
            PriceBandV2 {
                min_basis_quantity: 1000,
                items: vec![flat(60)],
            },
        ],
    }
}

#[test]
fn canonical_envelope_has_fixed_golden_and_preserves_integer_precision() {
    let pricing = validated(standard(profile()), None);
    assert_eq!(
        pricing.canonical(),
        r#"{"scheduled":null,"standard":{"base":{"items":[{"charge_trigger":"UPSTREAM_DISPATCHED","selector":{"kind":"REQUEST_COUNT"},"unit_price":{"amount_picos":9007199254740993,"mode":"FLAT","pricing_quantity":1000000}}],"min_basis_quantity":0},"tier_mode":"NONE","tiers":[]}}"#
    );
    assert_eq!(
        ValidatedPricingPayloadV4::decode(
            BillingScene::Conversation,
            4,
            None,
            pricing.canonical(),
            pricing.digest()
        )
        .unwrap(),
        pricing
    );
    assert_eq!(
        pricing.digest().to_hex(),
        "093a90feeab81d190084be3c329d5d1d0eab9dcfb9c324cfcc6abe2afd670d5c"
    );
    let wire = serde_json::to_value(pricing.payload()).unwrap();
    assert_eq!(
        wire["standard"]["base"]["items"][0]["unit_price"]["amount_picos"],
        json!(9_007_199_254_740_993i64)
    );
}

#[test]
fn canonical_item_order_and_object_order_are_independent() {
    let mut p = profile();
    for key in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
        p.base.items.push(PriceItemV2 {
            selector: PriceSelectorV2::Usage { key },
            unit_price: UnitPriceV2::Flat {
                amount_picos: 123,
                pricing_quantity: 999,
            },
            charge_trigger: None,
        });
    }
    let first = validated(standard(p.clone()), None);
    p.base.items.reverse();
    let second = validated(standard(p), None);
    assert_eq!(first.canonical(), second.canonical());
    assert_eq!(first.digest(), second.digest());
    let formatted = serde_json::to_string_pretty(first.payload()).unwrap();
    assert_eq!(
        ValidatedPricingPayloadV4::from_json(BillingScene::Conversation, None, &formatted).unwrap(),
        first
    );
    assert_eq!(
        ValidatedPricingPayloadV4::decode(
            BillingScene::Conversation,
            4,
            None,
            &formatted,
            first.digest()
        ),
        Err(RateCardV4Error::DigestMismatch)
    );
}

#[test]
fn schedule_binding_is_separate_and_changes_digest_without_changing_payload() {
    let payload = PricingPayloadV4 {
        standard: None,
        scheduled: Some(ScheduledPricingV4 {
            default_profile: profile(),
            alternate_profile: profile(),
        }),
    };
    let first = validated(payload.clone(), Some(10));
    let second = validated(payload, Some(11));
    assert_eq!(first.canonical(), second.canonical());
    assert_ne!(first.digest(), second.digest());
    assert!(!first.canonical().contains("schedule_id"));
    assert_eq!(
        ValidatedPricingPayloadV4::decode(
            BillingScene::Conversation,
            4,
            Some(11),
            first.canonical(),
            first.digest()
        ),
        Err(RateCardV4Error::DigestMismatch)
    );
    assert_eq!(
        first.selected_profile(Some(true)).unwrap().0,
        SelectedPriceProfileV4::PeriodicAlternate
    );
    assert_eq!(
        first.selected_profile(Some(false)).unwrap().0,
        SelectedPriceProfileV4::PeriodicDefault
    );
    assert!(first.selected_profile(None).is_err());
}

#[test]
fn branch_and_external_binding_must_agree() {
    assert!(
        ValidatedPricingPayloadV4::try_new(
            BillingScene::Conversation,
            Some(1),
            standard(profile())
        )
        .is_err()
    );
    for id in [None, Some(0), Some(-1)] {
        assert!(
            ValidatedPricingPayloadV4::try_new(
                BillingScene::Conversation,
                id,
                PricingPayloadV4 {
                    standard: None,
                    scheduled: Some(ScheduledPricingV4 {
                        default_profile: profile(),
                        alternate_profile: profile()
                    })
                }
            )
            .is_err()
        );
    }
    for payload in [
        PricingPayloadV4 {
            standard: None,
            scheduled: None,
        },
        PricingPayloadV4 {
            standard: Some(profile()),
            scheduled: Some(ScheduledPricingV4 {
                default_profile: profile(),
                alternate_profile: profile(),
            }),
        },
    ] {
        assert!(
            ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, None, payload).is_err()
        );
    }
}

#[test]
fn only_closed_v4_fields_and_version_are_accepted() {
    let pricing = validated(standard(profile()), None);
    for field in ["tier_basis", "windows", "schedule_id", "output_tiers"] {
        let mut wire = serde_json::to_value(pricing.payload()).unwrap();
        wire["standard"][field] = json!(1);
        assert!(
            ValidatedPricingPayloadV4::from_json(
                BillingScene::Conversation,
                None,
                &wire.to_string()
            )
            .is_err()
        );
    }
    let unknown = pricing.canonical().replace("NONE", "OUTPUT_TOTAL_TOKENS");
    assert!(
        ValidatedPricingPayloadV4::from_json(BillingScene::Conversation, None, &unknown).is_err()
    );
    let duplicate = pricing.canonical().replacen(
        "\"tier_mode\":\"NONE\"",
        "\"tier_mode\":\"NONE\",\"tier_mode\":\"NONE\"",
        1,
    );
    assert!(
        ValidatedPricingPayloadV4::from_json(BillingScene::Conversation, None, &duplicate).is_err()
    );
    assert_eq!(
        ValidatedPricingPayloadV4::decode(
            BillingScene::Conversation,
            3,
            None,
            pricing.canonical(),
            pricing.digest()
        ),
        Err(RateCardV4Error::UnsupportedVersion)
    );
}

#[test]
fn whole_usage_thresholds_are_inclusive_and_unknown_or_overflow_never_use_base() {
    let pricing = validated(standard(tiered()), None);
    let p = pricing.payload().standard.as_ref().unwrap();
    for (quantity, amount) in [
        (0, 100),
        (99, 100),
        (100, 80),
        (999, 80),
        (1000, 60),
        (1001, 60),
        (i64::MAX as u64, 60),
    ] {
        let selected = p
            .select_price(PriceSelectorV2::RequestCount, Some(quantity), None)
            .unwrap();
        assert_eq!(selected.amount_picos, amount);
        assert_eq!(selected.pricing_quantity, 1_000_000);
    }
    for total in [None, Some(u64::MAX), Some(i64::MAX as u64 + 1)] {
        assert_eq!(
            p.select_band(total),
            Err(PriceSelectionError::UnknownTierBasis)
        );
    }
    assert!(profile().select_band(None).is_ok());
}

#[test]
fn invalid_thresholds_and_none_with_tiers_are_rejected_before_normalization() {
    let mut none = tiered();
    none.tier_mode = TierModeV4::None;
    assert!(
        ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, None, standard(none))
            .is_err()
    );
    for thresholds in [[0, 100], [-1, 100], [100, 100], [1000, 100]] {
        let mut p = tiered();
        for (tier, min) in p.tiers.iter_mut().zip(thresholds) {
            tier.min_basis_quantity = min;
        }
        assert_eq!(
            ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, None, standard(p)),
            Err(RateCardV4Error::InvalidProfile)
        );
    }
}

fn spec_profile(rows: usize) -> PriceProfileV4 {
    PriceProfileV4 {
        tier_mode: TierModeV4::None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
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
                    rows: (1..=rows)
                        .map(|size| ImageSpecPriceRowV2 {
                            spec: ImageSpecKeyV2 {
                                width: Some(size as u32),
                                height: Some(size as u32),
                                resolution_tier: None,
                                quality: None,
                            },
                            amount_picos: size as i64,
                        })
                        .collect(),
                    unmatched_spec_default_price: Some(500),
                },
                charge_trigger: None,
            }],
        },
        tiers: vec![],
    }
}

#[test]
fn image_spec_prices_and_dispatch_source_semantics_are_preserved() {
    let pricing = validated(standard(spec_profile(2)), None);
    let p = pricing.payload().standard.as_ref().unwrap();
    let image = |size, source| ImageSpec {
        width: Some(ImageSpecValue {
            value: size,
            source,
        }),
        height: Some(ImageSpecValue {
            value: size,
            source,
        }),
        ..Default::default()
    };
    assert_eq!(
        p.select_price(
            PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL
            },
            None,
            Some(&image(2, ImageSpecSource::ProviderReported))
        )
        .unwrap()
        .amount_picos,
        2
    );
    let default = p
        .select_price(
            PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL,
            },
            None,
            Some(&image(3, ImageSpecSource::DecodedHeader)),
        )
        .unwrap();
    assert_eq!(default.amount_picos, 500);
    assert_eq!(
        default.source,
        SelectedUnitPriceSourceV2::UnmatchedSpecDefault
    );
    assert_eq!(
        p.select_price(
            PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL
            },
            None,
            Some(&image(1, ImageSpecSource::RequestDeclared))
        ),
        Err(PriceSelectionError::UnknownSpec)
    );
    assert_eq!(
        p.select_price_for_dispatch(
            PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL
            },
            None,
            Some(&image(1, ImageSpecSource::RequestDeclared))
        )
        .unwrap()
        .amount_picos,
        1
    );
}

#[test]
fn per_band_per_item_per_payload_and_byte_limits_are_enforced() {
    let mut p = profile();
    p.base.items = vec![flat(1); 33];
    assert_eq!(
        ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, None, standard(p)),
        Err(RateCardV4Error::PayloadTooLarge)
    );
    let mut p = tiered();
    p.tiers = (1..=32)
        .map(|min| PriceBandV2 {
            min_basis_quantity: min,
            items: vec![flat(1)],
        })
        .collect();
    validated(standard(p.clone()), None);
    p.tiers.push(PriceBandV2 {
        min_basis_quantity: 33,
        items: vec![flat(1)],
    });
    assert_eq!(
        ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, None, standard(p)),
        Err(RateCardV4Error::PayloadTooLarge)
    );
    assert_eq!(
        ValidatedPricingPayloadV4::try_new(
            BillingScene::Conversation,
            None,
            standard(spec_profile(129))
        ),
        Err(RateCardV4Error::PayloadTooLarge)
    );
    let mut p = spec_profile(128);
    p.tier_mode = TierModeV4::InputTotalTokens;
    p.tiers = (1..=3)
        .map(|min| PriceBandV2 {
            min_basis_quantity: min,
            items: p.base.items.clone(),
        })
        .collect();
    validated(standard(p.clone()), None);
    p.tiers.push(PriceBandV2 {
        min_basis_quantity: 4,
        items: p.base.items.clone(),
    });
    assert_eq!(
        ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, None, standard(p)),
        Err(RateCardV4Error::PayloadTooLarge)
    );
    assert_eq!(
        ValidatedPricingPayloadV4::from_json(
            BillingScene::Conversation,
            None,
            &" ".repeat(MAX_PRICING_V4_PAYLOAD_BYTES + 1)
        ),
        Err(RateCardV4Error::PayloadTooLarge)
    );
}

#[test]
fn scheduled_shape_and_combined_spec_budget_are_enforced() {
    let mut other = profile();
    if let UnitPriceV2::Flat {
        ref mut pricing_quantity,
        ..
    } = other.base.items[0].unit_price
    {
        *pricing_quantity = 1;
    }
    let payload = PricingPayloadV4 {
        standard: None,
        scheduled: Some(ScheduledPricingV4 {
            default_profile: profile(),
            alternate_profile: other,
        }),
    };
    assert_eq!(
        ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, Some(1), payload),
        Err(RateCardV4Error::InvalidSchedule)
    );
    let mut p = spec_profile(128);
    p.tier_mode = TierModeV4::InputTotalTokens;
    p.tiers = vec![PriceBandV2 {
        min_basis_quantity: 100,
        items: p.base.items.clone(),
    }];
    validated(
        PricingPayloadV4 {
            standard: None,
            scheduled: Some(ScheduledPricingV4 {
                default_profile: p.clone(),
                alternate_profile: p.clone(),
            }),
        },
        Some(1),
    );
    p.tiers.push(PriceBandV2 {
        min_basis_quantity: 200,
        items: p.base.items.clone(),
    });
    assert_eq!(
        ValidatedPricingPayloadV4::try_new(
            BillingScene::Conversation,
            Some(1),
            PricingPayloadV4 {
                standard: None,
                scheduled: Some(ScheduledPricingV4 {
                    default_profile: p.clone(),
                    alternate_profile: p
                })
            }
        ),
        Err(RateCardV4Error::PayloadTooLarge)
    );
}

fn schedule() -> PricingScheduleVersionV2 {
    let p = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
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
        id: 11,
        schedule_id: 10,
        effective_from: 0,
        created_at: 0,
        cancelled_at: None,
        cancellation_reason: None,
        schema_version: 1,
        canonical_payload: p.canonical().into(),
        payload_digest: p.digest(),
    }
}

#[test]
fn frozen_schedule_keeps_actual_identity_time_hash_and_half_open_match_without_counter() {
    let version = schedule();
    let first = FrozenScheduleSelectionV2::from_version(&version, 60_000).unwrap();
    assert_eq!(
        (
            first.schedule_id,
            first.version_id,
            first.effective_from,
            first.pricing_at
        ),
        (10, 11, 0, 60_000)
    );
    assert!(first.matched);
    assert_eq!(first.digest, version.payload_digest.to_hex());
    let wire = serde_json::to_value(&first).unwrap();
    assert!(wire.get("version_no").is_none());
    assert!(
        !FrozenScheduleSelectionV2::from_version(&version, 3_600_000)
            .unwrap()
            .matched
    );
    assert!(FrozenScheduleSelectionV2::from_version(&version, -1).is_err());
    let mut corrupt = version.clone();
    corrupt.payload_digest = ContentDigest::try_from_slice(&[0; 32]).unwrap();
    assert!(FrozenScheduleSelectionV2::from_version(&corrupt, 60_000).is_err());
    let mut future = version.clone();
    future.effective_from = 60_001;
    assert!(FrozenScheduleSelectionV2::from_version(&future, 60_000).is_err());
    future.cancelled_at = Some(1);
    future.cancellation_reason = Some("cancelled".into());
    assert!(FrozenScheduleSelectionV2::from_version(&future, 60_002).is_err());
}

#[test]
fn frozen_price_rejects_wrong_calendar_scene_and_identity() {
    let version = schedule();
    let pricing = validated(
        PricingPayloadV4 {
            standard: None,
            scheduled: Some(ScheduledPricingV4 {
                default_profile: profile(),
                alternate_profile: profile(),
            }),
        },
        Some(10),
    );
    let card = FrozenRateCardV4::try_new(
        1,
        2,
        0,
        CurrencyCode::parse("USD").unwrap(),
        pricing.clone(),
        Some(&version),
        BillingScene::Conversation,
        60_000,
    )
    .unwrap();
    assert_eq!(
        card.selected_profile(),
        SelectedPriceProfileV4::PeriodicAlternate
    );
    let mut wrong = version.clone();
    wrong.schedule_id = 12;
    assert_eq!(
        FrozenRateCardV4::try_new(
            1,
            2,
            0,
            CurrencyCode::parse("USD").unwrap(),
            pricing.clone(),
            Some(&wrong),
            BillingScene::Conversation,
            60_000
        ),
        Err(RatingV7Error::InvalidSchedule)
    );
    assert!(
        FrozenRateCardV4::try_new(
            1,
            2,
            0,
            CurrencyCode::parse("USD").unwrap(),
            pricing.clone(),
            None,
            BillingScene::Conversation,
            60_000
        )
        .is_err()
    );
    assert!(
        FrozenRateCardV4::try_new(
            0,
            2,
            0,
            CurrencyCode::parse("USD").unwrap(),
            pricing.clone(),
            Some(&version),
            BillingScene::Conversation,
            60_000
        )
        .is_err()
    );
    assert!(
        FrozenRateCardV4::try_new(
            1,
            2,
            0,
            CurrencyCode::parse("USD").unwrap(),
            pricing,
            Some(&version),
            BillingScene::Embedding,
            60_000
        )
        .is_err()
    );
}
