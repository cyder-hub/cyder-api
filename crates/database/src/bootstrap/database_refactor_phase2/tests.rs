use super::*;
use cyder_domain::{
    cost::rate_card::{
        v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
        v4::*,
    },
    model::BillingScene,
    usage::v2::TOKEN_INPUT_STANDARD,
};
use std::collections::BTreeSet;

fn price(basis: i64) -> ValidatedPricingPayloadV4 {
    ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV4 {
            standard: Some(PriceProfileV4 {
                tier_mode: TierModeV4::None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV2 {
                        selector: PriceSelectorV2::Usage {
                            key: TOKEN_INPUT_STANDARD,
                        },
                        unit_price: UnitPriceV2::Flat {
                            amount_picos: 123_456,
                            pricing_quantity: basis,
                        },
                        charge_trigger: None,
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap()
}

fn remove_bases(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(o) => {
            o.remove("pricing_quantity");
            for v in o.values_mut() {
                remove_bases(v);
            }
        }
        serde_json::Value::Array(a) => {
            for v in a {
                remove_bases(v)
            }
        }
        _ => {}
    }
}
#[test]
fn phase2_v5_keeps_both_calendar_profiles_tiers_and_all_prices_exactly() {
    let mut p = price(1_000_000).payload().standard.clone().unwrap();
    p.tier_mode = TierModeV4::InputTotalTokens;
    let mut band = p.base.clone();
    band.min_basis_quantity = 100;
    if let UnitPriceV2::Flat { amount_picos, .. } = &mut band.items[0].unit_price {
        *amount_picos = 71;
    }
    p.tiers.push(band);
    let mut alternate = p.clone();
    if let UnitPriceV2::Flat { amount_picos, .. } = &mut alternate.base.items[0].unit_price {
        *amount_picos = 99;
    }
    let old = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        Some(12),
        PricingPayloadV4 {
            standard: None,
            scheduled: Some(ScheduledPricingV4 {
                default_profile: p,
                alternate_profile: alternate,
            }),
        },
    )
    .unwrap();
    let new = convert::convert_v4(
        17,
        23,
        BillingScene::Conversation,
        4,
        Some(12),
        old.canonical(),
        old.digest().as_bytes(),
    )
    .unwrap();
    let mut expected: serde_json::Value = serde_json::from_str(old.canonical()).unwrap();
    remove_bases(&mut expected);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(new.canonical()).unwrap(),
        expected
    );
    assert_eq!(new.schedule_id(), Some(12));
}
#[test]
fn phase2_image_spec_and_request_units_require_one_and_keep_unmatched_prices() {
    use cyder_domain::{
        cost::rate_card::{
            ChargeTrigger,
            v2::{ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2},
        },
        usage::v2::IMAGE_OUTPUT_FINAL,
    };
    for (scene, selector, unit, trigger) in [
        (
            BillingScene::ImageGeneration,
            PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL,
            },
            UnitPriceV2::SpecTable {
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
                    amount_picos: 7,
                }],
                unmatched_spec_default_price: Some(11),
            },
            None,
        ),
        (
            BillingScene::Conversation,
            PriceSelectorV2::RequestCount,
            UnitPriceV2::Flat {
                amount_picos: 3,
                pricing_quantity: 1,
            },
            Some(ChargeTrigger::UpstreamDispatched),
        ),
    ] {
        let make = |unit_price| {
            ValidatedPricingPayloadV4::try_new(
                scene,
                None,
                PricingPayloadV4 {
                    standard: Some(PriceProfileV4 {
                        tier_mode: TierModeV4::None,
                        base: PriceBandV2 {
                            min_basis_quantity: 0,
                            items: vec![PriceItemV2 {
                                selector,
                                unit_price,
                                charge_trigger: trigger,
                            }],
                        },
                        tiers: vec![],
                    }),
                    scheduled: None,
                },
            )
            .unwrap()
        };
        let old = make(unit.clone());
        let new = convert::convert_v4(
            17,
            23,
            scene,
            4,
            None,
            old.canonical(),
            old.digest().as_bytes(),
        )
        .unwrap();
        let mut expected: serde_json::Value = serde_json::from_str(old.canonical()).unwrap();
        remove_bases(&mut expected);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(new.canonical()).unwrap(),
            expected
        );
        let mut bad = unit;
        match &mut bad {
            UnitPriceV2::Flat {
                pricing_quantity, ..
            }
            | UnitPriceV2::SpecTable {
                pricing_quantity, ..
            } => *pricing_quantity = 2,
        };
        let bad = make(bad);
        assert_eq!(
            convert::convert_v4(
                17,
                23,
                scene,
                4,
                None,
                bad.canonical(),
                bad.digest().as_bytes()
            )
            .unwrap_err()
            .code,
            PreparationCode::NonstandardBasis
        );
    }
}
#[test]
fn phase2_conversion_preserves_price_and_rejects_nonstandard_basis_with_safe_exact_location() {
    let old = price(1_000_000);
    let next = convert::convert_v4(
        17,
        23,
        BillingScene::Conversation,
        4,
        None,
        old.canonical(),
        old.digest().as_bytes(),
    )
    .unwrap();
    assert!(!next.canonical().contains("pricing_quantity"));
    assert!(next.canonical().contains("123456"));
    assert_ne!(next.digest(), old.digest());
    let old = price(1000);
    let e = convert::convert_v4(
        17,
        23,
        BillingScene::Conversation,
        4,
        None,
        old.canonical(),
        old.digest().as_bytes(),
    )
    .unwrap_err();
    assert_eq!(e.code, PreparationCode::NonstandardBasis);
    assert_eq!(e.row_id, Some(23));
    assert_eq!(e.related_id, Some(17));
    assert_eq!(
        e.field,
        "standard.base.items[0].unit_price.pricing_quantity"
    );
    let e = convert::convert_v4(
        17,
        23,
        BillingScene::Conversation,
        4,
        None,
        "SECRET_SENTINEL",
        &[0; 32],
    )
    .unwrap_err();
    assert_eq!(e.code, PreparationCode::InvalidDigest);
    assert!(!e.to_string().contains("SECRET_SENTINEL"));
}
#[test]
fn phase2_reset_and_target_columns_match_independent_manifest_without_phase1_adjustment_reset() {
    let m: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/database_refactor_phase2/target-manifest.json"
    ))
    .unwrap();
    for (key, actual) in [
        ("cleared_tables", schema_contract::RESET_TABLES),
        ("removed_tables", schema_contract::REMOVED_TABLES),
        ("added_tables", schema_contract::ADDED_TABLES),
    ] {
        assert_eq!(
            actual.iter().copied().collect::<BTreeSet<_>>(),
            m[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect()
        );
    }
    for &(table, columns) in schema_contract::TARGET_COLUMNS {
        assert_eq!(
            columns,
            m["tables"][table]["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["name"].as_str().unwrap())
                .collect::<Vec<_>>()
        );
    }
    assert_eq!(schema_contract::RESET_TABLES.len(), 26);
    assert!(!schema_contract::RESET_TABLES.contains(&"pricing_adjustment"));
    assert_eq!(schema_contract::TARGET_COLUMNS.len(), 55);
}
#[test]
fn phase2_cleanup_rejects_external_references_and_cycles_without_expanding_the_whitelist() {
    let edges = vec![
        ("cost_line".into(), "cost_component".into()),
        ("cost_component".into(), "cost_fact".into()),
    ];
    let order = catalog::cleanup_order(edges).unwrap();
    assert_eq!(order.len(), 26);
    assert!(
        order.iter().position(|t| *t == "cost_line")
            < order.iter().position(|t| *t == "cost_component")
    );
    assert_eq!(
        catalog::cleanup_order(vec![("operation_audit".into(), "request_record".into())])
            .unwrap_err()
            .code,
        PreparationCode::UnapprovedReference
    );
    assert_eq!(
        catalog::cleanup_order(vec![
            ("cost_fact".into(), "request_record".into()),
            ("request_record".into(), "cost_fact".into())
        ])
        .unwrap_err()
        .code,
        PreparationCode::DependencyCycle
    );
    assert_eq!(
        next_revision(i64::MAX, "credit_account", 1)
            .unwrap_err()
            .code,
        PreparationCode::Overflow
    );
    assert_eq!(next_revision(0, "credit_account", 1).unwrap(), 1);
}
