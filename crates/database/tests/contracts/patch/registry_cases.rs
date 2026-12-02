use super::{
    commit_cases::{seed_logical_model, seed_model},
    input, provider,
};
use crate::support::snapshot;
use cyder_database::{
    TestDatabase,
    catalog::CatalogRepository as Catalog,
    logical_public_name::{
        LogicalPublicNameRepository as Registry, LogicalPublicNameRepositoryError,
        RegistryReadBarrier,
    },
    request_patch::{
        RequestPatchMutationError, RequestPatchVariantRepository as Patches,
        RequestPatchVersionedRepository as Versions,
    },
    runtime::DatabaseBackendKind,
};
use cyder_domain::{
    channel::ApiRequestContractId as Contract, logical_model::LogicalPublicNameDiagnosticKind,
};
use std::time::Duration;

async fn global_snapshot_reports_soft_deleted_target(db: TestDatabase) {
    provider(&db).await;
    let model = seed_model(&db, 1, "physical").await;
    seed_logical_model(&db, &model, "logical").await;
    Patches::create(&db, &input(Contract::ChatCompletions, Some("quiet")))
        .await
        .unwrap();
    let before = Registry::snapshot(&db).await.unwrap();
    assert!(before.registry.is_trusted());
    assert!(
        before
            .registry
            .find_trusted("logical-quiet")
            .unwrap()
            .is_some()
    );
    db.execute_batch(format!(
        "UPDATE model SET deleted_at=2,updated_at=2 WHERE id={}",
        model.root.id
    ))
    .await
    .unwrap();
    let after = Registry::snapshot(&db).await.unwrap();
    assert!(after.state.target_models.is_empty());
    assert_eq!(after.state.logical_models.len(), 1);
    assert_eq!(after.state.patch_variants.len(), 1);
    assert!(
        after
            .registry
            .diagnostics
            .iter()
            .any(|d| d.key.kind == LogicalPublicNameDiagnosticKind::MissingTargetModel)
    );
    db.runtime().close_and_drain().await;
}

async fn derived_name_collision_rejects_patch_before_writes(db: TestDatabase) {
    provider(&db).await;
    let model = seed_model(&db, 1, "physical").await;
    seed_logical_model(&db, &model, "logical").await;
    let mut candidate = Catalog::get_logical_model(&db, model.root.id + 30_000)
        .await
        .unwrap();
    candidate.root.id += 1;
    candidate.root.current_version_id += 1;
    candidate.root.current_public_name = "logical-quiet".into();
    candidate.current.id += 1;
    candidate.current.logical_model_id = candidate.root.id;
    candidate.current.public_name = "logical-quiet".into();
    Catalog::insert_logical_model(&db, candidate, &model)
        .await
        .unwrap();
    let before = snapshot(&db);
    assert!(
        Patches::create(&db, &input(Contract::ChatCompletions, Some("quiet")))
            .await
            .is_err()
    );
    assert_eq!(snapshot(&db), before);
    db.runtime().close_and_drain().await;
}

async fn read_transaction_keeps_one_committed_global_view(db: TestDatabase) {
    provider(&db).await;
    let model = seed_model(&db, 1, "physical").await;
    seed_logical_model(&db, &model, "logical").await;
    let before = Registry::snapshot(&db).await.unwrap();
    let barrier = RegistryReadBarrier::default();
    let gate = barrier.clone();
    let runtime = db.runtime();
    let read =
        tokio::spawn(async move { Registry::snapshot_with_barrier_for_test(&runtime, gate).await });
    tokio::time::timeout(Duration::from_secs(5), barrier.entered())
        .await
        .unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        Patches::create(&db, &input(Contract::ChatCompletions, Some("late"))),
    )
    .await;
    barrier.release();
    let completed_read = tokio::time::timeout(Duration::from_secs(5), read).await;
    result.unwrap().unwrap();
    let read = completed_read.unwrap().unwrap().unwrap();
    assert_eq!(read, before);
    let after = Registry::snapshot(&db).await.unwrap();
    assert!(
        after
            .registry
            .find_trusted("logical-late")
            .unwrap()
            .is_some()
    );
    assert_eq!(after.state.patch_variants.len(), 1);
    db.runtime().close_and_drain().await;
}

async fn unexpected_write_effect_rolls_back_registry_and_patch(db: TestDatabase) {
    provider(&db).await;
    let model = seed_model(&db, 1, "physical").await;
    seed_logical_model(&db, &model, "logical").await;
    db.execute_batch(if db.backend()==DatabaseBackendKind::Postgres {
        "CREATE FUNCTION native_registry_drift() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN UPDATE request_patch_variant SET current_suffix='unexpected' WHERE id=NEW.variant_id; RETURN NEW; END $$; CREATE TRIGGER native_registry_drift AFTER INSERT ON request_patch_variant_version FOR EACH ROW EXECUTE FUNCTION native_registry_drift();"
    } else {
        "CREATE TRIGGER native_registry_drift AFTER INSERT ON request_patch_variant_version BEGIN UPDATE request_patch_variant SET current_suffix='unexpected' WHERE id=NEW.variant_id; END;"
    }).await.unwrap();
    let before = snapshot(&db);
    assert!(matches!(
        Patches::create(&db, &input(Contract::ChatCompletions, Some("expected"))).await,
        Err(RequestPatchMutationError::PublicName(
            LogicalPublicNameRepositoryError::ProjectedStateMismatch
        ))
    ));
    assert_eq!(snapshot(&db), before);
    db.runtime().close_and_drain().await;
}

async fn waiting_writer_reads_the_version_committed_during_root_wait(db: TestDatabase) {
    use cyder_database::test_support::fresh::Database;
    use diesel::Connection;
    provider(&db).await;
    let first = Patches::create(&db, &input(Contract::ChatCompletions, None))
        .await
        .unwrap();
    let payload = Versions::get(&db, first.variant.id)
        .await
        .unwrap()
        .current
        .rules_payload
        .replace("'", "''");
    let variant = first.variant.id;
    let committed_at = first.variant.updated_at + 1;
    let url = db.database_url().to_owned();
    let postgres = db.backend() == DatabaseBackendKind::Postgres;
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        let mut sql = if postgres {
            Database::Postgres(diesel::PgConnection::establish(&url).unwrap())
        } else {
            Database::Sqlite(diesel::SqliteConnection::establish(&url).unwrap())
        };
        sql.execute(if postgres {
            "BEGIN; SELECT id FROM provider WHERE id=1 FOR UPDATE;"
        } else {
            "PRAGMA foreign_keys=ON; BEGIN IMMEDIATE;"
        });
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        sql.execute(&format!("UPDATE request_patch_variant SET current_version_id=12345,current_suffix='committed',revision=1,updated_at={committed_at} WHERE id={variant}; INSERT INTO request_patch_variant_version(id,variant_id,suffix,is_enabled,expose_in_models,rules_payload,created_at) VALUES(12345,{variant},'committed',TRUE,FALSE,'{payload}',{committed_at}); COMMIT;"));
    });
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let runtime = db.runtime();
    let mut pending = tokio::spawn(async move {
        Patches::replace(
            &runtime,
            variant,
            &input(Contract::ChatCompletions, Some("submitted")),
        )
        .await
    });
    let waited = tokio::time::timeout(Duration::from_millis(100), &mut pending).await;
    release_tx.send(()).unwrap();
    let committed = writer.join();
    assert!(
        waited.is_err(),
        "the actual repository must wait for the held configuration root"
    );
    let saved = tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    committed.unwrap();
    assert_eq!(saved.variant.revision, 2);
    assert_eq!(saved.variant.current_suffix.as_deref(), Some("submitted"));
    assert_ne!(saved.variant.current_version_id, 12345);
    let current = Versions::get(&db, variant).await.unwrap();
    assert_eq!(current.root.revision, 2);
    assert!(
        crate::support::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM request_patch_variant_version WHERE id=12345"
        )
        .len()
            == 1
    );
    db.runtime().close_and_drain().await;
}

both!(
    sqlite_global_deleted_target,
    postgres_global_deleted_target,
    global_snapshot_reports_soft_deleted_target
);
both!(
    sqlite_derived_name_conflict,
    postgres_derived_name_conflict,
    derived_name_collision_rejects_patch_before_writes
);
both!(
    sqlite_global_read_snapshot,
    postgres_global_read_snapshot,
    read_transaction_keeps_one_committed_global_view
);
both!(
    sqlite_projected_registry_rollback,
    postgres_projected_registry_rollback,
    unexpected_write_effect_rolls_back_registry_and_patch
);
both!(
    sqlite_root_wait_committed_version,
    postgres_root_wait_committed_version,
    waiting_writer_reads_the_version_committed_during_root_wait
);
