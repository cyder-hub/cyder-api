use super::*;
use cyder_database::TestDatabase;
use cyder_domain::cost::rate_card::{
    v2::RateCardRootV2,
    v3::{RateCardAggregateMixed, RateCardVersionAny, RateCardVersionV3},
};
use serde_json::{Value, json};

pub(crate) fn pricing_payload() -> Value {
    json!({"standard":{"tier_basis":null,"base":{"min_basis_quantity":0,"items":[
        {"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":5,"pricing_quantity":1},"charge_trigger":"UPSTREAM_DISPATCHED"},
        {"selector":{"kind":"USAGE","key":cyder_domain::usage::v2::TOKEN_INPUT_STANDARD},"unit_price":{"mode":"FLAT","amount_picos":3,"pricing_quantity":2},"charge_trigger":null}
    ]},"tiers":[]},"scheduled":null})
}

pub(crate) fn model_request(at: i64) -> ModelPriceSimulationRequest {
    serde_json::from_value(json!({"expected_model_revision":0,"expected_profile_revision":0,"scene":"CONVERSATION","pricing_at":at,"usage":{"quantities":[{"key":cyder_domain::usage::v2::TOKEN_INPUT_STANDARD,"value":{"state":"KNOWN","quantity":"3"}}],"images":[]}})).unwrap()
}

pub(crate) async fn fixture(name: &str) -> (TestDatabase, Arc<CatalogService>) {
    let db = TestDatabase::new_sqlite_default(name).await;
    db.execute_batch("BEGIN;
       INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(1,2,'simulation','Simulation',0,1,1);
       INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,1,'Simulation',TRUE,'QUEUE',1,'DEEPSEEK',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
       INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(10,1,11,'model',0,1,1);
       INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(11,10,1,1,'model','upstream',FALSE,TRUE,1);
       INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
       COMMIT;").await.unwrap();
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        serde_json::from_value(pricing_payload()).unwrap(),
    )
    .unwrap();
    CatalogV2Repository::insert_rate_card_v3(
        &db.runtime(),
        RateCardAggregateMixed {
            root: RateCardRootV2 {
                id: 200,
                name_key: "simulation".into(),
                name: "Simulation".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            current_version_id: 201,
            versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
                id: 201,
                rate_card_id: 200,
                version_no: 1,
                effective_from: 10,
                pricing_schema_version: 3,
                pricing_payload: pricing.canonical().into(),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            })],
        },
        2,
    )
    .await
    .unwrap();
    db.execute_batch("BEGIN; INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(30,10,'CONVERSATION',31,0,1,1); INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(31,30,10,1,'COST_ONLY',200,1); COMMIT;")
        .await
        .unwrap();
    let catalog = Arc::new(CatalogService::new(db.runtime(), true).await);
    (db, catalog)
}

#[tokio::test]
async fn saved_disabled_model_and_draft_share_price_and_preserve_every_business_table() {
    use diesel::{Connection, RunQueryDsl};
    #[derive(diesel::QueryableByName)]
    struct ChangeCount {
        #[diesel(sql_type=diesel::sql_types::BigInt)]
        changes: i64,
    }
    let (db, catalog) = fixture("price-simulation-readonly.sqlite").await;
    let runtime = db.runtime();
    let mut connection = diesel::SqliteConnection::establish(db.database_url()).unwrap();
    // A database-level authorizer substitute: install abort triggers on every
    // business table, proving the whole read path cannot insert/update/delete.
    #[derive(diesel::QueryableByName)]
    struct Table {
        #[diesel(sql_type=diesel::sql_types::Text)]
        name: String,
    }
    let tables = diesel::sql_query(
        "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
    )
    .load::<Table>(&mut connection)
    .unwrap();
    for (i, table) in tables.iter().enumerate() {
        for op in ["INSERT", "UPDATE", "DELETE"] {
            db.execute_batch(format!("CREATE TRIGGER simulation_readonly_{i}_{op} BEFORE {op} ON \"{}\" BEGIN SELECT RAISE(ABORT,'simulation attempted business write'); END;",table.name.replace('"',"\"\""))).await.unwrap();
        }
    }
    let before = diesel::sql_query("SELECT total_changes() AS changes")
        .get_result::<ChangeCount>(&mut connection)
        .unwrap()
        .changes;
    let generation = catalog.pricing_generation();
    let model = simulate_model(&catalog, &runtime, 10, model_request(10))
        .await
        .unwrap();
    assert_eq!(model.coverage, PriceCalculationCoverage::Complete);
    assert_eq!(model.subtotal_after_adjustment_picos.as_deref(), Some("10"));
    assert_eq!(model.context.rate_card_version_id, Some(201));
    let draft: DraftPriceSimulationRequest = serde_json::from_value(json!({"scene":"CONVERSATION","currency":"USD","pricing_at":10,"pricing_payload":pricing_payload(),"usage":{"quantities":[{"key":cyder_domain::usage::v2::TOKEN_INPUT_STANDARD,"value":{"state":"KNOWN","quantity":"3"}}]}})).unwrap();
    let draft = simulate_draft(&catalog, draft).await.unwrap();
    assert_eq!(
        draft.subtotal_after_adjustment_picos,
        model.subtotal_after_adjustment_picos
    );
    assert_eq!(
        serde_json::to_value(&draft.lines).unwrap(),
        serde_json::to_value(&model.lines).unwrap()
    );
    assert!(draft.context.model_id.is_none());
    assert!(draft.adjustment_factor_ppm.is_none());
    assert_eq!(catalog.pricing_generation(), generation);
    let after = diesel::sql_query("SELECT total_changes() AS changes")
        .get_result::<ChangeCount>(&mut connection)
        .unwrap()
        .changes;
    assert_eq!(before, after);
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn missing_price_revision_conflicts_and_active_publications_are_explained() {
    let (db, catalog) = fixture("price-simulation-context.sqlite").await;
    let runtime = db.runtime();
    let early = simulate_model(&catalog, &runtime, 10, model_request(9))
        .await
        .unwrap();
    assert!(matches!(
        early.unavailable_reason,
        Some(SimulationUnavailableReason::MissingEffectiveRateCardVersion)
    ));
    assert!(early.subtotal_after_adjustment_picos.is_none());
    let mut stale = model_request(10);
    stale.expected_profile_revision = 1;
    assert!(matches!(
        simulate_model(&catalog, &runtime, 10, stale).await,
        Err(PriceSimulationError::ContextConflict)
    ));
    let fence = catalog.begin_pricing_write().await;
    assert!(matches!(
        simulate_model(&catalog, &runtime, 10, model_request(10)).await,
        Err(PriceSimulationError::ContextConflict)
    ));
    drop(fence);
    assert!(matches!(
        simulate_model(&catalog, &runtime, 999, model_request(10)).await,
        Err(PriceSimulationError::NotFound)
    ));
    db.execute_batch("BEGIN; INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,created_at) VALUES(32,30,10,2,'COST_ONLY',2); UPDATE model_billing_profile SET current_version_id=32,revision=1,updated_at=2 WHERE id=30; COMMIT;")
        .await
        .unwrap();
    let mut absent_request = model_request(10);
    absent_request.expected_profile_revision = 1;
    let absent = simulate_model(&catalog, &runtime, 10, absent_request)
        .await
        .unwrap();
    assert!(matches!(
        absent.unavailable_reason,
        Some(SimulationUnavailableReason::MissingBinding)
    ));
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn all_accounting_modes_keep_the_same_price_and_adjustment_interval_is_half_open() {
    use cyder_domain::cost::{accounting::AccountingMode, rate_card::v2::PricingAdjustmentV2};
    let (db, catalog) = fixture("price-simulation-four-modes.sqlite").await;
    let runtime = db.runtime();
    let guard = catalog.begin_pricing_write().await;
    CatalogV2Repository::insert_adjustment(
        &runtime,
        PricingAdjustmentV2 {
            id: 300,
            model_id: 10,
            name: "Half".into(),
            description: None,
            factor_ppm: 500_000,
            starts_at: 100,
            ends_at: 200,
            stopped_at: Some(150),
            created_at: 50,
        },
    )
    .await
    .unwrap();
    drop(guard);
    for (index, mode) in AccountingMode::ALL.iter().enumerate() {
        let version = 400 + index;
        let guard = catalog.begin_accounting_write().await;
        db.execute_batch(format!("BEGIN; INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES({version},30,10,{},'{mode}',200,50); UPDATE model_billing_profile SET current_version_id={version},revision={},updated_at=50 WHERE id=30; COMMIT;",index+2,index+1)).await.unwrap();
        drop(guard);
        for (at, expected, factor) in [
            (99, "10", None),
            (100, "5", Some(500_000)),
            (149, "5", Some(500_000)),
            (150, "10", None),
        ] {
            let mut request = model_request(at);
            request.expected_profile_revision = (index + 1) as i64;
            let result = simulate_model(&catalog, &runtime, 10, request)
                .await
                .unwrap();
            assert_eq!(
                result.subtotal_after_adjustment_picos.as_deref(),
                Some(expected),
                "{mode} at {at}"
            );
            assert_eq!(result.adjustment_factor_ppm, factor);
            assert_eq!(result.lines.len(), 2);
        }
    }
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn publication_during_model_resolution_rejects_mixed_context_even_after_fence_closes() {
    for accounting in [false, true] {
        let (db, catalog) = fixture(if accounting {
            "simulation-accounting-race.sqlite"
        } else {
            "simulation-pricing-race.sqlite"
        })
        .await;
        let runtime = db.runtime();
        let reached = Arc::new(tokio::sync::Notify::new());
        let resume = Arc::new(tokio::sync::Notify::new());
        let c = catalog.clone();
        let r = runtime.clone();
        let reached_task = reached.clone();
        let resume_task = resume.clone();
        let task = tokio::spawn(async move {
            simulate_model_read(&c, &r, 10, model_request(10), async move {
                reached_task.notify_one();
                resume_task.notified().await;
            })
            .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), reached.notified())
            .await
            .unwrap();
        if accounting {
            let fence = catalog.begin_accounting_write().await;
            db.execute_batch("UPDATE model_billing_profile SET revision=revision+1 WHERE id=30;")
                .await
                .unwrap();
            drop(fence);
        } else {
            drop(catalog.begin_pricing_write().await);
        }
        resume.notify_one();
        assert!(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(5), task)
                .await
                .unwrap()
                .unwrap(),
            Err(PriceSimulationError::ContextConflict)
        ));
        runtime.close_and_drain().await;
    }
}

#[tokio::test]
async fn published_card_boundaries_and_cancelled_future_versions_follow_production_selection() {
    let (db, catalog) = fixture("simulation-version-boundaries.sqlite").await;
    let runtime = db.runtime();
    let aggregate = CatalogV2Repository::get_rate_card_mixed(&runtime, 200, 20)
        .await
        .unwrap();
    let mut payload = pricing_payload();
    payload["standard"]["base"]["items"][0]["unit_price"]["amount_picos"] = json!(15);
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        serde_json::from_value(payload).unwrap(),
    )
    .unwrap();
    let plan = aggregate.plan_v3_version(0, 202, 100, pricing, 20).unwrap();
    let fence = catalog.begin_pricing_write().await;
    CatalogV2Repository::commit_rate_card_version_v3(
        &runtime,
        200,
        BillingScene::Conversation,
        plan,
        20,
    )
    .await
    .unwrap();
    drop(fence);
    for (at, id, total) in [(99, 201, "10"), (100, 202, "20")] {
        let result = simulate_model(&catalog, &runtime, 10, model_request(at))
            .await
            .unwrap();
        assert_eq!(result.context.rate_card_version_id, Some(id));
        assert_eq!(
            result.subtotal_after_adjustment_picos.as_deref(),
            Some(total)
        );
    }
    let aggregate = CatalogV2Repository::get_rate_card_mixed(&runtime, 200, 50)
        .await
        .unwrap();
    let plan = aggregate
        .plan_cancel(1, 202, 50, "cancel future".into())
        .unwrap();
    let fence = catalog.begin_pricing_write().await;
    CatalogV2Repository::cancel_rate_card_version_mixed(&runtime, 200, plan)
        .await
        .unwrap();
    drop(fence);
    let cancelled = simulate_model(&catalog, &runtime, 10, model_request(100))
        .await
        .unwrap();
    assert_eq!(cancelled.context.rate_card_version_id, Some(201));
    assert_eq!(
        cancelled.subtotal_after_adjustment_picos.as_deref(),
        Some("10")
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn unsaved_periodic_draft_uses_saved_schedule_and_both_dst_fallback_occurrences() {
    use cyder_database::pricing_schedule::PricingScheduleRepository;
    use cyder_domain::cost::pricing_schedule::*;
    let (db, catalog) = fixture("simulation-dst-schedule.sqlite").await;
    let runtime = db.runtime();
    let payload=ValidatedPricingScheduleV1::try_new(serde_json::from_value(json!({"timezone":"America/New_York","rules":[{"rule_key":"one","name":"One","day_kind":"EVERY_DAY","intervals":[{"start_minute":60,"end_minute":120}]}],"include_dates":[],"exclude_dates":[]})).unwrap()).unwrap();
    PricingScheduleRepository::insert_with_initial_version(
        &runtime,
        PricingScheduleAggregateV1 {
            root: PricingScheduleRootV1 {
                id: 50,
                name_key: "simulation".into(),
                name: "Simulation".into(),
                description: None,
                current_version_id: Some(51),
                revision: 0,
                created_at: 1,
                updated_at: 1,
                archived_at: None,
            },
            versions: vec![PricingScheduleVersionV1 {
                id: 51,
                schedule_id: 50,
                version_no: 1,
                effective_from: 10,
                created_at: 1,
                cancelled_at: None,
                cancellation_reason: None,
                schema_version: 1,
                canonical_payload: payload.canonical().into(),
                payload_digest: payload.digest(),
            }],
        },
        2,
    )
    .await
    .unwrap();
    let default = pricing_payload()["standard"].clone();
    let mut alternate = default.clone();
    alternate["base"]["items"][0]["unit_price"]["amount_picos"] = json!(1);
    let pricing = json!({"standard":null,"scheduled":{"default_profile":default,"alternate_profile":alternate,"schedule_id":50}});
    let at = |value: &str| {
        chrono::DateTime::parse_from_rfc3339(value)
            .unwrap()
            .timestamp_millis()
    };
    for (at, total, matched) in [
        (at("2026-11-01T05:30:00Z"), "1", true),
        (at("2026-11-01T06:30:00Z"), "1", true),
        (at("2026-11-01T07:00:00Z"), "5", false),
    ] {
        let request=serde_json::from_value(json!({"scene":"CONVERSATION","currency":"CNY","pricing_at":at,"pricing_payload":pricing,"usage":{}})).unwrap();
        let result = simulate_draft(&catalog, request).await.unwrap();
        assert_eq!(
            result.subtotal_after_adjustment_picos.as_deref(),
            Some(total)
        );
        let selection = result.context.schedule.unwrap();
        assert_eq!(selection.version_id, 51);
        assert_eq!(selection.matched, matched);
        assert!(result.context.valid_until.unwrap() > at);
    }
    let request=serde_json::from_value(json!({"scene":"CONVERSATION","currency":"CNY","pricing_at":9,"pricing_payload":pricing,"usage":{}})).unwrap();
    let missing = simulate_draft(&catalog, request).await.unwrap();
    assert!(matches!(
        missing.unavailable_reason,
        Some(SimulationUnavailableReason::MissingEffectiveScheduleVersion)
    ));
    assert_eq!(missing.currency.unwrap().as_str(), "CNY");
    assert_eq!(missing.context.valid_until, Some(10));
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn saved_historical_v2_prices_are_read_without_adapting_or_rewriting_the_card() {
    use cyder_domain::cost::rate_card::v2::{RateCardAggregateV2, RateCardVersionV2};
    let (db, catalog) = fixture("simulation-retained-v2.sqlite").await;
    let runtime = db.runtime();
    let pricing = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        serde_json::from_value(pricing_payload()).unwrap(),
    )
    .unwrap();
    let hash = pricing.digest();
    CatalogV2Repository::insert_rate_card(
        &runtime,
        RateCardAggregateV2 {
            root: RateCardRootV2 {
                id: 900,
                name_key: "retained".into(),
                name: "Retained".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("EUR").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV2 {
                id: 901,
                rate_card_id: 900,
                version_no: 1,
                effective_from: 10,
                pricing_schema_version: 2,
                pricing_payload: pricing.canonical().into(),
                payload_hash: hash,
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        2,
    )
    .await
    .unwrap();
    db.execute_batch("BEGIN; INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(32,30,10,2,'VALUATION_ONLY',900,2); UPDATE model_billing_profile SET current_version_id=32,revision=1,updated_at=2 WHERE id=30; COMMIT;").await.unwrap();
    let mut request = model_request(10);
    request.expected_profile_revision = 1;
    let result = simulate_model(&catalog, &runtime, 10, request)
        .await
        .unwrap();
    assert_eq!(result.context.rate_card_schema_version, Some(2));
    assert_eq!(result.context.pricing_digest, Some(hash.to_hex()));
    assert_eq!(result.currency.unwrap().as_str(), "EUR");
    assert_eq!(
        result.subtotal_after_adjustment_picos.as_deref(),
        Some("10")
    );
    let retained = CatalogV2Repository::get_rate_card_mixed(&runtime, 900, 10)
        .await
        .unwrap();
    assert_eq!(retained.root.revision, 0);
    assert!(
        matches!(&retained.versions[0],RateCardVersionAny::V2(value) if value.payload_hash==hash)
    );
    runtime.close_and_drain().await;
}
