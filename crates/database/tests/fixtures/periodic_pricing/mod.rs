//! Retained V2 evidence for the periodic-pricing transition.
//!
//! This fixture uses only the schema that existed before the transition. It can
//! be installed on the current complete migration prefix before a later
//! migration is applied, then checked again after startup upgrades that file.

use chrono::DateTime;
use cyder_database::{TestDatabase, catalog_v2::CatalogV2Repository, runtime::DatabaseRuntime};
use cyder_domain::{
    cost::rate_card::{
        ChargeTrigger, CurrencyCode,
        v2::{
            DaySelectorV2, ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2,
            PRICING_V2_SCHEMA_VERSION, PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2,
            PricingPayloadV2, RateCardAggregateV2, RateCardRootV2, RateCardVersionV2,
            ScheduleWindowV2, ScheduledPricingV2, SpecLabelV2, UnitPriceV2,
            ValidatedPricingPayloadV2,
        },
    },
    model::BillingScene,
    usage::v2::{IMAGE_OUTPUT_FINAL, TOKEN_INPUT_STANDARD},
};

pub const RATE_CARD_ID: i64 = 100;
pub const HISTORICAL_VERSION_ID: i64 = 101;
pub const CURRENT_VERSION_ID: i64 = 102;
pub const FUTURE_VERSION_ID: i64 = 103;
pub const CANCELLED_VERSION_ID: i64 = 104;
pub const TIER_RATE_CARD_ID: i64 = 200;
pub const IMAGE_RATE_CARD_ID: i64 = 300;

/// Install exactly the twelve migration increments that formed the complete
/// pre-transition schema. Keep this list fixed when later increments arrive.
pub fn install_current_sqlite_prefix(db_url: &str) {
    const PREFIX: &[&str] = &[
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-16-090000_r101_channel_baseline/up.sql"
        ),
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-18-090000_r103_channel_policy/up.sql"
        ),
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-19-090000_r102_image_capability/up.sql"
        ),
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-20-090000_rate_card_root_binding/up.sql"
        ),
        include_str!("../../../migrations/sqlite_r102/2026-09-20-100000_r106_r108_channels/up.sql"),
        include_str!("../../../migrations/sqlite_r102/2026-09-21-090000_r104_r107_channels/up.sql"),
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-21-100000_model_billing_profile_defaults/up.sql"
        ),
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-21-110000_request_channel_snapshot_invariants/up.sql"
        ),
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-22-090000_diagnostic_settings/up.sql"
        ),
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-22-100000_request_diagnostic_context/up.sql"
        ),
        include_str!(
            "../../../migrations/sqlite_r102/2026-09-23-100000_diagnostic_template_v2/up.sql"
        ),
        include_str!("../../../migrations/sqlite_r102/2026-09-23-110000_r105_r109_channels/up.sql"),
        "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP); INSERT INTO __diesel_schema_migrations(version) VALUES ('20260916090000'),('20260918090000'),('20260919090000'),('20260920090000'),('20260920100000'),('20260921090000'),('20260921100000'),('20260921110000'),('20260922090000'),('20260922100000'),('20260923100000'),('20260923110000');",
    ];
    TestDatabase::install_unmigrated_sqlite_fixture(db_url, PREFIX);
}

pub fn at(value: &str) -> i64 {
    DateTime::parse_from_rfc3339(value)
        .expect("fixture time should be absolute")
        .timestamp_millis()
}

fn profile(amount_picos: i64) -> PriceProfileV2 {
    PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV2::Flat {
                    amount_picos,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    }
}

fn validated(payload: PricingPayloadV2) -> ValidatedPricingPayloadV2 {
    ValidatedPricingPayloadV2::try_new(BillingScene::Conversation, payload)
        .expect("retained V2 payload should validate")
}

pub fn retained_card() -> RateCardAggregateV2 {
    let standard = validated(PricingPayloadV2 {
        standard: Some(profile(80)),
        scheduled: None,
    });
    let scheduled = validated(PricingPayloadV2 {
        standard: None,
        scheduled: Some(ScheduledPricingV2 {
            default_profile: profile(100),
            alternate_profile: profile(60),
            timezone: "Asia/Shanghai".into(),
            windows: vec![
                ScheduleWindowV2 {
                    day_selector: DaySelectorV2::Weekdays,
                    start_minute: 14 * 60,
                    end_minute: 18 * 60,
                },
                ScheduleWindowV2 {
                    day_selector: DaySelectorV2::Weekdays,
                    start_minute: 9 * 60,
                    end_minute: 12 * 60,
                },
            ],
        }),
    });
    let future = validated(PricingPayloadV2 {
        standard: Some(profile(120)),
        scheduled: None,
    });
    let version =
        |id, version_no, effective_from, pricing: &ValidatedPricingPayloadV2| RateCardVersionV2 {
            id,
            rate_card_id: RATE_CARD_ID,
            version_no,
            effective_from,
            pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
            pricing_payload: pricing.canonical().to_owned(),
            payload_hash: pricing.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: at("2026-08-01T00:00:00Z"),
        };
    let mut cancelled = version(CANCELLED_VERSION_ID, 4, at("2026-10-02T00:00:00Z"), &future);
    cancelled.cancelled_at = Some(at("2026-09-22T00:00:00Z"));
    cancelled.cancellation_reason = Some("retained cancellation".into());
    RateCardAggregateV2 {
        root: RateCardRootV2 {
            id: RATE_CARD_ID,
            name_key: "retained-periodic-v2".into(),
            name: "Retained periodic V2".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            archived_at: None,
            revision: 3,
            created_at: at("2026-08-01T00:00:00Z"),
            updated_at: at("2026-09-22T00:00:00Z"),
        },
        versions: vec![
            version(
                HISTORICAL_VERSION_ID,
                1,
                at("2026-09-01T00:00:00Z"),
                &standard,
            ),
            version(
                CURRENT_VERSION_ID,
                2,
                at("2026-09-20T00:00:00Z"),
                &scheduled,
            ),
            version(FUTURE_VERSION_ID, 3, at("2026-10-01T00:00:00Z"), &future),
            cancelled,
        ],
    }
}

fn single_version_card(
    id: i64,
    scene: BillingScene,
    payload: PricingPayloadV2,
) -> RateCardAggregateV2 {
    let pricing = ValidatedPricingPayloadV2::try_new(scene, payload).unwrap();
    RateCardAggregateV2 {
        root: RateCardRootV2 {
            id,
            name_key: format!("retained-{id}"),
            name: format!("Retained {id}"),
            description: None,
            scene,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: at("2026-08-01T00:00:00Z"),
            updated_at: at("2026-08-01T00:00:00Z"),
        },
        versions: vec![RateCardVersionV2 {
            id: id + 1,
            rate_card_id: id,
            version_no: 1,
            effective_from: at("2026-09-01T00:00:00Z"),
            pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
            pricing_payload: pricing.canonical().to_owned(),
            payload_hash: pricing.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: at("2026-08-01T00:00:00Z"),
        }],
    }
}

pub fn retained_tier_card() -> RateCardAggregateV2 {
    let mut tier_profile = profile(10);
    tier_profile.tier_basis = Some(TOKEN_INPUT_STANDARD);
    tier_profile.tiers = vec![PriceBandV2 {
        min_basis_quantity: 100,
        items: vec![PriceItemV2 {
            selector: PriceSelectorV2::RequestCount,
            unit_price: UnitPriceV2::Flat {
                amount_picos: 8,
                pricing_quantity: 1,
            },
            charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
        }],
    }];
    single_version_card(
        TIER_RATE_CARD_ID,
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: Some(tier_profile),
            scheduled: None,
        },
    )
}

pub fn retained_image_card() -> RateCardAggregateV2 {
    single_version_card(
        IMAGE_RATE_CARD_ID,
        BillingScene::ImageGeneration,
        PricingPayloadV2 {
            standard: Some(PriceProfileV2 {
                tier_basis: None,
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
                                resolution_tier: true,
                                quality: true,
                            },
                            rows: vec![ImageSpecPriceRowV2 {
                                spec: ImageSpecKeyV2 {
                                    width: Some(1024),
                                    height: Some(1024),
                                    resolution_tier: Some(
                                        SpecLabelV2::new("openai.images", "1K").unwrap(),
                                    ),
                                    quality: Some(
                                        SpecLabelV2::new("openai.images", "high").unwrap(),
                                    ),
                                },
                                amount_picos: 25,
                            }],
                            unmatched_spec_default_price: Some(40),
                        },
                        charge_trigger: None,
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
}

pub async fn seed_cards(database: &DatabaseRuntime) {
    CatalogV2Repository::insert_rate_card(database, retained_card(), at("2026-09-23T00:00:00Z"))
        .await
        .expect("retained card should persist");
    for card in [retained_tier_card(), retained_image_card()] {
        CatalogV2Repository::insert_rate_card(database, card, at("2026-09-23T00:00:00Z"))
            .await
            .expect("retained price parameters should persist");
    }
}

pub async fn seed(database: &TestDatabase) {
    seed_cards(&database.runtime()).await;
    database
        .execute_batch(include_str!("retained_finance.sql"))
        .await
        .expect("retained financial graph should persist");
}
