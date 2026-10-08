use super::*;
use cyder_database::{
    catalog_v2::CatalogV2Repository as Catalog,
    fx_rate::{FxManualObservationInput, FxRateRepository as Fx},
    operation_audit::DatabaseMutationAudit,
    pricing_schedule::PricingScheduleRepository as Schedule,
    provider::ProviderRepository,
};
use cyder_domain::{
    cost::{
        pricing_schedule::{
            BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingScheduleAggregateV1,
            PricingSchedulePayloadV1, PricingScheduleRootV1, PricingScheduleVersionV1,
            ValidatedPricingScheduleV1,
        },
        rate_card::{
            ChargeTrigger, CurrencyCode,
            v2::{
                PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, PricingAdjustmentV2,
                RateCardRootV2, UnitPriceV2,
            },
            v3::{
                PricingPayloadV3, RateCardAggregateMixed, RateCardVersionAny, RateCardVersionV3,
                ValidatedPricingPayloadV3,
            },
        },
    },
    fx::{FxRatePair, FxRatio},
    model::BillingScene,
};
use provider::{count, fail_audit};

fn usd() -> CurrencyCode {
    CurrencyCode::parse("USD").unwrap()
}
fn pricing() -> ValidatedPricingPayloadV3 {
    ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: Some(PriceProfileV2 {
                tier_basis: None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV2 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV2::Flat {
                            amount_picos: 123,
                            pricing_quantity: 1,
                        },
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
fn card() -> RateCardAggregateMixed {
    let payload = pricing();
    RateCardAggregateMixed {
        root: RateCardRootV2 {
            id: 60001,
            name_key: "audit-card".into(),
            name: "private-card".into(),
            description: Some("private-description".into()),
            scene: BillingScene::Conversation,
            currency_code: usd(),
            archived_at: None,
            revision: 0,
            created_at: 100,
            updated_at: 100,
        },
        current_version_id: 60002,
        versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
            id: 60002,
            rate_card_id: 60001,
            version_no: 1,
            effective_from: 100,
            pricing_schema_version: 3,
            pricing_payload: payload.canonical().into(),
            payload_hash: payload.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 100,
        })],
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
fn schedule() -> PricingScheduleAggregateV1 {
    let payload = schedule_payload();
    PricingScheduleAggregateV1 {
        root: PricingScheduleRootV1 {
            id: 61001,
            name_key: "audit-schedule".into(),
            name: "private-schedule".into(),
            description: None,
            current_version_id: Some(61002),
            revision: 0,
            created_at: 100,
            updated_at: 100,
            archived_at: None,
        },
        versions: vec![PricingScheduleVersionV1 {
            id: 61002,
            schedule_id: 61001,
            version_no: 1,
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
fn summary(
    version: Option<i64>,
    factor: Option<u32>,
    currency: Option<CurrencyCode>,
    time: Option<i64>,
) -> AuditSummary {
    AuditSummary::Pricing {
        version_id: version.map(|id| OperationId::new(id).unwrap()),
        factor_ppm: factor,
        currency,
        effective_from: time,
    }
}
fn audit(
    id: i64,
    kind: OperationKind,
    target: OperationTarget,
    revision: Option<i64>,
    summary: AuditSummary,
) -> DatabaseMutationAudit {
    DatabaseMutationAudit::new(
        AuditedOperation::new(
            OperationId::new(id).unwrap(),
            actor(7, UserRole::Manager),
            kind,
            target,
            summary,
            100,
            revision,
            OperationLinks::default(),
        )
        .unwrap(),
    )
    .unwrap()
}

async fn contract(db: &TestDatabase) {
    current(db).await;
    let rt = db.runtime();
    ProviderRepository::create(&rt, &provider::provider(10001))
        .await
        .unwrap();
    Catalog::insert_model(&rt, model::model()).await.unwrap();
    let financial_before = count(db, "cost_fact", "1=1");
    let target = OperationTarget::RateCard { id: 60001 };
    let create = audit(
        90001,
        OperationKind::RateCardCreate,
        target.clone(),
        Some(0),
        summary(Some(60002), None, Some(usd()), Some(100)),
    );
    fail_audit(db, true).await;
    assert!(
        Catalog::insert_rate_card_v3_audited(&rt, card(), 100, create.clone())
            .await
            .is_err()
    );
    assert_eq!(count(db, "rate_card", "id=60001"), 0);
    assert_eq!(count(db, "rate_card_version", "rate_card_id=60001"), 0);
    fail_audit(db, false).await;
    // A mismatched version/currency cannot be attached to a successful business mutation.
    let wrong = audit(
        90999,
        OperationKind::RateCardCreate,
        target.clone(),
        Some(0),
        summary(Some(60003), None, Some(usd()), Some(100)),
    );
    assert!(
        Catalog::insert_rate_card_v3_audited(&rt, card(), 100, wrong)
            .await
            .is_err()
    );
    assert_eq!(count(db, "rate_card", "id=60001"), 0);
    Catalog::insert_rate_card_v3_audited(&rt, card(), 100, create)
        .await
        .unwrap();
    let original = Catalog::get_rate_card_mixed(&rt, 60001, 100).await.unwrap();
    let plan = original
        .plan_v3_version(0, 60003, 300, pricing(), 100)
        .unwrap();
    let create_version = audit(
        90002,
        OperationKind::RateCardVersionCreate,
        target.clone(),
        Some(1),
        summary(Some(60003), None, Some(usd()), Some(300)),
    );
    fail_audit(db, true).await;
    assert!(
        Catalog::commit_rate_card_version_v3_audited(
            &rt,
            60001,
            BillingScene::Conversation,
            plan.clone(),
            100,
            create_version.clone()
        )
        .await
        .is_err()
    );
    fail_audit(db, false).await;
    assert_eq!(
        Catalog::get_rate_card_mixed(&rt, 60001, 100).await.unwrap(),
        original
    );
    Catalog::commit_rate_card_version_v3_audited(
        &rt,
        60001,
        BillingScene::Conversation,
        plan.clone(),
        100,
        create_version.clone(),
    )
    .await
    .unwrap();
    assert!(
        Catalog::commit_rate_card_version_v3_audited(
            &rt,
            60001,
            BillingScene::Conversation,
            plan,
            100,
            create_version
        )
        .await
        .is_err()
    );
    let published = Catalog::get_rate_card_mixed(&rt, 60001, 100).await.unwrap();
    let cancel = published
        .plan_cancel(1, 60003, 100, "private-cancel-reason".into())
        .unwrap();
    let cancel_audit = audit(
        90003,
        OperationKind::RateCardVersionCancel,
        target,
        Some(2),
        summary(Some(60003), None, Some(usd()), Some(300)),
    );
    fail_audit(db, true).await;
    assert!(
        Catalog::cancel_rate_card_version_mixed_audited(
            &rt,
            60001,
            cancel.clone(),
            cancel_audit.clone()
        )
        .await
        .is_err()
    );
    fail_audit(db, false).await;
    assert_eq!(
        Catalog::get_rate_card_mixed(&rt, 60001, 100).await.unwrap(),
        published
    );
    Catalog::cancel_rate_card_version_mixed_audited(&rt, 60001, cancel, cancel_audit)
        .await
        .unwrap();
    let cancelled = Catalog::get_rate_card_mixed(&rt, 60001, 100).await.unwrap();
    assert_eq!(cancelled.versions[0], original.versions[0]);
    assert_eq!(cancelled.versions[1].cancelled_at(), Some(100));

    let target = OperationTarget::PricingSchedule { id: 61001 };
    let create = audit(
        90004,
        OperationKind::PricingScheduleCreate,
        target.clone(),
        Some(0),
        summary(Some(61002), None, None, Some(100)),
    );
    fail_audit(db, true).await;
    assert!(
        Schedule::insert_with_initial_version_audited(&rt, schedule(), 100, create.clone())
            .await
            .is_err()
    );
    assert_eq!(count(db, "pricing_schedule", "id=61001"), 0);
    fail_audit(db, false).await;
    Schedule::insert_with_initial_version_audited(&rt, schedule(), 100, create)
        .await
        .unwrap();
    let original = Schedule::get(&rt, 61001, 100).await.unwrap();
    let mut root = original.root.clone();
    root.revision = 1;
    root.name = "private-new-name".into();
    let update = audit(
        90005,
        OperationKind::PricingScheduleUpdate,
        target.clone(),
        Some(1),
        summary(None, None, None, None),
    );
    fail_audit(db, true).await;
    assert!(
        Schedule::update_root_audited(&rt, root.clone(), 0, 100, update.clone())
            .await
            .is_err()
    );
    fail_audit(db, false).await;
    assert_eq!(Schedule::get(&rt, 61001, 100).await.unwrap(), original);
    Schedule::update_root_audited(&rt, root, 0, 100, update)
        .await
        .unwrap();
    let loaded = Schedule::get(&rt, 61001, 100).await.unwrap();
    let plan = loaded
        .plan_version(1, 61003, 300, schedule_payload(), 100)
        .unwrap();
    let publish = audit(
        90006,
        OperationKind::PricingScheduleVersionCreate,
        target.clone(),
        Some(2),
        summary(Some(61003), None, None, Some(300)),
    );
    fail_audit(db, true).await;
    assert!(
        Schedule::commit_version_audited(&rt, 61001, plan.clone(), 100, publish.clone())
            .await
            .is_err()
    );
    fail_audit(db, false).await;
    assert_eq!(Schedule::get(&rt, 61001, 100).await.unwrap(), loaded);
    Schedule::commit_version_audited(&rt, 61001, plan, 100, publish)
        .await
        .unwrap();
    let published = Schedule::get(&rt, 61001, 100).await.unwrap();
    let plan = published
        .plan_cancel(2, 61003, 100, "private-cancel-reason".into())
        .unwrap();
    let cancel = audit(
        90007,
        OperationKind::PricingScheduleVersionCancel,
        target,
        Some(3),
        summary(Some(61003), None, None, Some(300)),
    );
    fail_audit(db, true).await;
    assert!(
        Schedule::cancel_version_audited(&rt, 61001, plan.clone(), cancel.clone())
            .await
            .is_err()
    );
    fail_audit(db, false).await;
    assert_eq!(Schedule::get(&rt, 61001, 100).await.unwrap(), published);
    Schedule::cancel_version_audited(&rt, 61001, plan, cancel)
        .await
        .unwrap();
    assert_eq!(
        Schedule::get(&rt, 61001, 100).await.unwrap().versions[0],
        original.versions[0]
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
    let target = OperationTarget::PricingAdjustment {
        model_id: 30001,
        id: 62001,
    };
    let create = audit(
        90008,
        OperationKind::PricingAdjustmentCreate,
        target.clone(),
        None,
        summary(None, Some(0), None, Some(200)),
    );
    fail_audit(db, true).await;
    assert!(
        Catalog::insert_adjustment_audited(&rt, value.clone(), create.clone())
            .await
            .is_err()
    );
    assert_eq!(count(db, "pricing_adjustment", "id=62001"), 0);
    fail_audit(db, false).await;
    Catalog::insert_adjustment_audited(&rt, value.clone(), create)
        .await
        .unwrap();
    let stop = audit(
        90009,
        OperationKind::PricingAdjustmentStop,
        target,
        None,
        summary(None, Some(0), None, Some(250)),
    );
    fail_audit(db, true).await;
    assert!(
        Catalog::stop_adjustment_audited(&rt, 62001, 250, stop.clone())
            .await
            .is_err()
    );
    fail_audit(db, false).await;
    assert_eq!(
        Catalog::list_adjustments(&rt, Some(30001)).await.unwrap(),
        vec![value.clone()]
    );
    Catalog::stop_adjustment_audited(&rt, 62001, 250, stop)
        .await
        .unwrap();
    let value = PricingAdjustmentV2 {
        id: 62002,
        starts_at: 400,
        ends_at: 500,
        ..value
    };
    Catalog::insert_adjustment(&rt, value).await.unwrap();
    let delete = audit(
        90010,
        OperationKind::PricingAdjustmentDelete,
        OperationTarget::PricingAdjustment {
            model_id: 30001,
            id: 62002,
        },
        None,
        summary(None, Some(0), None, Some(400)),
    );
    fail_audit(db, true).await;
    assert!(
        Catalog::delete_adjustment_audited(&rt, 62002, 100, delete.clone())
            .await
            .is_err()
    );
    assert_eq!(count(db, "pricing_adjustment", "id=62002"), 1);
    fail_audit(db, false).await;
    Catalog::delete_adjustment_audited(&rt, 62002, 100, delete)
        .await
        .unwrap();

    let pair = FxRatePair::try_new(usd(), CurrencyCode::parse("CNY").unwrap()).unwrap();
    let ratio = FxRatio::try_new(7, 1).unwrap();
    let input = FxManualObservationInput::try_new(
        uuid::Uuid::new_v4(),
        pair.clone(),
        ratio,
        "private-manual-reason",
        100,
        chrono::NaiveDate::from_ymd_opt(2026, 10, 2).unwrap(),
    )
    .unwrap();
    let manual = audit(
        90011,
        OperationKind::FxManualRecord,
        OperationTarget::Fx {},
        None,
        AuditSummary::Fx {
            base_currency: Some(usd()),
            quote_currency: Some(CurrencyCode::parse("CNY").unwrap()),
            rate_numerator: Some(7),
            rate_denominator: Some(1),
            automatic_enabled: None,
        },
    );
    let before = Fx::load_source_state(&rt).await.unwrap();
    let observations_before = count(db, "fx_rate_observation", "1=1");
    let facts_before = count(db, "fx_rate_fact", "1=1");
    fail_audit(db, true).await;
    assert!(
        Fx::append_manual_audited(&rt, input.clone(), manual.clone())
            .await
            .is_err()
    );
    assert_eq!(count(db, "fx_rate_observation", "1=1"), observations_before);
    assert_eq!(count(db, "fx_rate_fact", "1=1"), facts_before);
    assert_eq!(Fx::load_source_state(&rt).await.unwrap(), before);
    fail_audit(db, false).await;
    let result = Fx::append_manual_audited(&rt, input.clone(), manual.clone())
        .await
        .unwrap();
    assert!(result.created);
    assert!(
        !Fx::append_manual_audited(&rt, input, manual)
            .await
            .unwrap()
            .created
    );
    let current_state = result.source_state;
    let enabled = !current_state.automatic_enabled;
    let configure = audit(
        90012,
        OperationKind::FxSourceConfigure,
        OperationTarget::Fx {},
        Some(current_state.revision + 1),
        AuditSummary::Fx {
            base_currency: None,
            quote_currency: None,
            rate_numerator: None,
            rate_denominator: None,
            automatic_enabled: Some(enabled),
        },
    );
    fail_audit(db, true).await;
    assert!(
        Fx::configure_automatic_source_audited(
            &rt,
            current_state.revision,
            enabled,
            100,
            configure.clone()
        )
        .await
        .is_err()
    );
    fail_audit(db, false).await;
    assert_eq!(Fx::load_source_state(&rt).await.unwrap(), current_state);
    let configured = Fx::configure_automatic_source_audited(
        &rt,
        current_state.revision,
        enabled,
        100,
        configure.clone(),
    )
    .await
    .unwrap();
    assert_eq!(configured.revision, current_state.revision + 1);
    // A no-op source command does not require or append a fictitious new revision.
    assert_eq!(
        Fx::configure_automatic_source_audited(&rt, configured.revision, enabled, 101, configure)
            .await
            .unwrap(),
        configured
    );
    assert_eq!(count(db, "cost_fact", "1=1"), financial_before);
    assert_eq!(
        count(db, "operation_audit", "id BETWEEN 90001 AND 90012"),
        12
    );
    for id in 90001..=90012 {
        let record = OperationAuditRepository::get(
            &rt,
            OperationId::new(id).unwrap(),
            OperationReadScope::from_verified_actor(actor(7, UserRole::Manager)),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(record.stages.len(), 1);
        assert_eq!(record.stages[0].phase(), OperationPhase::Committed);
        let safe = serde_json::to_string(&record.operation).unwrap();
        assert!(!safe.contains("private-") && !safe.contains("Asia/Shanghai"));
    }
    db.execute_batch("UPDATE fx_rate_source_state SET revision=9223372036854775807 WHERE id=1;")
        .await
        .unwrap();
    let max_noop = audit(
        90013,
        OperationKind::FxSourceConfigure,
        OperationTarget::Fx {},
        Some(i64::MAX),
        AuditSummary::Fx {
            base_currency: None,
            quote_currency: None,
            rate_numerator: None,
            rate_denominator: None,
            automatic_enabled: Some(enabled),
        },
    );
    assert_eq!(
        Fx::configure_automatic_source_audited(&rt, i64::MAX, enabled, 101, max_noop)
            .await
            .unwrap()
            .revision,
        i64::MAX
    );
    assert_eq!(count(db, "operation_audit", "id=90013"), 0);
}

#[tokio::test]
async fn sqlite_pricing_schedule_adjustment_and_fx_commit_atomically_with_audit() {
    contract(&TestDatabase::new_sqlite_default("pricing-audit.sqlite").await).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_operation_audit_test"]
async fn postgres17_pricing_schedule_adjustment_and_fx_commit_atomically_with_audit() {
    contract(&TestDatabase::new_postgres(&pg_url()).await).await;
}
