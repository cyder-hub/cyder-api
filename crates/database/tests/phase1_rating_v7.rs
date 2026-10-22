//! M10-only SQL parent fixtures exercise the actual Current cost writer/readers.
//! These are not V21 terminal-envelope or writer-owner acceptance tests (task24).
#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase, cost_v7::PreparedCostFactV7, query_v2::QueryV2Repository,
    runtime::DatabaseBackendKind,
};
use cyder_domain::{
    cost::{
        rate_card::{CurrencyCode, v4::*},
        rating::v7::*,
    },
    model::BillingScene,
};
#[path = "fixtures/phase1_cost_v7.rs"]
mod cost_fixture;
use cost_fixture::{AT, assert_m10, parent, profile, setup, usage};
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(
                TestDatabase::new_sqlite_source16_default(concat!(stringify!($sq), ".sqlite"))
                    .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $pg() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            TestDatabase::validate_phase1_postgres_url(&url).unwrap();
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_database_refactor_phase1_test",
                "postgres",
            );
            $case(TestDatabase::new_postgres_source16(&url).await).await;
        }
    };
}
async fn standard_roundtrip(db: TestDatabase) {
    let context = setup(&db, false).await;
    let usage = usage(&context, false);
    let cost = rate_cost_fact_v7(&usage, &context).unwrap();
    assert_eq!(cost.components()[0].adjusted_amount_picos, Some(175));
    parent(&db, &context, 23000).await;
    let prepared =
        PreparedCostFactV7::try_new(23000, AT + 1, &usage, context, cost.clone()).unwrap();
    prepared.persist_for_test(&db).await.unwrap();
    let components = QueryV2Repository::load_cost_components(&db, 23000)
        .await
        .unwrap();
    assert_eq!(components.len(), 1);
    assert_eq!(components[0].source_amount_picos, Some(175));
    assert_eq!(components[0].rate_card_schema_version, Some(4));
    assert_eq!(components[0].rate_card_version_id, Some(22101));
    assert!(components[0].schedule.is_none());
    let lines = QueryV2Repository::load_cost_lines(&db, 23000)
        .await
        .unwrap();
    assert_eq!(lines.iter().map(|l| l.amount_picos).sum::<i64>(), 175);
    assert_eq!(lines.len(), 3);
    assert_m10(&db);
    assert!(
        db.execute_batch("UPDATE cost_fact SET schema_version=6 WHERE request_record_id=23000")
            .await
            .is_err()
    );
    assert!(
        db.execute_batch("DELETE FROM cost_component WHERE request_record_id=23000")
            .await
            .is_err()
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_cost_v7_standard,
    postgres17_phase1_cost_v7_standard,
    standard_roundtrip
);
async fn scheduled_roundtrip_and_fk(db: TestDatabase) {
    let context = setup(&db, true).await;
    let usage = usage(&context, false);
    let cost = rate_cost_fact_v7(&usage, &context).unwrap();
    assert_eq!(cost.components()[0].adjusted_amount_picos, Some(700));
    parent(&db, &context, 23000).await;
    PreparedCostFactV7::try_new(23000, AT + 1, &usage, context.clone(), cost.clone())
        .unwrap()
        .persist_for_test(&db)
        .await
        .unwrap();
    let rows = QueryV2Repository::load_cost_components(&db, 23000)
        .await
        .unwrap();
    let reference = rows[0].schedule.as_ref().unwrap();
    assert_eq!(
        (
            reference.schedule_id,
            reference.version_id,
            reference.matched
        ),
        (22000, 22001, true)
    );
    assert_eq!(
        reference.digest,
        cost.components()[0].schedule.as_ref().unwrap().digest
    );
    assert_eq!(rows[0].source_amount_picos, Some(700));
    parent(&db, &context, 23001).await;
    let sql = format!(
        "INSERT INTO cost_fact VALUES(23001,7,'RATED',{AT},zeroblob(32),zeroblob(32),{AT}+1); INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile) VALUES(23001,1,'RATED','COST_ONLY','CONVERSATION','USD',700,700,22100,22101,'PERIODIC_ALTERNATE'); INSERT INTO cost_component_schedule_ref(request_record_id,component_ordinal,rate_card_id,rate_card_version_id,schedule_id,schedule_version_id,schedule_sha256,matched) SELECT 23001,1,22100,22101,22002,22003,canonical_sha256,TRUE FROM pricing_schedule_version WHERE id=22003;"
    );
    let sql = if db.backend() == DatabaseBackendKind::Postgres {
        sql.replace("zeroblob(32)", "decode(repeat('00',32),'hex')")
    } else {
        sql
    };
    let error = db
        .execute_transactional_fixture_batch(sql)
        .await
        .unwrap_err();
    assert!(
        format!("{error:?}")
            .to_ascii_lowercase()
            .contains("foreign key"),
        "{error:?}"
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_fact WHERE request_record_id=23001"
        ),
        vec!["0"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_cost_v7_schedule,
    postgres17_phase1_cost_v7_schedule,
    scheduled_roundtrip_and_fk
);
async fn unknown_and_forged_price(db: TestDatabase) {
    let context = setup(&db, false).await;
    let observed = usage(&context, true);
    let cost = rate_cost_fact_v7(&observed, &context).unwrap();
    assert!(cost.components()[0].adjusted_amount_picos.is_none());
    parent(&db, &context, 23000).await;
    PreparedCostFactV7::try_new(23000, AT + 1, &observed, context.clone(), cost)
        .unwrap()
        .persist_for_test(&db)
        .await
        .unwrap();
    let rows = QueryV2Repository::load_cost_components(&db, 23000)
        .await
        .unwrap();
    assert_eq!(rows[0].source_amount_picos, None);
    assert_eq!(rows[0].rating_status, "UNRATED");
    assert!(
        !QueryV2Repository::load_cost_issues(&db, 23000)
            .await
            .unwrap()
            .is_empty()
    );
    let mut c = context.components()[0].clone();
    let altered = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV4 {
            standard: Some(profile(true, 3)),
            scheduled: None,
        },
    )
    .unwrap();
    c.pricing = FrozenComponentPricingV2::Ready(FrozenValuationPriceV2 {
        rate_card: FrozenRateCardV4::try_new(
            22100,
            22101,
            AT,
            CurrencyCode::parse("USD").unwrap(),
            altered,
            None,
            BillingScene::Conversation,
            AT,
        )
        .unwrap(),
        adjustment: None,
        dispatch_price_issues: vec![],
    });
    let forged =
        RatingContextV6::try_new("00000000-0000-0000-0000-000000023001", AT, None, vec![c])
            .unwrap();
    let observed = usage(&forged, false);
    let cost = rate_cost_fact_v7(&observed, &forged).unwrap();
    parent(&db, &forged, 23001).await;
    assert!(
        PreparedCostFactV7::try_new(23001, AT + 1, &observed, forged, cost)
            .unwrap()
            .persist_for_test(&db)
            .await
            .is_err()
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_fact WHERE request_record_id=23001"
        ),
        vec!["0"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_cost_v7_unknown,
    postgres17_phase1_cost_v7_unknown,
    unknown_and_forged_price
);
