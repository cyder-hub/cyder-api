use super::*;
use cyder_database::{
    catalog_v2::{
        CatalogV2Repository as Catalog, rate_card_json::v5::RateCardPricingRepositoryV5 as Cards,
    },
    fx_rate::v2::FxRateRepositoryV2 as Fx,
    pricing_schedule::current::PricingScheduleRepositoryV2 as Schedule,
    provider::ProviderRepository,
};
use cyder_domain::cost::{pricing_schedule::v2::*, rate_card::v5::*};
use cyder_domain::{
    cost::{
        pricing_schedule::{
            BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingSchedulePayloadV1,
            ValidatedPricingScheduleV1,
        },
        rate_card::{
            ChargeTrigger, CurrencyCode,
            v2::{PriceSelectorV2, PricingAdjustmentV2},
        },
    },
    fx::FxRatio,
    model::BillingScene,
};

use provider::{count, fail_audit};

fn usd() -> CurrencyCode {
    CurrencyCode::parse("USD").unwrap()
}
fn pricing() -> ValidatedPricingPayloadV5 {
    ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV5::Flat { amount_picos: 123 },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap()
}
fn card() -> RateCardAggregateV5 {
    let payload = pricing();
    RateCardAggregateV5 {
        root: RateCardRootV5 {
            id: 60001,
            name_key: "private-card".into(),
            name: "private-card".into(),
            description: Some("private-description".into()),
            scene: BillingScene::Conversation,
            currency_code: usd(),
            archived_at: None,
            revision: 0,
            created_at: 100,
            updated_at: 100,
        },
        versions: vec![RateCardVersionV5 {
            id: 60002,
            rate_card_id: 60001,
            effective_from: 100,
            pricing_schema_version: 5,
            pricing_payload: payload.canonical().into(),
            schedule_id: None,
            payload_hash: payload.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 100,
        }],
    }
}
fn schedule_payload() -> ValidatedPricingScheduleV1 {
    ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "Asia/Shanghai".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "private-rule".into(),
            name: "private-name".into(),
            day_kind: BaseDayKindV1::EveryDay,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 0,
                end_minute: 1440,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap()
}
fn schedule() -> PricingScheduleAggregateV2 {
    let payload = schedule_payload();
    PricingScheduleAggregateV2 {
        root: PricingScheduleRootV2 {
            id: 61001,
            name: "private-schedule".into(),
            description: None,
            revision: 0,
            created_at: 100,
            updated_at: 100,
            archived_at: None,
        },
        versions: vec![PricingScheduleVersionV2 {
            id: 61002,
            schedule_id: 61001,
            effective_from: 100,
            created_at: 100,
            cancelled_at: None,
            cancellation_reason: None,
            schema_version: 1,
            canonical_payload: payload.canonical().into(),
            payload_digest: payload.digest(),
        }],
    }
}
async fn business_fault(
    db: &TestDatabase,
    table: &str,
    event: &str,
    revision: bool,
    enabled: bool,
) {
    let condition = if revision {
        "NEW.revision <> OLD.revision"
    } else {
        "1=1"
    };
    let sql = match (db.backend(), enabled) {
        (DatabaseBackendKind::Sqlite, true) => format!(
            "CREATE TRIGGER pricing_business_fault BEFORE {event} ON {table} WHEN {condition} BEGIN SELECT RAISE(ABORT, 'synthetic pricing failure'); END;"
        ),
        (DatabaseBackendKind::Sqlite, false) => "DROP TRIGGER pricing_business_fault;".into(),
        (DatabaseBackendKind::Postgres, true) => format!(
            "CREATE FUNCTION pricing_business_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic pricing failure'; END $$; CREATE TRIGGER pricing_business_fault BEFORE {event} ON {table} FOR EACH ROW WHEN ({condition}) EXECUTE FUNCTION pricing_business_fault();"
        ),
        (DatabaseBackendKind::Postgres, false) => format!(
            "DROP TRIGGER pricing_business_fault ON {table}; DROP FUNCTION pricing_business_fault();"
        ),
    };
    db.execute_batch(sql).await.unwrap();
}

async fn contract(db: &TestDatabase) {
    current(db).await;
    let rt = db.runtime();
    ProviderRepository::create(&rt, &provider::provider(10001))
        .await
        .unwrap();
    Catalog::insert_model(&rt, model::model()).await.unwrap();
    let financial_before = count(db, "request_record", "1=1");
    fail_audit(db, true).await;
    business_fault(db, "rate_card_version", "INSERT", false, true).await;
    assert!(
        Cards::insert_with_initial_version(&rt, card(), 100)
            .await
            .is_err()
    );
    assert_eq!(count(db, "rate_card", "id=60001"), 0);
    assert_eq!(count(db, "rate_card_version", "rate_card_id=60001"), 0);
    business_fault(db, "rate_card_version", "INSERT", false, false).await;
    let mut invalid = card();
    invalid.versions[0].rate_card_id = 99999;
    assert!(
        Cards::insert_with_initial_version(&rt, invalid, 100)
            .await
            .is_err()
    );
    assert_eq!(count(db, "rate_card", "id=60001"), 0);
    Cards::insert_with_initial_version(&rt, card(), 100)
        .await
        .unwrap();
    let original = Cards::get(&rt, 60001, 100).await.unwrap();
    let plan = original
        .plan_version(0, 60003, 300, pricing(), 100)
        .unwrap();
    business_fault(db, "rate_card_version", "INSERT", false, true).await;
    assert!(
        Cards::commit_version(&rt, 60001, plan.clone(), 100)
            .await
            .is_err()
    );
    assert_eq!(Cards::get(&rt, 60001, 100).await.unwrap(), original);
    business_fault(db, "rate_card_version", "INSERT", false, false).await;
    Cards::commit_version(&rt, 60001, plan.clone(), 100)
        .await
        .unwrap();
    assert!(Cards::commit_version(&rt, 60001, plan, 100).await.is_err());
    let published = Cards::get(&rt, 60001, 100).await.unwrap();
    let cancel = published
        .plan_cancel(1, 60003, 100, "private-cancel-reason".into())
        .unwrap();
    business_fault(db, "rate_card", "UPDATE", true, true).await;
    assert!(
        Cards::cancel_version(&rt, 60001, cancel.clone())
            .await
            .is_err()
    );
    assert_eq!(Cards::get(&rt, 60001, 100).await.unwrap(), published);
    business_fault(db, "rate_card", "UPDATE", true, false).await;
    Cards::cancel_version(&rt, 60001, cancel).await.unwrap();
    let cancelled = Cards::get(&rt, 60001, 100).await.unwrap();
    assert_eq!(cancelled.versions[0], original.versions[0]);
    assert_eq!(cancelled.versions[1].cancelled_at, Some(100));
    assert_eq!(cancelled.root.revision, 2);

    Schedule::insert_with_initial_version(&rt, schedule(), 100)
        .await
        .unwrap();
    let original = Schedule::get(&rt, 61001, 100).await.unwrap();
    let mut root = original.root.clone();
    root.revision = 1;
    root.name = "private-new-name".into();
    Schedule::update_root(&rt, root, 0, 100).await.unwrap();
    let loaded = Schedule::get(&rt, 61001, 100).await.unwrap();
    let plan = loaded
        .plan_version(1, 61003, 300, schedule_payload(), 100)
        .unwrap();
    Schedule::commit_version(&rt, 61001, plan.clone(), 100)
        .await
        .unwrap();
    assert!(matches!(
        Schedule::commit_version(&rt, 61001, plan, 100).await,
        Err(cyder_database::pricing_schedule::PricingSchedulePersistenceError::RevisionConflict)
    ));
    let published = Schedule::get(&rt, 61001, 100).await.unwrap();
    let plan = published
        .plan_cancel(2, 61003, 100, "private-cancel-reason".into())
        .unwrap();
    Schedule::cancel_version(&rt, 61001, plan).await.unwrap();
    let cancelled = Schedule::get(&rt, 61001, 100).await.unwrap();
    assert_eq!(cancelled.versions[0], original.versions[0]);
    assert_eq!(cancelled.root.revision, 3);
    assert_eq!(cancelled.versions[1].cancelled_at, Some(100));
    assert_eq!(
        count(db, "operation_audit", "id BETWEEN 90004 AND 90007"),
        0
    );

    let value = PricingAdjustmentV2 {
        id: 62001,
        model_id: 30001,
        name: "private-adjustment".into(),
        description: None,
        factor_ppm: 0,
        starts_at: 200,
        ends_at: 300,
        stopped_at: None,
        created_at: 100,
    };
    business_fault(db, "pricing_adjustment", "INSERT", false, true).await;
    assert!(
        Catalog::insert_adjustment(&rt, value.clone())
            .await
            .is_err()
    );
    assert_eq!(count(db, "pricing_adjustment", "id=62001"), 0);
    business_fault(db, "pricing_adjustment", "INSERT", false, false).await;
    Catalog::insert_adjustment(&rt, value.clone())
        .await
        .unwrap();
    assert!(
        Catalog::insert_adjustment(
            &rt,
            PricingAdjustmentV2 {
                id: 62999,
                ..value.clone()
            }
        )
        .await
        .is_err()
    );
    assert_eq!(
        Catalog::list_adjustments(&rt, Some(30001)).await.unwrap(),
        vec![value.clone()]
    );
    business_fault(db, "pricing_adjustment", "UPDATE", false, true).await;
    assert!(Catalog::stop_adjustment(&rt, 62001, 250).await.is_err());
    assert_eq!(
        Catalog::list_adjustments(&rt, Some(30001)).await.unwrap(),
        vec![value.clone()]
    );
    business_fault(db, "pricing_adjustment", "UPDATE", false, false).await;
    Catalog::stop_adjustment(&rt, 62001, 250).await.unwrap();
    assert_eq!(
        Catalog::list_adjustments(&rt, Some(30001)).await.unwrap()[0].stopped_at,
        Some(250)
    );
    assert!(Catalog::stop_adjustment(&rt, 62001, 250).await.is_err());
    let value = PricingAdjustmentV2 {
        id: 62002,
        starts_at: 400,
        ends_at: 500,
        ..value
    };
    Catalog::insert_adjustment(&rt, value).await.unwrap();
    business_fault(db, "pricing_adjustment", "DELETE", false, true).await;
    assert!(Catalog::delete_adjustment(&rt, 62002, 100).await.is_err());
    assert_eq!(count(db, "pricing_adjustment", "id=62002"), 1);
    business_fault(db, "pricing_adjustment", "DELETE", false, false).await;
    Catalog::delete_adjustment(&rt, 62002, 100).await.unwrap();
    assert_eq!(count(db, "pricing_adjustment", "id=62002"), 0);

    // Align this isolated setting with the fixed synthetic business clock.
    db.execute_batch(
        "UPDATE system_setting SET updated_at=1 WHERE setting_key='fx.automatic_enabled'",
    )
    .await
    .unwrap();
    let input = cyder_domain::fx::v2::FxFactCandidateV2::manual(
        FxRatio::try_new(7, 1).unwrap(),
        Some("private-manual-reason"),
    )
    .unwrap();
    let before = Fx::control(&rt).await.unwrap();
    let facts_before = count(db, "fx_rate_fact", "1=1");
    let result = Fx::manual(&rt, before.pair(), input.clone(), 100)
        .await
        .unwrap();
    assert!(result.created);
    assert_eq!(count(db, "fx_rate_fact", "1=1"), facts_before + 1);
    assert!(
        !Fx::manual(&rt, before.pair(), input, 100)
            .await
            .unwrap()
            .created
    );
    let current_state = result.state;
    let enabled = !current_state.automatic_enabled();
    let configured = Fx::toggle(&rt, current_state.pair(), enabled, 100)
        .await
        .unwrap()
        .state;
    assert_eq!(
        configured.setting().revision(),
        current_state.setting().revision() + 1
    );
    assert_eq!(
        Fx::toggle(&rt, configured.pair(), enabled, 101)
            .await
            .unwrap()
            .state,
        configured
    );
    assert_eq!(count(db, "operation_audit", "id IN (90011,90012)"), 0);
    assert_eq!(count(db, "request_record", "1=1"), financial_before);
    assert_eq!(count(db, "operation_audit", "1=1"), 0);
    db.execute_batch("UPDATE system_setting SET revision=9223372036854775807 WHERE setting_key='fx.automatic_enabled';")
        .await
        .unwrap();
    assert_eq!(
        Fx::toggle(&rt, Fx::control(&rt).await.unwrap().pair(), enabled, 101,)
            .await
            .unwrap()
            .state
            .setting()
            .revision(),
        i64::MAX
    );
    assert_eq!(count(db, "operation_audit", "id=90013"), 0);
}

#[tokio::test]
async fn sqlite_pricing_schedule_adjustment_and_fx_ignore_log_failure_and_preserve_business_rollback()
 {
    contract(&TestDatabase::new_sqlite_source16_default("pricing-audit.sqlite").await).await;
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_pricing_schedule_adjustment_and_fx_ignore_log_failure_and_preserve_business_rollback()
 {
    contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
