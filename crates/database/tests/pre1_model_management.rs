#[path = "fixtures/pre1_model_management/mod.rs"]
mod fixture;

#[tokio::test]
async fn sqlite_own_wallet_pricing_uses_frozen_evidence_and_user_ownership() {
    let database =
        cyder_database::TestDatabase::new_sqlite_source16_default("pre1-model-management.sqlite")
            .await;
    fixture::wallet_matrix(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_default_import_model_and_profile_are_atomic_without_upstream_unique_constraints() {
    let database =
        cyder_database::TestDatabase::new_sqlite_default("pre1-import-atomic.sqlite").await;
    fixture::import_atomic_matrix(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_batch_model_and_profile_cas_preserve_unselected_fields_and_rollback() {
    let database = cyder_database::TestDatabase::new_sqlite_default("pre1-batch-cas.sqlite").await;
    fixture::batch_cas_matrix(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sqlite_profile_commit_waits_for_an_independent_writer_before_reading_its_snapshot() {
    use cyder_database::catalog_v2::CatalogV2Repository;
    use cyder_domain::{cost::accounting::AccountingMode, model::ModelAccountingProfileDraft};
    use diesel::Connection;
    use diesel::connection::SimpleConnection;
    let database =
        cyder_database::TestDatabase::new_sqlite_default("pre1-profile-contention.sqlite").await;
    fixture::import_atomic_matrix(&database).await;
    database
        .execute_batch("CREATE TABLE pre1_competing_writer (id INTEGER PRIMARY KEY);")
        .await
        .unwrap();
    let profile = CatalogV2Repository::list_accounting_profiles(&database.runtime(), Some(100))
        .await
        .unwrap()
        .remove(0);
    let plan = profile
        .plan_update(
            0,
            2400,
            10,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    let (held_tx, held_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let path = database.database_url().to_string();
    let writer = std::thread::spawn(move || {
        let mut connection = diesel::SqliteConnection::establish(&path).unwrap();
        connection.batch_execute("PRAGMA busy_timeout=5000; BEGIN IMMEDIATE; INSERT INTO pre1_competing_writer VALUES(1);").unwrap();
        held_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        connection.batch_execute("COMMIT;").unwrap();
    });
    held_rx.await.unwrap();
    let runtime = database.runtime();
    let update = tokio::spawn(async move {
        CatalogV2Repository::commit_accounting_profile(&runtime, plan, 10).await
    });
    // A deferred read-then-write transaction fails its lock upgrade here.
    // The existing immediate-write entry waits before taking its read snapshot.
    tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    let pending = !update.is_finished();
    release_tx.send(()).unwrap();
    let outcome = update.await.unwrap();
    writer.join().unwrap();
    assert!(
        pending,
        "profile transaction must wait for the independent writer"
    );
    assert_eq!(outcome.unwrap(), Some(2400));
    let saved = CatalogV2Repository::list_accounting_profiles(&database.runtime(), Some(100))
        .await
        .unwrap();
    assert_eq!(saved[0].root.revision, 1);
    assert_eq!(
        saved[0].current.accounting_mode,
        AccountingMode::ValuationOnly
    );
    database.runtime().close_and_drain().await;
}
