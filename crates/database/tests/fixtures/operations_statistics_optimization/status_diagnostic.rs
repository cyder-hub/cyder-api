//! Bounded diagnosis of normal admission/checkout/dispatch versus state SQL.
//! Instrumentation adds formatting cost; these times are not acceptance data.
use crate::{fixture, summary};
use cyder_database::{
    runtime::{DatabaseMeasurement, DatabaseWorkload},
    statistics::StatisticsRepository,
};
use std::time::Instant;

pub async fn run(sqlite: bool) {
    let (db, ids) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Sparse,
        32,
    )
    .await;
    fixture::driver::prepare_pending(&db, &ids).await;
    fixture::driver::drain(&db).await;
    let facts = fixture::observe::source_digest(&db);
    let measurement = DatabaseMeasurement::default();
    db.runtime().set_test_measurement(Some(measurement.clone()));
    // Page first: this pool has not executed the page-status plan yet.
    for round in 0..6 {
        for kind in if round % 2 == 0 {
            ["page", "projection", "noop", "select1"]
        } else {
            ["select1", "noop", "projection", "page"]
        } {
            let mut observations = Vec::new();
            for sample in 0..10 {
                measurement.reset();
                let started = Instant::now();
                match kind {
                    "page" => {
                        StatisticsRepository::operations_state_probe(&db)
                            .await
                            .unwrap();
                    }
                    "projection" => {
                        StatisticsRepository::projection_status(&db).await.unwrap();
                    }
                    "noop" => {
                        db.runtime()
                            .run_test_operation(DatabaseWorkload::Foreground, || {
                                Box::pin(async { Ok(()) })
                            })
                            .await
                            .unwrap();
                    }
                    "select1" => {
                        db.execute_batch("SELECT 1;").await.unwrap();
                    }
                    _ => unreachable!(),
                }
                let wall_us = started.elapsed().as_micros();
                let observed = measurement.snapshot();
                assert_eq!(observed.query_errors, 0);
                assert_eq!(observed.query_format_errors, 0);
                assert_eq!(observed.writes, 0);
                assert_eq!(observed.queries, if kind == "noop" { 0 } else { 1 });
                observations.push(serde_json::json!({"sample":sample,"wall_us":wall_us,"query_us":observed.query_elapsed_us,"cache_preparations":observed.cache_preparations}));
            }
            println!(
                "OPT_STATUS_PHASE {}",
                serde_json::json!({"backend":if sqlite{"sqlite"}else{"postgres17"},"round":round,"warmup":round==0,"kind":kind,"observations":observations,"source_requests":32,"diagnostic_only":true,"note":"noop still includes normal pool validation/admission/dispatch; query timing omits checkout validation; formatting observer adds cost; no ownership bypass"})
            );
        }
    }
    db.runtime().set_test_measurement(None);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    summary::audit(&db);
    db.runtime().close_and_drain().await;
}
