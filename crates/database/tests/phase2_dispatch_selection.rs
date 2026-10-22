//! Independent connections prove committed selection and snapshot boundaries.
use cyder_database::{
    TestDatabase,
    catalog_v2::rate_card_json::v5::{PricingReadBarrierV5, RateCardPricingRepositoryV5 as Cards},
    fx_rate::v2::FxRateRepositoryV2 as Fx,
    test_support::phase2_source28_postgres as pg,
};
use cyder_domain::{
    cost::rate_card::{ChargeTrigger, CurrencyCode, v2::PriceSelectorV2, v5::*},
    fx::{FxRatio, v2::FxFactCandidateV2},
    model::BillingScene,
};
use diesel::{Connection, connection::SimpleConnection};
use std::{sync::Arc, time::Duration};

fn aggregate() -> RateCardAggregateV5 {
    let payload = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV5::Flat { amount_picos: 10 },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    RateCardAggregateV5 {
        root: RateCardRootV5 {
            id: 100,
            name_key: "selection".into(),
            name: "Selection".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("CNY").unwrap(),
            revision: 0,
            archived_at: None,
            created_at: 1,
            updated_at: 1,
        },
        versions: vec![RateCardVersionV5 {
            id: 101,
            rate_card_id: 100,
            effective_from: 10,
            pricing_schema_version: 5,
            pricing_payload: payload.canonical().into(),
            schedule_id: None,
            payload_hash: payload.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 1,
        }],
    }
}
async fn pg_db() -> TestDatabase {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("owned phase2 PG17 URL");
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    TestDatabase::new_postgres(&url).await
}
async fn timeline(db: TestDatabase) {
    Cards::insert_with_initial_version(&db, aggregate(), 10)
        .await
        .unwrap();
    db.execute_batch("INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at) SELECT 102,rate_card_id,200,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,NULL,NULL,20 FROM rate_card_version WHERE id=101;
        INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at) SELECT 103,rate_card_id,150,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,30,'Cancelled future',20 FROM rate_card_version WHERE id=101;").await.unwrap();
    let missing = Cards::get_for_pricing(&db, 100, 9).await.unwrap();
    assert!(missing.effective_version.is_none());
    assert_eq!(missing.next_effective_from, Some(10));
    for at in [10, 149, 150, 199] {
        let s = Cards::get_for_pricing(&db, 100, at).await.unwrap();
        assert_eq!(s.effective_version.unwrap().id, 101);
        assert_eq!(s.next_effective_from, Some(200));
    }
    let future = Cards::get_for_pricing(&db, 100, 200).await.unwrap();
    assert_eq!(future.effective_version.unwrap().id, 102);
    assert_eq!(future.next_effective_from, None);
    assert!(Cards::get_for_pricing(&db, 100, -1).await.is_err());
    db.runtime().close_and_drain().await;
}
async fn snapshot(db: TestDatabase) {
    Cards::insert_with_initial_version(&db, aggregate(), 10)
        .await
        .unwrap();
    let barrier = PricingReadBarrierV5::default();
    let cloned = barrier.clone();
    let runtime = db.runtime();
    let read = tokio::spawn(async move {
        Cards::get_with_barrier_for_test(&runtime, 100, 100, cloned)
            .await
            .unwrap()
    });
    tokio::time::timeout(Duration::from_secs(5), barrier.entered())
        .await
        .unwrap();
    // A separate transaction commits while the actual read-only snapshot is paused.
    db.execute_batch("INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at) SELECT 102,rate_card_id,50,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,NULL,NULL,20 FROM rate_card_version WHERE id=101").await.unwrap();
    barrier.release();
    let old = read.await.unwrap();
    assert_eq!(old.effective_version.unwrap().id, 101);
    assert_eq!(old.next_effective_from, None);
    assert_eq!(
        Cards::get_for_pricing(&db, 100, 100)
            .await
            .unwrap()
            .effective_version
            .unwrap()
            .id,
        102
    );
    db.runtime().close_and_drain().await;
}
async fn committed_fx(db: TestDatabase) {
    let state = Fx::control(&db).await.unwrap();
    let first = Fx::manual(
        &db,
        state.pair(),
        FxFactCandidateV2::manual(FxRatio::try_new(7, 1).unwrap(), None).unwrap(),
        1_900_000_000_000,
    )
    .await
    .unwrap()
    .state
    .current()
    .unwrap()
    .clone();
    let url = db.database_url().to_owned();
    let postgres = url.starts_with("postgres");
    if postgres {
        pg::validate_url(&url).unwrap();
    }
    let entered = Arc::new(tokio::sync::Notify::new());
    let (release, writer_release) = std::sync::mpsc::sync_channel::<()>(1);
    let signal = entered.clone();
    let writer = std::thread::spawn(move || {
        let sql = "BEGIN; INSERT INTO fx_rate_fact(id,base_currency,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at) VALUES(999,'USD','CNY',8,1,'MANUAL',NULL,NULL,1900000000010)";
        if postgres {
            let mut conn = diesel::PgConnection::establish(&url).unwrap();
            conn.batch_execute(sql).unwrap();
            signal.notify_one();
            writer_release
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            conn.batch_execute("COMMIT").unwrap();
        } else {
            let mut conn = diesel::SqliteConnection::establish(&url).unwrap();
            conn.batch_execute(sql).unwrap();
            signal.notify_one();
            writer_release
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            conn.batch_execute("COMMIT").unwrap();
        }
    });
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    assert_eq!(
        Fx::effective_at(&db, 1_900_000_000_100)
            .await
            .unwrap()
            .unwrap(),
        first,
        "uncommitted fact is invisible"
    );
    release.send(()).unwrap();
    writer.join().unwrap();
    assert_eq!(
        Fx::effective_at(&db, 1_900_000_000_009)
            .await
            .unwrap()
            .unwrap(),
        first
    );
    assert_eq!(
        Fx::effective_at(&db, 1_900_000_000_010)
            .await
            .unwrap()
            .unwrap()
            .id(),
        999
    );
    assert!(
        Fx::effective_at(&db, 1_899_999_999_999)
            .await
            .unwrap()
            .is_none()
    );
    db.runtime().close_and_drain().await;
}

async fn native_lifecycle(db: TestDatabase) {
    let initial = aggregate();
    Cards::insert_with_initial_version(&db, initial.clone(), 10)
        .await
        .unwrap();
    let pricing = initial.versions[0]
        .validated_pricing(&initial.root)
        .unwrap();
    let plan = initial.plan_version(0, 102, 200, pricing, 20).unwrap();
    Cards::commit_version(&db, 100, plan.clone(), 20)
        .await
        .unwrap();
    assert!(matches!(
        Cards::commit_version(&db, 100, plan, 20).await.unwrap_err(),
        cyder_database::catalog_v2::CatalogV2PersistenceError::RevisionConflict
    ));
    let published = Cards::get(&db, 100, 25).await.unwrap();
    assert_eq!(published.root.revision, 1);
    assert_eq!(published.versions.len(), 2);
    assert_eq!(published.future_version(25).unwrap().id, 102);
    let cancel = published
        .plan_cancel(1, 102, 30, "cancel future".into())
        .unwrap();
    Cards::cancel_version(&db, 100, cancel.clone())
        .await
        .unwrap();
    assert!(matches!(
        Cards::cancel_version(&db, 100, cancel).await.unwrap_err(),
        cyder_database::catalog_v2::CatalogV2PersistenceError::RevisionConflict
    ));
    let retained = Cards::get(&db, 100, 35).await.unwrap();
    assert_eq!(retained.root.revision, 2);
    assert_eq!(retained.versions.len(), 2);
    assert_eq!(retained.versions[1].cancelled_at, Some(30));
    assert_eq!(
        retained.versions[1].payload_hash,
        published.versions[1].payload_hash
    );
    assert!(retained.future_version(35).is_none());
    assert_eq!(
        Cards::get_for_pricing(&db, 100, 250)
            .await
            .unwrap()
            .effective_version
            .unwrap()
            .id,
        101
    );
    db.runtime().close_and_drain().await;
}

async fn adjustment_lifecycle(db: TestDatabase) {
    use cyder_database::catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository as Catalog};
    use cyder_domain::cost::rate_card::v2::PricingAdjustmentV2;
    db.execute_transactional_fixture_batch("INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(1,2,'native-adjustments','Native adjustments',0,1,1);
        INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,TRUE,'QUEUE',1,'DEEPSEEK',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
        INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(10,1,11,'native-model',0,1,1);
        INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
        INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(11,10,1,'native-model','native-upstream',FALSE,TRUE,1);").await.unwrap();
    for (id, start, end) in [(50, 100, 150), (51, 200, 300)] {
        Catalog::insert_adjustment(
            &db,
            PricingAdjustmentV2 {
                id,
                model_id: 10,
                name: format!("Native {id}"),
                description: None,
                factor_ppm: 900_000,
                starts_at: start,
                ends_at: end,
                stopped_at: None,
                created_at: 1,
            },
        )
        .await
        .unwrap();
    }
    assert!(matches!(
        Catalog::delete_adjustment(&db, 50, 125).await.unwrap_err(),
        CatalogV2PersistenceError::InvalidBinding
    ));
    Catalog::delete_adjustment(&db, 51, 125).await.unwrap();
    let retained = Catalog::list_adjustments(&db, Some(10)).await.unwrap();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].id, 50);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_native_adjustment_lifecycle() {
    adjustment_lifecycle(
        TestDatabase::new_sqlite_default("pricing-adjustment-native.sqlite").await,
    )
    .await;
}
#[tokio::test]
#[ignore = "dedicated PostgreSQL17 fixture"]
async fn postgres_native_adjustment_lifecycle() {
    adjustment_lifecycle(pg_db().await).await;
}

#[tokio::test]
async fn sqlite_native_lifecycle() {
    native_lifecycle(TestDatabase::new_sqlite_default("pricing-lifecycle.sqlite").await).await;
}
#[tokio::test]
#[ignore = "dedicated PostgreSQL17 fixture"]
async fn postgres_native_lifecycle() {
    native_lifecycle(pg_db().await).await;
}
#[tokio::test]
async fn sqlite_eligible_timeline() {
    timeline(TestDatabase::new_sqlite_default("pricing-timeline.sqlite").await).await;
}
#[tokio::test]
async fn sqlite_read_snapshot() {
    snapshot(TestDatabase::new_sqlite_default("pricing-snapshot.sqlite").await).await;
}
#[tokio::test]
async fn sqlite_committed_fx() {
    committed_fx(TestDatabase::new_sqlite_default("pricing-fx.sqlite").await).await;
}
#[tokio::test]
#[ignore = "dedicated PostgreSQL17 fixture"]
async fn postgres_eligible_timeline() {
    timeline(pg_db().await).await;
}
#[tokio::test]
#[ignore = "dedicated PostgreSQL17 fixture"]
async fn postgres_read_snapshot() {
    snapshot(pg_db().await).await;
}
#[tokio::test]
#[ignore = "dedicated PostgreSQL17 fixture"]
async fn postgres_committed_fx() {
    committed_fx(pg_db().await).await;
}
