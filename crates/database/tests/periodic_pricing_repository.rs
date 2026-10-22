use cyder_database::{
    TestDatabase,
    catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository},
    pricing_schedule::{PricingSchedulePersistenceError, historical::PricingScheduleRepository},
};
use cyder_domain::{
    cost::{
        pricing_schedule::{
            BaseDayKindV1, BaseRuleV1, IncludedDateV1, MinuteIntervalV1, PricingSchedulePayloadV1,
            PricingScheduleRootV1, ValidatedPricingScheduleV1,
        },
        rate_card::{
            ChargeTrigger, CurrencyCode,
            v2::{
                PRICING_V2_SCHEMA_VERSION, PriceBandV2, PriceItemV2, PriceProfileV2,
                PriceSelectorV2, PricingPayloadV2, RateCardAggregateV2, RateCardRootV2,
                RateCardVersionV2, UnitPriceV2, ValidatedPricingPayloadV2,
            },
            v3::{
                PricingPayloadV3, RateCardAggregateMixed, RateCardVersionAny, RateCardVersionV3,
                ScheduledPricingV3, ValidatedPricingPayloadV3,
            },
        },
    },
    model::BillingScene,
};

fn payload() -> ValidatedPricingScheduleV1 {
    ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "Asia/Shanghai".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "workday".into(),
            name: "Workday".into(),
            day_kind: BaseDayKindV1::MondayToFriday,
            intervals: vec![
                MinuteIntervalV1 {
                    start_minute: 540,
                    end_minute: 720,
                },
                MinuteIntervalV1 {
                    start_minute: 840,
                    end_minute: 1080,
                },
            ],
        }],
        include_dates: vec![IncludedDateV1 {
            date: "2026-09-26".into(),
            rule_key: "workday".into(),
        }],
        exclude_dates: vec!["2026-10-01".into()],
    })
    .unwrap()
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

#[tokio::test]
async fn relational_schedule_roundtrip_cas_and_mixed_rate_history() {
    let db = TestDatabase::new_sqlite_source16_default("periodic-pricing-repository.sqlite").await;
    let runtime = db.runtime();
    let root = PricingScheduleRootV1 {
        id: 100,
        name_key: "shared-pricing".into(),
        name: "Shared pricing".into(),
        description: Some("Reusable period".into()),
        current_version_id: None,
        revision: 0,
        created_at: 1,
        updated_at: 1,
        archived_at: None,
    };
    PricingScheduleRepository::insert_root(&runtime, root.clone(), 10)
        .await
        .unwrap();
    let empty = PricingScheduleRepository::get(&runtime, 100, 10)
        .await
        .unwrap();
    assert_eq!(empty.root, root);
    let planned = empty.plan_version(0, 101, 20, payload(), 10).unwrap();
    assert_eq!(
        PricingScheduleRepository::commit_version(&runtime, 100, planned.clone(), 10)
            .await
            .unwrap(),
        101
    );
    let loaded = PricingScheduleRepository::get(&runtime, 100, 10)
        .await
        .unwrap();
    assert_eq!(loaded.versions.len(), 1);
    assert_eq!(loaded.versions[0].payload_digest, payload().digest());
    assert_eq!(
        PricingScheduleRepository::get_version(&runtime, 101, 10)
            .await
            .unwrap(),
        (loaded.root.clone(), loaded.versions[0].clone())
    );
    assert_eq!(
        loaded.versions[0].validated_payload().unwrap().payload(),
        payload().payload()
    );
    assert_eq!(loaded.root.current_version_id, Some(101));
    assert!(matches!(
        PricingScheduleRepository::commit_version(&runtime, 100, planned, 10).await,
        Err(PricingSchedulePersistenceError::RevisionConflict)
    ));
    assert_eq!(
        PricingScheduleRepository::get(&runtime, 100, 10)
            .await
            .unwrap(),
        loaded
    );

    let v2 = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: Some(profile(10)),
            scheduled: None,
        },
    )
    .unwrap();
    let old_card = RateCardAggregateV2 {
        root: RateCardRootV2 {
            id: 200,
            name_key: "mixed-card".into(),
            name: "Mixed card".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("CNY").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: 1,
            updated_at: 1,
        },
        versions: vec![RateCardVersionV2 {
            id: 201,
            rate_card_id: 200,
            version_no: 1,
            effective_from: 20,
            pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
            pricing_payload: v2.canonical().into(),
            payload_hash: v2.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 1,
        }],
    };
    CatalogV2Repository::insert_rate_card(&runtime, old_card, 21)
        .await
        .unwrap();
    let mixed = CatalogV2Repository::get_rate_card_mixed(&runtime, 200, 21)
        .await
        .unwrap();
    assert!(matches!(mixed.versions[0], RateCardVersionAny::V2(_)));
    let v3 = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(20),
                alternate_profile: profile(30),
                schedule_id: 100,
            }),
        },
    )
    .unwrap();
    let fresh = RateCardAggregateMixed {
        root: RateCardRootV2 {
            id: 300,
            name_key: "fresh-v3".into(),
            name: "Fresh V3".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("CNY").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: 1,
            updated_at: 1,
        },
        current_version_id: 301,
        versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
            id: 301,
            rate_card_id: 300,
            version_no: 1,
            effective_from: 30,
            pricing_schema_version: 3,
            pricing_payload: v3.canonical().into(),
            payload_hash: v3.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 1,
        })],
    };
    CatalogV2Repository::insert_rate_card_v3(&runtime, fresh.clone(), 21)
        .await
        .unwrap();
    assert_eq!(
        CatalogV2Repository::get_rate_card_mixed(&runtime, 300, 21)
            .await
            .unwrap(),
        fresh
    );
    let mut invalid = fresh;
    invalid.root.id = 400;
    invalid.root.name_key = "invalid-v3".into();
    invalid.current_version_id = 401;
    let RateCardVersionAny::V3(ref mut invalid_version) = invalid.versions[0] else {
        unreachable!()
    };
    invalid_version.id = 401;
    invalid_version.rate_card_id = 400;
    let missing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(20),
                alternate_profile: profile(30),
                schedule_id: 999,
            }),
        },
    )
    .unwrap();
    invalid_version.pricing_payload = missing.canonical().into();
    invalid_version.payload_hash = missing.digest();
    assert!(matches!(
        CatalogV2Repository::insert_rate_card_v3(&runtime, invalid, 21).await,
        Err(CatalogV2PersistenceError::InvalidBinding)
    ));
    assert!(
        CatalogV2Repository::get_rate_card_mixed(&runtime, 400, 21)
            .await
            .is_err()
    );
    let plan = mixed.plan_v3_version(0, 202, 30, v3.clone(), 21).unwrap();
    assert_eq!(
        CatalogV2Repository::commit_rate_card_version_v3(
            &runtime,
            200,
            BillingScene::Conversation,
            plan.clone(),
            21
        )
        .await
        .unwrap(),
        202
    );
    assert!(matches!(
        CatalogV2Repository::commit_rate_card_version_v3(
            &runtime,
            200,
            BillingScene::Conversation,
            plan,
            21
        )
        .await,
        Err(CatalogV2PersistenceError::RevisionConflict)
    ));
    let mixed = CatalogV2Repository::get_rate_card_mixed(&runtime, 200, 21)
        .await
        .unwrap();
    assert_eq!(mixed.current_version_id, 202);
    assert_eq!(mixed.versions.len(), 2);
    assert!(matches!(mixed.versions[0], RateCardVersionAny::V2(_)));
    let RateCardVersionAny::V3(ref latest) = mixed.versions[1] else {
        panic!("new version must be V3")
    };
    assert_eq!(latest.payload_hash, v3.digest());
    for (at, effective_id, next) in [
        (19, None, Some(20)),
        (29, Some(201), Some(30)),
        (30, Some(202), None),
    ] {
        let pricing = CatalogV2Repository::get_rate_card_for_pricing(&runtime, 200, at)
            .await
            .unwrap();
        assert_eq!(pricing.root, mixed.root);
        assert_eq!(
            pricing
                .effective_version
                .as_ref()
                .map(RateCardVersionAny::id),
            effective_id
        );
        assert_eq!(
            pricing.effective_version.as_ref(),
            mixed.effective_version(at)
        );
        assert_eq!(pricing.next_effective_from, next);
    }
    assert_eq!(
        CatalogV2Repository::get_rate_card_version_mixed(&runtime, 202, 21)
            .await
            .unwrap()
            .1,
        mixed.versions[1]
    );
    assert_eq!(
        PricingScheduleRepository::references(&runtime, 100)
            .await
            .unwrap()
            .rate_card_count,
        2
    );
    let linked = PricingScheduleRepository::list_referencing_rate_cards(&runtime, 100, 21)
        .await
        .unwrap();
    assert!(linked.iter().all(
        |value| value.phase == cyder_database::pricing_schedule::RateCardReferencePhase::Future
    ));
    assert_eq!(
        linked
            .iter()
            .map(|value| value.version_id)
            .collect::<Vec<_>>(),
        vec![202, 301]
    );
    let active = PricingScheduleRepository::list_referencing_rate_cards(&runtime, 100, 31)
        .await
        .unwrap();
    assert!(
        active.iter().all(|value| value.phase
            == cyder_database::pricing_schedule::RateCardReferencePhase::Current)
    );
    let listed = CatalogV2Repository::list_rate_cards_mixed(&runtime, 21)
        .await
        .unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0], mixed);
    assert!(
        CatalogV2Repository::get_rate_card(&runtime, 200, 21)
            .await
            .is_err()
    );
    let standard = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: Some(profile(20)),
            scheduled: None,
        },
    )
    .unwrap();
    let replaced = mixed.plan_v3_version(1, 203, 40, standard, 31).unwrap();
    CatalogV2Repository::commit_rate_card_version_v3(
        &runtime,
        200,
        BillingScene::Conversation,
        replaced,
        31,
    )
    .await
    .unwrap();
    let retained = PricingScheduleRepository::list_referencing_rate_cards(&runtime, 100, 41)
        .await
        .unwrap();
    assert_eq!(
        retained.iter().map(|value| value.phase).collect::<Vec<_>>(),
        vec![
            cyder_database::pricing_schedule::RateCardReferencePhase::Historical,
            cyder_database::pricing_schedule::RateCardReferencePhase::Current,
        ]
    );

    let schedule = PricingScheduleRepository::get(&runtime, 100, 21)
        .await
        .unwrap();
    let second = schedule.plan_version(1, 102, 40, payload(), 21).unwrap();
    PricingScheduleRepository::commit_version(&runtime, 100, second, 21)
        .await
        .unwrap();
    let schedule = PricingScheduleRepository::get(&runtime, 100, 22)
        .await
        .unwrap();
    let cancel = schedule.plan_cancel(2, 102, 22, "changed".into()).unwrap();
    PricingScheduleRepository::cancel_version(&runtime, 100, cancel)
        .await
        .unwrap();
    let schedule = PricingScheduleRepository::get(&runtime, 100, 22)
        .await
        .unwrap();
    assert_eq!(schedule.versions[1].cancelled_at, Some(22));
    assert_eq!(schedule.effective_version(30).unwrap().id, 101);
    let renamed = PricingScheduleRootV1 {
        name: "Renamed".into(),
        name_key: "renamed".into(),
        revision: 4,
        updated_at: 23,
        archived_at: Some(23),
        ..schedule.root.clone()
    };
    PricingScheduleRepository::update_root(&runtime, renamed, 3, 23)
        .await
        .unwrap();
    assert_eq!(
        PricingScheduleRepository::get(&runtime, 100, 23)
            .await
            .unwrap()
            .versions[0]
            .payload_digest,
        payload().digest()
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn dispatch_pricing_does_not_rebuild_retained_or_cancelled_version_graphs() {
    let db = TestDatabase::new_sqlite_source16_default("pricing-bounded-read.sqlite").await;
    let runtime = db.runtime();
    let pricing = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: Some(profile(10)),
            scheduled: None,
        },
    )
    .unwrap();
    let versions = (1..=22)
        .map(|version_no| RateCardVersionV2 {
            id: 1000 + version_no,
            rate_card_id: 1000,
            version_no,
            effective_from: version_no * 10,
            pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
            pricing_payload: pricing.canonical().into(),
            payload_hash: pricing.digest(),
            cancelled_at: (version_no == 22).then_some(205),
            cancellation_reason: (version_no == 22).then(|| "withdrawn".into()),
            created_at: 1,
        })
        .collect();
    CatalogV2Repository::insert_rate_card(
        &runtime,
        RateCardAggregateV2 {
            root: RateCardRootV2 {
                id: 1000,
                name_key: "retained-history".into(),
                name: "History".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 21,
                created_at: 1,
                updated_at: 205,
            },
            versions,
        },
        205,
    )
    .await
    .unwrap();
    let before = CatalogV2Repository::get_rate_card_for_pricing(&runtime, 1000, 205)
        .await
        .unwrap();
    assert_eq!(before.effective_version.as_ref().unwrap().id(), 1020);
    assert_eq!(before.next_effective_from, Some(210));
    // Invalid non-selected graphs must not be decoded on the dispatch path.
    // Management history reads continue checking them in full.
    db.execute_batch(
        "DROP TRIGGER trg_immutable_rate_item_update;
        UPDATE rate_price_item SET amount_picos=999 WHERE price_band_id IN (SELECT b.id FROM rate_price_band b JOIN rate_price_profile p ON p.id=b.price_profile_id WHERE p.rate_card_version_id<>1020)",
    )
    .await
    .unwrap();
    assert_eq!(
        CatalogV2Repository::get_rate_card_for_pricing(&runtime, 1000, 205)
            .await
            .unwrap(),
        before
    );
    assert!(
        CatalogV2Repository::get_rate_card_mixed(&runtime, 1000, 205)
            .await
            .is_err()
    );
    assert!(
        CatalogV2Repository::get_rate_card_for_pricing(&runtime, 1000, 210)
            .await
            .is_err()
    );
    db.execute_batch("UPDATE rate_price_item SET amount_picos=10")
        .await
        .unwrap();
    let next = CatalogV2Repository::get_rate_card_for_pricing(&runtime, 1000, 220)
        .await
        .unwrap();
    assert_eq!(next.effective_version.as_ref().unwrap().id(), 1021);
    assert_eq!(next.next_effective_from, None);
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn referenced_first_future_version_cannot_be_cancelled() {
    let db = TestDatabase::new_sqlite_source16_default("periodic-pricing-cancel.sqlite").await;
    let runtime = db.runtime();
    let root = PricingScheduleRootV1 {
        id: 700,
        name_key: "future".into(),
        name: "Future".into(),
        description: None,
        current_version_id: None,
        revision: 0,
        created_at: 1,
        updated_at: 1,
        archived_at: None,
    };
    PricingScheduleRepository::insert_root(&runtime, root, 10)
        .await
        .unwrap();
    let schedule = PricingScheduleRepository::get(&runtime, 700, 10)
        .await
        .unwrap();
    PricingScheduleRepository::commit_version(
        &runtime,
        700,
        schedule.plan_version(0, 701, 30, payload(), 10).unwrap(),
        10,
    )
    .await
    .unwrap();
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(1),
                alternate_profile: profile(2),
                schedule_id: 700,
            }),
        },
    )
    .unwrap();
    let card = RateCardAggregateMixed {
        root: RateCardRootV2 {
            id: 800,
            name_key: "linked".into(),
            name: "Linked".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("CNY").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: 1,
            updated_at: 1,
        },
        current_version_id: 801,
        versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
            id: 801,
            rate_card_id: 800,
            version_no: 1,
            effective_from: 30,
            pricing_schema_version: 3,
            pricing_payload: pricing.canonical().into(),
            payload_hash: pricing.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 1,
        })],
    };
    CatalogV2Repository::insert_rate_card_v3(&runtime, card, 10)
        .await
        .unwrap();
    let schedule = PricingScheduleRepository::get(&runtime, 700, 11)
        .await
        .unwrap();
    let cancel = schedule.plan_cancel(1, 701, 11, "wrong".into()).unwrap();
    assert!(matches!(
        PricingScheduleRepository::cancel_version(&runtime, 700, cancel).await,
        Err(PricingSchedulePersistenceError::Referenced)
    ));
    let retained = PricingScheduleRepository::get(&runtime, 700, 11)
        .await
        .unwrap();
    assert_eq!(retained.root.revision, 1);
    assert_eq!(retained.versions[0].cancelled_at, None);

    let card = CatalogV2Repository::get_rate_card_mixed(&runtime, 800, 12)
        .await
        .unwrap();
    CatalogV2Repository::cancel_rate_card_version_mixed(
        &runtime,
        800,
        card.plan_cancel(0, 801, 12, "withdrawn".into()).unwrap(),
    )
    .await
    .unwrap();
    // Audit/deletion references survive cancellation, but no longer prevent
    // cancelling the schedule or publishing its replacement.
    assert_eq!(
        PricingScheduleRepository::references(&runtime, 700)
            .await
            .unwrap()
            .rate_card_count,
        1
    );
    PricingScheduleRepository::cancel_version(
        &runtime,
        700,
        retained.plan_cancel(1, 701, 13, "replace".into()).unwrap(),
    )
    .await
    .unwrap();
    let cancelled = PricingScheduleRepository::get(&runtime, 700, 13)
        .await
        .unwrap();
    assert!(cancelled.effective_version(30).is_err());
    PricingScheduleRepository::commit_version(
        &runtime,
        700,
        cancelled.plan_version(2, 702, 30, payload(), 14).unwrap(),
        14,
    )
    .await
    .unwrap();
    let replaced = PricingScheduleRepository::get(&runtime, 700, 30)
        .await
        .unwrap();
    assert_eq!(replaced.effective_version(30).unwrap().id, 702);
    runtime.close_and_drain().await;
}
