//! Money refresh phases and rollback use only native append APIs and derived rows.
use crate::fixture;
use cyder_database::{
    query_v2::QueryV2Repository,
    statistics::{StatisticsBatchTestOptions, StatisticsMoneyKind, StatisticsRepository},
};
use std::time::Duration;
fn options() -> StatisticsBatchTestOptions {
    StatisticsBatchTestOptions {
        transaction_budget: Some(Duration::from_secs(20)),
        round_budget: Some(Duration::from_secs(60)),
        ..Default::default()
    }
}
async fn source(db: &cyder_database::TestDatabase, id: i64) {
    for kind in [
        StatisticsMoneyKind::Valuation,
        StatisticsMoneyKind::WalletDebit,
    ] {
        StatisticsRepository::ingest_money_source(db, id, kind, fixture::NOW + 2)
            .await
            .unwrap();
    }
}
fn mask(db: &cyder_database::TestDatabase, id: i64) -> i64 {
    fixture::scalar(
        db,
        &format!(
            "SELECT usd_mask AS value FROM statistics_operations_money_state WHERE request_record_id={id}"
        ),
    )
}
async fn late_usd_phases(sqlite: bool) {
    for order in [["VALUATION", "WALLET_DEBIT"], ["WALLET_DEBIT", "VALUATION"]] {
        let (db, ids) = fixture::populate(
            fixture::fresh_database(sqlite).await,
            fixture::Shape::Sparse,
            16,
        )
        .await;
        let id = 10002;
        source(&db, id).await;
        assert_eq!(mask(&db, id), 0);
        let mut expected_mask = 0;
        for kind in order {
            QueryV2Repository::test_ensure_usd_projection_kind(&db, id, kind, fixture::NOW + 1)
                .await
                .unwrap();
            let facts = fixture::observe::source_digest(&db);
            let result = StatisticsRepository::test_ingest_request_batch(
                &db,
                vec![id, 10003],
                fixture::NOW + 2,
                options(),
            )
            .await
            .unwrap();
            assert!(
                result.failed.is_empty()
                    && result.deferred.is_empty()
                    && result.stopped_with.is_none(),
                "{result:?}"
            );
            expected_mask |= if kind == "VALUATION" { 1 } else { 2 };
            assert_eq!(mask(&db, id), expected_mask);
            fixture::verify::oracle(&db, &[id, 10003]).await;
            // Both original currency rows remain isolated and the completed
            // SOURCE marker loses AWAITING_USD only for the appended kind.
            let marker = if kind == "VALUATION" {
                "VALUATION_SOURCE"
            } else {
                "WALLET_SOURCE"
            };
            assert_eq!(
                fixture::scalar(
                    &db,
                    &format!(
                        "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id={id} AND amount_kind='{marker}' AND status='AWAITING_USD'"
                    )
                ),
                0
            );
            let snapshot = fixture::observe::projection_digest(&db);
            let replay = StatisticsRepository::test_ingest_request_batch(
                &db,
                vec![10003, id],
                fixture::NOW + 2,
                options(),
            )
            .await
            .unwrap();
            assert!(replay.failed.is_empty() && replay.deferred.is_empty());
            assert_eq!(fixture::observe::projection_digest(&db), snapshot);
            assert_eq!(fixture::observe::source_digest(&db), facts);
        }
        fixture::driver::prepare_pending(&db, &ids).await;
        fixture::driver::drain(&db).await;
        fixture::verify::oracle(&db, &ids).await;
        println!(
            "OPT_MONEY {}",
            serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"order":order,"source_requests":16,"independent_usd":"passed","existing_source_mixed_with_new_request":"passed","replay":"passed","oracle":"passed","facts":"preserved"})
        );
        db.runtime().close_and_drain().await;
    }
}
async fn invalid_withdrawal_rolls_back(sqlite: bool, fault: &str) {
    let (db, _) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Dense,
        16,
    )
    .await;
    let id = 10002;
    source(&db, id).await;
    QueryV2Repository::ensure_usd_projection(&db, id, fixture::NOW + 1)
        .await
        .unwrap();
    let facts = fixture::observe::source_digest(&db);
    match fault {
            "absent_operations_row" => db.execute_batch("DELETE FROM statistics_operations_money WHERE metric='VALUATION' AND row_key=(SELECT MIN(row_key) FROM statistics_operations_money WHERE metric='VALUATION')").await.unwrap(),
            "wide_borrow" => db.execute_batch("UPDATE statistics_operations_money SET source_picos_0=0,source_picos_1=0,source_picos_2=0,source_picos_3=0,source_picos_4=0,source_picos_5=0,source_picos_6=0,source_picos_7=0 WHERE metric='VALUATION' AND currency_code<>''").await.unwrap(),
            "legacy_pending_borrow" => db.execute_batch("UPDATE statistics_money_minute SET pending_projection_count=0 WHERE amount_kind='VALUATION'").await.unwrap(),
            "absent_legacy_row" => db.execute_batch("DELETE FROM statistics_money_minute WHERE amount_kind='VALUATION'").await.unwrap(),
            _ => unreachable!(),
        }
    let before = fixture::observe::projection_digest(&db);
    let failure =
        StatisticsRepository::test_ingest_request_batch(&db, vec![id], fixture::NOW + 2, options())
            .await
            .unwrap();
    assert_eq!(failure.failed.len(), 1, "{fault}: {failure:?}");
    assert!(failure.committed.is_empty() && failure.deferred.is_empty());
    assert_eq!(
        fixture::observe::projection_digest(&db),
        before,
        "{fault}: state/markers/rows escaped rollback"
    );
    assert_eq!(mask(&db, id), 0);
    // A fresh source supplies a positive pending contribution under the
    // same dense key. It must not cover the invalid old withdrawal in the
    // first atomic batch, or in the isolated bad prefix.
    let mixed = StatisticsRepository::test_ingest_request_batch(
        &db,
        vec![id, 10003],
        fixture::NOW + 2,
        options(),
    )
    .await
    .unwrap();
    assert_eq!(mixed.failed.len(), 1, "{fault}: {mixed:?}");
    assert_eq!(mixed.failed[0].0, id);
    assert_eq!(mixed.committed.len(), 1);
    assert_eq!(mixed.committed[0].request_record_id, 10003);
    assert_eq!(mask(&db, id), 0);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_MONEY {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"fault":fault,"source_requests":16,"rollback":"passed","withdrawal_before_offsetting_addition":"passed","facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}

async fn concurrent_append_obeys_source_lock(sqlite: bool) {
    use std::sync::Arc;
    let (db, _) = fixture::populate(
        fixture::fresh_database(sqlite).await,
        fixture::Shape::Sparse,
        16,
    )
    .await;
    let id = 10002;
    source(&db, id).await;
    let original = fixture::facts(&db);
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Semaphore::new(0));
    let batch_db = db.clone();
    let batch_options = StatisticsBatchTestOptions {
        pause_request_id: Some(id),
        entered: Some(entered.clone()),
        resume: Some(resume.clone()),
        ..options()
    };
    let batch = tokio::spawn(async move {
        StatisticsRepository::test_ingest_request_batch(
            &batch_db,
            vec![id],
            fixture::NOW + 2,
            batch_options,
        )
        .await
        .unwrap()
    });
    tokio::time::timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    let append_db = db.clone();
    let mut append = tokio::spawn(async move {
        QueryV2Repository::ensure_usd_projection(&append_db, id, fixture::NOW + 1)
            .await
            .unwrap();
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(40), &mut append)
            .await
            .is_err(),
        "USD committed through the frozen source lock"
    );
    resume.add_permits(1);
    let first = batch.await.unwrap();
    assert!(first.failed.is_empty() && first.committed.len() == 1);
    append.await.unwrap();
    assert_eq!(mask(&db, id), 0, "first batch observed a torn USD snapshot");
    let current = fixture::facts(&db);
    for (table, data) in original {
        if !table.starts_with("cost_usd_") {
            assert_eq!(
                current.get(&table),
                Some(&data),
                "immutable source {table} changed"
            );
        }
    }
    let facts = fixture::observe::source_digest(&db);
    let result = StatisticsRepository::test_ingest_request_batch(
        &db,
        vec![id, 10003],
        fixture::NOW + 2,
        options(),
    )
    .await
    .unwrap();
    assert!(result.failed.is_empty() && result.deferred.is_empty());
    assert_eq!(mask(&db, id), 3);
    assert_eq!(fixture::observe::source_digest(&db), facts);
    println!(
        "OPT_MONEY {}",
        serde_json::json!({"backend":if sqlite {"sqlite"} else {"postgres17"},"source_requests":16,"concurrent_usd_append":"blocked by source lock","frozen_mask":0,"replay_mask":3,"facts":"preserved"})
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_money_concurrent_usd_append_obeys_source_lock() {
    concurrent_append_obeys_source_lock(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_money_concurrent_usd_append_obeys_source_lock() {
    concurrent_append_obeys_source_lock(false).await;
}
#[tokio::test]
async fn sqlite_money_independent_late_usd_and_replay() {
    late_usd_phases(true).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_money_independent_late_usd_and_replay() {
    late_usd_phases(false).await;
}
#[tokio::test]
async fn sqlite_money_withdrawal_missing_operations_rolls_back_before_additions() {
    invalid_withdrawal_rolls_back(true, "absent_operations_row").await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_money_withdrawal_missing_operations_rolls_back_before_additions() {
    invalid_withdrawal_rolls_back(false, "absent_operations_row").await;
}
#[tokio::test]
async fn sqlite_money_withdrawal_wide_borrow_rolls_back_before_additions() {
    invalid_withdrawal_rolls_back(true, "wide_borrow").await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_money_withdrawal_wide_borrow_rolls_back_before_additions() {
    invalid_withdrawal_rolls_back(false, "wide_borrow").await;
}
#[tokio::test]
async fn sqlite_money_withdrawal_pending_borrow_rolls_back_before_additions() {
    invalid_withdrawal_rolls_back(true, "legacy_pending_borrow").await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_money_withdrawal_pending_borrow_rolls_back_before_additions() {
    invalid_withdrawal_rolls_back(false, "legacy_pending_borrow").await;
}
#[tokio::test]
async fn sqlite_money_withdrawal_missing_legacy_rolls_back_before_additions() {
    invalid_withdrawal_rolls_back(true, "absent_legacy_row").await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 optimization fixture"]
async fn postgres17_money_withdrawal_missing_legacy_rolls_back_before_additions() {
    invalid_withdrawal_rolls_back(false, "absent_legacy_row").await;
}
