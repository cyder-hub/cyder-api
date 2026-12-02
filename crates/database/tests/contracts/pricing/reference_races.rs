use super::{Cards, CatalogPersistenceError, Fixture};
use cyder_database::catalog::CatalogRepository as Catalog;
use cyder_domain::cost::pricing_adjustment::PricingAdjustment;
use diesel::{Connection, connection::SimpleConnection};
use std::time::Duration;

macro_rules! both {
    ($sqlite:ident, $postgres:ident, $price:expr) => {
        #[tokio::test]
        async fn $sqlite() {
            reference_commits_before_correction(false, $price).await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $postgres() {
            reference_commits_before_correction(true, $price).await;
        }
    };
}
both!(
    sqlite_price_cancellation_waits_for_committing_tool_reference,
    postgres_price_cancellation_waits_for_committing_tool_reference,
    true
);
both!(
    sqlite_adjustment_deletion_waits_for_committing_tool_reference,
    postgres_adjustment_deletion_waits_for_committing_tool_reference,
    false
);

async fn reference_commits_before_correction(postgres: bool, price: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.repository().await;
    let original = super::card();
    if price {
        Cards::insert_with_initial_version(&db, original.clone(), 10)
            .await
            .unwrap();
    } else {
        super::adjustment_cases::seed(&db).await;
        Catalog::insert_adjustment(
            &db,
            PricingAdjustment {
                id: 400,
                model_id: 22,
                name: "Referenced future".into(),
                description: None,
                factor_permille: 0,
                starts_at: 1_800_000_000_100,
                ends_at: 1_800_000_000_200,
                stopped_at: None,
                created_at: 1_800_000_000_000,
            },
        )
        .await
        .unwrap();
    }
    super::record(&mut fixture, false);
    let url = db.database_url().to_owned();
    let (entered, held) = tokio::sync::oneshot::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        let lock = if price {
            "UPDATE rate_card SET revision=revision WHERE id=300"
        } else {
            "UPDATE model SET revision=revision WHERE id=22"
        };
        let references = if price { "301,NULL" } else { "NULL,400" };
        let append = format!(
            "INSERT INTO request_record_tool(request_record_id,tool_ordinal,tool_kind,pricing_status,cost_status,wallet_settlement_status,detail_json,billing_json,rate_card_version_id,pricing_adjustment_id)
             VALUES(1000,0,'SEARCH','NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','{{}}','{{}}',{references})"
        );
        if postgres {
            assert!(cyder_database::test_support::fresh::isolated_postgres_url(
                &url
            ));
            let mut connection = diesel::PgConnection::establish(&url).unwrap();
            connection
                .batch_execute(&format!("BEGIN; SET LOCAL lock_timeout='5s'; {lock}"))
                .unwrap();
            entered.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
            connection
                .batch_execute(&format!("{append}; COMMIT"))
                .unwrap();
        } else {
            let mut connection = diesel::SqliteConnection::establish(&url).unwrap();
            connection
                .batch_execute(&format!(
                    "PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000; BEGIN IMMEDIATE; {lock}"
                ))
                .unwrap();
            entered.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
            connection
                .batch_execute(&format!("{append}; COMMIT"))
                .unwrap();
        }
    });
    tokio::time::timeout(Duration::from_secs(5), held)
        .await
        .unwrap()
        .unwrap();
    let runtime = db.runtime();
    let correction = tokio::spawn(async move {
        if price {
            Cards::cancel_version(
                &runtime,
                300,
                original
                    .plan_cancel(0, 301, 50, "Correct future".into())
                    .unwrap(),
            )
            .await
        } else {
            Catalog::delete_adjustment(&runtime, 400, 1_800_000_000_050).await
        }
    });
    tokio::time::sleep(Duration::from_millis(75)).await;
    let waited = !correction.is_finished();
    release.send(()).unwrap();
    writer.join().unwrap();
    assert!(
        waited,
        "correction must wait for the independent root owner"
    );
    assert!(matches!(
        correction.await.unwrap(),
        Err(CatalogPersistenceError::InvalidBinding)
    ));
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM request_record_tool"),
        "1"
    );
    if price {
        assert_eq!(Cards::get(&db, 300, 50).await.unwrap().root.revision, 0);
    } else {
        assert_eq!(
            Catalog::list_adjustments(&db, Some(22))
                .await
                .unwrap()
                .len(),
            1
        );
    }
    db.runtime().close_and_drain().await;
}
