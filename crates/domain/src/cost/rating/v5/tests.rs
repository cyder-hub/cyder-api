use super::*;
use crate::{
    cost::{
        preflight::{FrozenCreditAdmissionV2, FrozenDispatchPricingV4, KnownDispatchPriceFactV3},
        pricing_schedule::{
            BaseDayKindV1, BaseRuleV1, IncludedDateV1, MinuteIntervalV1,
            PRICING_SCHEDULE_SCHEMA_VERSION, PricingSchedulePayloadV1, ValidatedPricingScheduleV1,
        },
        rate_card::{
            ChargeTrigger,
            v2::{
                DaySelectorV2, PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2,
                PricingPayloadV2, ScheduleWindowV2, ScheduledPricingV2, UnitPriceV2,
                ValidatedPricingPayloadV2,
            },
            v3::{PricingPayloadV3, ScheduledPricingV3},
        },
    },
    enums::CreditAccountStatus,
    model::BillingScene,
    usage::v2::{
        RequestUsageObservation, TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD, UsageAccountingRole,
        UsageComponentObservation, UsageComponentRole, UsageFactFinality,
        UsageObservationSemantics, UsageProducerProfileV2, UsageQuantitySource,
    },
};
use chrono::DateTime;

fn at(value: &str) -> i64 {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_millis()
}
fn currency() -> CurrencyCode {
    CurrencyCode::parse("USD").unwrap()
}

fn profile(amount: i64) -> PriceProfileV2 {
    PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV2::Flat {
                    amount_picos: amount,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    }
}

fn identity() -> UsageComponentIdentity {
    UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        1,
        10,
        11,
        "model",
        "upstream",
    )
    .unwrap()
}

fn usage() -> RequestUsageFact {
    let mut component =
        UsageComponentObservation::new(identity(), UsageProducerProfileV2::OpenAiConversation)
            .unwrap();
    component
        .observe_quantity(
            TOKEN_INPUT_STANDARD,
            0,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::Absolute,
        )
        .unwrap();
    let mut request = RequestUsageObservation::default();
    request.add_component(component).unwrap();
    request.freeze(UsageFactFinality::Final).unwrap()
}

fn schedule_version(version_id: i64, interval: MinuteIntervalV1) -> PricingScheduleVersionV1 {
    let payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "Asia/Shanghai".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "workday".into(),
            name: "Workday".into(),
            day_kind: BaseDayKindV1::MondayToFriday,
            intervals: vec![interval],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    PricingScheduleVersionV1 {
        id: version_id,
        schedule_id: 50,
        version_no: version_id - 100,
        effective_from: at("2026-09-20T00:00:00Z"),
        created_at: at("2026-09-19T00:00:00Z"),
        cancelled_at: None,
        cancellation_reason: None,
        schema_version: PRICING_SCHEDULE_SCHEMA_VERSION,
        canonical_payload: payload.canonical().to_owned(),
        payload_digest: payload.digest(),
    }
}

fn v3_card(
    default_amount: i64,
    alternate_amount: i64,
    schedule: &PricingScheduleVersionV1,
) -> FrozenRateCardV3 {
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(default_amount),
                alternate_profile: profile(alternate_amount),
                schedule_id: 50,
            }),
        },
    )
    .unwrap();
    FrozenRateCardV3::try_new(
        100,
        101,
        1,
        at("2026-09-01T00:00:00Z"),
        currency(),
        pricing,
        Some(schedule),
        BillingScene::Conversation,
        at("2026-09-23T02:00:00Z"),
    )
    .unwrap()
}

fn context(card: FrozenRateCardAny) -> RatingContextV4 {
    RatingContextV4::try_new(
        "00000000-0000-0000-0000-000000001001",
        at("2026-09-23T02:00:00Z"),
        currency(),
        vec![ComponentRatingContextV4 {
            identity: identity(),
            billing: ComponentBillingContextV4::Metered {
                rate_card: Some(card),
                adjustment: None,
            },
            fx: Some(FrozenFxConversionV2::identity(currency())),
        }],
    )
    .unwrap()
}

#[test]
fn v5_cost_retains_schedule_version_even_when_default_price_is_selected() {
    let matching = schedule_version(
        101,
        MinuteIntervalV1 {
            start_minute: 540,
            end_minute: 720,
        },
    );
    let missing = schedule_version(
        102,
        MinuteIntervalV1 {
            start_minute: 840,
            end_minute: 1080,
        },
    );
    let first_card = v3_card(100, 60, &matching);
    let second_card = v3_card(100, 60, &missing);
    assert_eq!(first_card.pricing.digest(), second_card.pricing.digest());
    let first = rate_cost_fact_v5(&usage(), &context(FrozenRateCardAny::V3(first_card))).unwrap();
    let second = rate_cost_fact_v5(&usage(), &context(FrozenRateCardAny::V3(second_card))).unwrap();
    assert_eq!(
        serde_json::to_value(&first).unwrap(),
        serde_json::from_str::<serde_json::Value>(include_str!(
            "../goldens/v5-price-calculation.json"
        ))
        .unwrap(),
        "pre-extraction retained fact, including canonical digests"
    );
    assert_eq!(first.schema_version(), 5);
    assert_eq!(first.engine_version(), 5);
    assert_eq!(first.components()[0].cost.lines[0].amount_picos, 60);
    assert_eq!(second.components()[0].cost.lines[0].amount_picos, 100);
    assert_eq!(
        first.components()[0].schedule.as_ref().unwrap().version_id,
        101
    );
    assert_eq!(
        second.components()[0].schedule.as_ref().unwrap().version_id,
        102
    );
    assert!(!second.components()[0].schedule.as_ref().unwrap().matched);
    assert_ne!(first.input_digest(), second.input_digest());
}

#[test]
fn v5_default_and_alternate_prices_keep_either_amount_direction() {
    let matching = schedule_version(
        101,
        MinuteIntervalV1 {
            start_minute: 540,
            end_minute: 720,
        },
    );
    for (default_amount, alternate_amount) in [(100, 60), (60, 100)] {
        let card = v3_card(default_amount, alternate_amount, &matching);
        let cost = rate_cost_fact_v5(&usage(), &context(FrozenRateCardAny::V3(card))).unwrap();
        assert_eq!(
            cost.components()[0].cost.lines[0].amount_picos,
            alternate_amount
        );
    }
}

#[test]
fn v5_date_overrides_and_midnight_select_the_correct_periodic_amount() {
    let schedule_payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "weekday".into(),
            name: "Weekday".into(),
            day_kind: BaseDayKindV1::MondayToFriday,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 0,
                end_minute: 1440,
            }],
        }],
        include_dates: vec![IncludedDateV1 {
            date: "2026-09-26".into(),
            rule_key: "weekday".into(),
        }],
        exclude_dates: vec!["2026-09-25".into()],
    })
    .unwrap();
    let mut version = schedule_version(
        101,
        MinuteIntervalV1 {
            start_minute: 0,
            end_minute: 1440,
        },
    );
    version.canonical_payload = schedule_payload.canonical().into();
    version.payload_digest = schedule_payload.digest();
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(100),
                alternate_profile: profile(60),
                schedule_id: 50,
            }),
        },
    )
    .unwrap();
    for (time, expected_amount, expected_reason) in [
        ("2026-09-25T23:59:59.999Z", 100, MatchReasonV1::ExcludedDate),
        ("2026-09-26T00:00:00Z", 60, MatchReasonV1::IncludedDate),
        ("2026-09-27T00:00:00Z", 100, MatchReasonV1::NoMatch),
    ] {
        let pricing_at = at(time);
        let card = FrozenRateCardV3::try_new(
            100,
            101,
            1,
            0,
            currency(),
            pricing.clone(),
            Some(&version),
            BillingScene::Conversation,
            pricing_at,
        )
        .unwrap();
        assert_eq!(card.schedule().unwrap().reason, expected_reason);
        let rating = RatingContextV4::try_new(
            "00000000-0000-0000-0000-000000001001",
            pricing_at,
            currency(),
            vec![ComponentRatingContextV4 {
                identity: identity(),
                billing: ComponentBillingContextV4::Metered {
                    rate_card: Some(FrozenRateCardAny::V3(card)),
                    adjustment: None,
                },
                fx: Some(FrozenFxConversionV2::identity(currency())),
            }],
        )
        .unwrap();
        assert_eq!(
            rate_cost_fact_v5(&usage(), &rating).unwrap().components()[0]
                .cost
                .adjusted_amount_picos,
            Some(expected_amount)
        );
    }
    assert_eq!(
        schedule_payload
            .next_safe_boundary(at("2026-09-25T23:59:59.999Z"))
            .unwrap(),
        at("2026-09-26T00:00:00Z")
    );
}

#[test]
fn v5_partial_usage_keeps_known_periodic_amount_and_unknown_exposure() {
    let schedule = schedule_version(
        101,
        MinuteIntervalV1 {
            start_minute: 540,
            end_minute: 720,
        },
    );
    let mut default_profile = profile(20);
    default_profile.base.items.push(PriceItemV2 {
        selector: PriceSelectorV2::Usage {
            key: TOKEN_OUTPUT_STANDARD,
        },
        unit_price: UnitPriceV2::Flat {
            amount_picos: 5,
            pricing_quantity: 1,
        },
        charge_trigger: None,
    });
    let mut alternate_profile = profile(30);
    alternate_profile.base.items.push(PriceItemV2 {
        selector: PriceSelectorV2::Usage {
            key: TOKEN_OUTPUT_STANDARD,
        },
        unit_price: UnitPriceV2::Flat {
            amount_picos: 7,
            pricing_quantity: 1,
        },
        charge_trigger: None,
    });
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile,
                alternate_profile,
                schedule_id: 50,
            }),
        },
    )
    .unwrap();
    let card = FrozenRateCardV3::try_new(
        100,
        101,
        1,
        0,
        currency(),
        pricing,
        Some(&schedule),
        BillingScene::Conversation,
        at("2026-09-23T02:00:00Z"),
    )
    .unwrap();
    let cost = rate_cost_fact_v5(&usage(), &context(FrozenRateCardAny::V3(card))).unwrap();
    assert_eq!(
        cost.calculation_fact().status(),
        CostFactStatusV4::PartiallyRated
    );
    assert_eq!(cost.components()[0].cost.adjusted_amount_picos, Some(30));
    assert!(cost.has_unknown_exposure());
    assert_eq!(
        cost.components()[0].schedule.as_ref().unwrap().version_id,
        101
    );
}

#[test]
fn v5_rates_v2_and_v3_standard_cards_without_a_schedule_reference() {
    let v2_pricing = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: Some(profile(80)),
            scheduled: None,
        },
    )
    .unwrap();
    let v2 = FrozenRateCardV2::try_new(
        100,
        101,
        1,
        0,
        currency(),
        v2_pricing,
        BillingScene::Conversation,
    )
    .unwrap();
    let old = rate_cost_fact_v5(&usage(), &context(FrozenRateCardAny::V2(v2))).unwrap();
    assert_eq!(old.components()[0].cost.lines[0].amount_picos, 80);
    assert_eq!(old.components()[0].schedule, None);
    assert_eq!(old.components()[0].rate_card_kind, Some(RateCardKindV5::V2));

    let standard = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: Some(profile(90)),
            scheduled: None,
        },
    )
    .unwrap();
    let v3 = FrozenRateCardV3::try_new(
        100,
        102,
        2,
        0,
        currency(),
        standard,
        None,
        BillingScene::Conversation,
        at("2026-09-23T02:00:00Z"),
    )
    .unwrap();
    let new = rate_cost_fact_v5(&usage(), &context(FrozenRateCardAny::V3(v3))).unwrap();
    assert_eq!(new.components()[0].cost.lines[0].amount_picos, 90);
    assert_eq!(new.components()[0].schedule, None);
    assert_eq!(new.components()[0].rate_card_kind, Some(RateCardKindV5::V3));
    assert_ne!(old.input_digest(), new.input_digest());
}

#[test]
fn v3_scheduled_card_rejects_missing_or_wrong_schedule_version() {
    let version = schedule_version(
        101,
        MinuteIntervalV1 {
            start_minute: 540,
            end_minute: 720,
        },
    );
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(100),
                alternate_profile: profile(60),
                schedule_id: 50,
            }),
        },
    )
    .unwrap();
    assert_eq!(
        FrozenRateCardV3::try_new(
            100,
            101,
            1,
            0,
            currency(),
            pricing.clone(),
            None,
            BillingScene::Conversation,
            at("2026-09-23T02:00:00Z")
        ),
        Err(RatingV5Error::InvalidSchedule)
    );
    let mut wrong = version.clone();
    wrong.schedule_id = 51;
    assert_eq!(
        FrozenRateCardV3::try_new(
            100,
            101,
            1,
            0,
            currency(),
            pricing.clone(),
            Some(&wrong),
            BillingScene::Conversation,
            at("2026-09-23T02:00:00Z")
        ),
        Err(RatingV5Error::InvalidSchedule)
    );
    let mut cancelled = version.clone();
    cancelled.cancelled_at = Some(at("2026-09-19T12:00:00Z"));
    cancelled.cancellation_reason = Some("cancelled".into());
    assert_eq!(
        FrozenRateCardV3::try_new(
            100,
            101,
            1,
            0,
            currency(),
            pricing,
            Some(&cancelled),
            BillingScene::Conversation,
            at("2026-09-23T02:00:00Z")
        ),
        Err(RatingV5Error::InvalidSchedule)
    );
}

#[test]
fn v4_context_rejects_a_schedule_selection_captured_for_another_pricing_at() {
    let schedule = schedule_version(
        101,
        MinuteIntervalV1 {
            start_minute: 540,
            end_minute: 720,
        },
    );
    let card = v3_card(100, 60, &schedule);
    assert_eq!(
        RatingContextV4::try_new(
            "00000000-0000-0000-0000-000000001001",
            at("2026-09-23T02:00:01Z"),
            currency(),
            vec![ComponentRatingContextV4 {
                identity: identity(),
                billing: ComponentBillingContextV4::Metered {
                    rate_card: Some(FrozenRateCardAny::V3(card)),
                    adjustment: None
                },
                fx: Some(FrozenFxConversionV2::identity(currency())),
            }],
        ),
        Err(RatingV5Error::InvalidSchedule)
    );
}

#[test]
fn v4_dispatch_admission_expires_before_a_scheduled_match_can_change() {
    let schedule = schedule_version(
        101,
        MinuteIntervalV1 {
            start_minute: 540,
            end_minute: 720,
        },
    );
    let rating = context(FrozenRateCardAny::V3(v3_card(100, 60, &schedule)));
    let captured = FrozenDispatchPricingV4::try_new(
        rating,
        Some(FrozenCreditAdmissionV2 {
            account_id: 8,
            api_key_id: 7,
            currency: currency(),
            status: CreditAccountStatus::Open,
            revision: 1,
            available_amount_picos: 1000,
            verified_at: at("2026-09-23T01:59:59Z"),
        }),
        None,
        &[KnownDispatchPriceFactV3 {
            component_id: 1,
            selector: PriceSelectorV2::RequestCount,
            tier_basis_quantity: None,
            image_spec: None,
        }],
    )
    .unwrap();
    assert_eq!(captured.valid_until, Some(at("2026-09-23T02:00:01Z")));
    assert!(!captured.requires_refresh(at("2026-09-23T02:00:00.999Z")));
    assert!(captured.requires_refresh(at("2026-09-23T02:00:01Z")));
}

#[test]
fn v4_dispatch_admission_expires_for_legacy_v2_schedule() {
    let pricing_at = at("2026-09-23T02:59:59.500Z");
    let pricing = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: None,
            scheduled: Some(ScheduledPricingV2 {
                default_profile: profile(100),
                alternate_profile: profile(60),
                timezone: "UTC".into(),
                windows: vec![ScheduleWindowV2 {
                    day_selector: DaySelectorV2::EveryDay,
                    start_minute: 120,
                    end_minute: 180,
                }],
            }),
        },
    )
    .unwrap();
    let card = FrozenRateCardV2::try_new(
        100,
        101,
        1,
        0,
        currency(),
        pricing,
        BillingScene::Conversation,
    )
    .unwrap();
    let rating = RatingContextV4::try_new(
        "00000000-0000-0000-0000-000000001001",
        pricing_at,
        currency(),
        vec![ComponentRatingContextV4 {
            identity: identity(),
            billing: ComponentBillingContextV4::Metered {
                rate_card: Some(FrozenRateCardAny::V2(card.clone())),
                adjustment: None,
            },
            fx: Some(FrozenFxConversionV2::identity(currency())),
        }],
    )
    .unwrap();
    let frozen = FrozenDispatchPricingV4::try_new(
        rating.clone(),
        Some(FrozenCreditAdmissionV2 {
            account_id: 8,
            api_key_id: 7,
            currency: currency(),
            status: CreditAccountStatus::Open,
            revision: 1,
            available_amount_picos: 1000,
            verified_at: pricing_at,
        }),
        None,
        &[],
    )
    .unwrap();
    assert_eq!(
        rate_cost_fact_v5(&usage(), &rating).unwrap().components()[0]
            .cost
            .adjusted_amount_picos,
        Some(60)
    );
    assert_eq!(frozen.valid_until, Some(at("2026-09-23T03:00:00Z")));
    assert!(!frozen.requires_refresh(at("2026-09-23T02:59:59.999Z")));
    assert!(frozen.requires_refresh(at("2026-09-23T03:00:00Z")));
    let after = RatingContextV4::try_new(
        "00000000-0000-0000-0000-000000001001",
        at("2026-09-23T03:00:00Z"),
        currency(),
        vec![ComponentRatingContextV4 {
            identity: identity(),
            billing: ComponentBillingContextV4::Metered {
                rate_card: Some(FrozenRateCardAny::V2(card)),
                adjustment: None,
            },
            fx: Some(FrozenFxConversionV2::identity(currency())),
        }],
    )
    .unwrap();
    assert_eq!(
        rate_cost_fact_v5(&usage(), &after).unwrap().components()[0]
            .cost
            .adjusted_amount_picos,
        Some(100)
    );
}
