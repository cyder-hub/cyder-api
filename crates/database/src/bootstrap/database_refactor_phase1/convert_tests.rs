use super::*;
use cyder_domain::{
    cost::rate_card::ChargeTrigger,
    usage::v2::{IMAGE_OUTPUT_FINAL, TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD},
};

fn profile(basis: Option<UsageQuantityKey>) -> PriceProfileV2 {
    let band = |min, amount| PriceBandV2 {
        min_basis_quantity: min,
        items: vec![PriceItemV2 {
            selector: PriceSelectorV2::RequestCount,
            unit_price: UnitPriceV2::Flat {
                amount_picos: amount,
                pricing_quantity: 1_000_000,
            },
            charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
        }],
    };
    PriceProfileV2 {
        tier_basis: basis,
        base: band(0, 9_007_199_254_740_993),
        tiers: if basis.is_some() {
            vec![band(100, 80), band(1000, 50)]
        } else {
            vec![]
        },
    }
}
fn old(p: PriceProfileV2) -> ValidatedPricingPayloadV3 {
    ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: Some(p),
            scheduled: None,
        },
    )
    .unwrap()
}
fn retained(pricing: &ValidatedPricingPayloadV3) -> ValidatedPricingPayloadV4 {
    match convert_v3(
        BillingScene::Conversation,
        pricing.canonical(),
        pricing.digest(),
    )
    .unwrap()
    {
        PriceConversion::Retained(v) => v,
        _ => panic!("compatible V3 must be retained"),
    }
}

#[test]
fn v2_is_always_discarded_and_unknown_versions_are_errors() {
    assert_eq!(format_policy(2).unwrap(), FormatPolicy::DiscardV2);
    assert_eq!(format_policy(3).unwrap(), FormatPolicy::ReconstructV3);
    for unknown in [-1, 0, 1, 4, 99] {
        assert!(format_policy(unknown).is_err());
    }
}

#[test]
fn standard_and_input_total_preserve_all_bands_prices_and_boundary_selection() {
    for basis in [None, Some(TOKEN_INPUT_TOTAL)] {
        let pricing = old(profile(basis));
        let converted = retained(&pricing);
        assert_eq!(
            converted.payload().standard.as_ref().unwrap().base,
            pricing.payload().standard.as_ref().unwrap().base
        );
        assert_eq!(
            converted.payload().standard.as_ref().unwrap().tiers,
            pricing.payload().standard.as_ref().unwrap().tiers
        );
        assert_ne!(converted.digest(), pricing.digest());
        assert_eq!(converted.schedule_id(), None);
        let legacy = pricing.selected_v2_standard_pricing(None).unwrap();
        for quantity in [
            None,
            Some(0),
            Some(99),
            Some(100),
            Some(999),
            Some(1000),
            Some(i64::MAX as u64),
            Some(u64::MAX),
        ] {
            assert_eq!(
                legacy.select_price(0, PriceSelectorV2::RequestCount, quantity, None),
                converted.payload().standard.as_ref().unwrap().select_price(
                    PriceSelectorV2::RequestCount,
                    quantity,
                    None
                )
            );
        }
    }
}

#[test]
fn output_and_input_subdimension_tiers_are_discarded_without_reinterpretation() {
    for basis in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
        let pricing = old(profile(Some(basis)));
        assert_eq!(
            convert_v3(
                BillingScene::Conversation,
                pricing.canonical(),
                pricing.digest()
            )
            .unwrap(),
            PriceConversion::Discarded(DiscardReason::UnsupportedTierBasis)
        );
    }
}

#[test]
fn scheduled_branches_keep_binding_and_reject_the_whole_special_version() {
    for basis in [None, Some(TOKEN_INPUT_TOTAL), Some(TOKEN_OUTPUT_STANDARD)] {
        let p = profile(basis);
        let old = ValidatedPricingPayloadV3::try_new(
            BillingScene::Conversation,
            PricingPayloadV3 {
                standard: None,
                scheduled: Some(ScheduledPricingV3 {
                    default_profile: p.clone(),
                    alternate_profile: p,
                    schedule_id: 42,
                }),
            },
        )
        .unwrap();
        if basis == Some(TOKEN_OUTPUT_STANDARD) {
            assert_eq!(
                convert_v3(BillingScene::Conversation, old.canonical(), old.digest()).unwrap(),
                PriceConversion::Discarded(DiscardReason::UnsupportedTierBasis)
            );
        } else {
            let new = retained(&old);
            assert_eq!(new.schedule_id(), Some(42));
            assert!(!new.canonical().contains("schedule_id"));
            for matched in [true, false] {
                let legacy = old.selected_v2_standard_pricing(Some(matched)).unwrap();
                assert_eq!(
                    legacy.select_price(0, PriceSelectorV2::RequestCount, Some(100), None),
                    new.selected_profile(Some(matched)).unwrap().1.select_price(
                        PriceSelectorV2::RequestCount,
                        Some(100),
                        None
                    )
                );
            }
        }
    }
}

#[test]
fn invalid_content_and_hash_fail_even_if_semantics_would_be_discarded() {
    for basis in [None, Some(TOKEN_OUTPUT_STANDARD)] {
        let pricing = old(profile(basis));
        assert!(
            convert_v3(
                BillingScene::Conversation,
                pricing.canonical(),
                ContentDigest::try_from_slice(&[0; 32]).unwrap()
            )
            .is_err()
        );
        assert!(convert_v3(BillingScene::Conversation, "{}", pricing.digest()).is_err());
    }
}

#[test]
fn image_spec_rows_default_and_integer_amounts_are_preserved_exactly() {
    let mut p = profile(None);
    p.base.items = vec![PriceItemV2 {
        selector: PriceSelectorV2::Usage {
            key: IMAGE_OUTPUT_FINAL,
        },
        unit_price: UnitPriceV2::SpecTable {
            pricing_quantity: 3,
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
                amount_picos: 9_007_199_254_740_993,
            }],
            unmatched_spec_default_price: Some(i64::MAX),
        },
        charge_trigger: None,
    }];
    let pricing = old(p);
    assert_eq!(
        retained(&pricing).payload().standard.as_ref().unwrap().base,
        pricing.payload().standard.as_ref().unwrap().base
    );
}
