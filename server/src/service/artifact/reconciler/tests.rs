use super::*;

#[test]
fn reconciler_drain_report_defaults_to_incomplete_without_work() {
    let report = ArtifactReconcilerDrainReport::default();
    assert!(!report.completed);
    assert_eq!(report.completed_count, 0);
}

async fn phase1_orphan_cleanup_contract(s3: bool) {
    use crate::service::artifact::{
        ArtifactCaptureRequestV4, ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactKindV4,
        local::test_object_store,
    };
    use bytes::Bytes;
    use cyder_domain::request_evidence::{
        RequestRecordId,
        v22::{RequestArtifactV22, TerminalRecordV22},
    };
    let database =
        cyder_database::TestDatabase::new_sqlite_default("phase1-artifact-cleanup.sqlite").await;
    let root = tempfile::tempdir().unwrap();
    let backend = Arc::new(if s3 {
        ArtifactObjectBackend::in_memory_s3(
            Arc::new(cyder_object_store::test_support::InMemoryObjectStore::default()),
            Duration::from_secs(30),
            0,
        )
    } else {
        ArtifactObjectBackend::local(test_object_store(&root, root.path().join("artifacts")), 0)
    });
    let mut config = RequestArtifactConfig::default();
    config.local_backend_mut().unwrap().min_free_bytes = 1;
    config.local_backend_mut().unwrap().min_free_percent = 1;
    let writer = Arc::new(ArtifactWriter::start(backend.clone(), config.clone()).await);
    let reconciler =
        ArtifactReconciler::new(database.runtime(), writer.clone(), backend.clone(), &config)
            .unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let ids = [
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::from_u128(1001).to_string(),
        uuid::Uuid::new_v4().to_string(),
    ];
    let mut captures = Vec::new();
    for id in &ids {
        captures.push(
            writer
                .capture(
                    ArtifactCaptureRequestV4::try_new(
                        id,
                        ArtifactKindV4::DownstreamRequest,
                        ArtifactContentTypeV4::Json,
                        ArtifactContentEncodingV4::Identity,
                        Bytes::from_static(b"{\"synthetic\":true}"),
                        105,
                    )
                    .unwrap(),
                )
                .resolve_for_finalization(&CancellationToken::new())
                .await
                .into_parts(),
        );
    }
    // Native request facts use a controlled 100..110 clock. Object mtime and
    // the orphan-grace checks below use the actual storage clock independently.
    use cyder_database::{
        terminal_v22::{TerminalRequestInputV22, TerminalStoreV22},
        test_support::phase2_terminal,
    };
    use cyder_domain::cost::accounting::AccountingMode;
    phase2_terminal::seed(&database, AccountingMode::CostOnly, false).await;
    let (referenced, reference_ownership) = captures.remove(1);
    let value = phase2_terminal::input(1001, AccountingMode::CostOnly, None);
    let mut graph = value.terminal().input().clone();
    graph.artifacts = vec![
        RequestArtifactV22::from_capture(
            graph.record.record_id,
            &graph.record.request_id,
            &referenced,
        )
        .unwrap(),
    ];
    TerminalStoreV22::persist(
        &database,
        TerminalRequestInputV22::new(
            TerminalRecordV22::try_new(graph).unwrap(),
            value.usage().clone(),
            value.pricing().cloned().map(Box::new),
            None,
            None,
        ),
    )
    .await
    .unwrap();
    drop(reference_ownership);
    let (owned, ownership) = captures.remove(0);
    let (orphan, orphan_ownership) = captures.remove(0);
    drop(orphan_ownership);
    let present = |manifest: &cyder_domain::request_evidence::ArtifactInitialManifestV4| {
        backend
            .head(
                manifest.request_id().clone(),
                manifest.artifact_kind(),
                manifest.object_key().unwrap(),
                manifest.stored_size_bytes().unwrap() as u64,
            )
            .is_ok()
    };
    assert!(
        present(&owned) && present(&referenced) && present(&orphan),
        "actual captured objects exist before native reconciliation"
    );
    let mut young = ArtifactReconcileTick::default();
    reconciler.reconcile_final_orphans(0, &mut young).await;
    assert_eq!(
        young.deleted, 0,
        "grace applies before absence is considered"
    );
    assert!(present(&owned) && present(&referenced) && present(&orphan));
    let stale = now + config.orphan_grace_seconds as i64 * 1000 + 1000;
    let mut old = ArtifactReconcileTick::default();
    reconciler.reconcile_final_orphans(stale, &mut old).await;
    assert_eq!(old.deleted, 1);
    assert!(
        present(&owned),
        "Writer ownership protects the in-flight object"
    );
    assert!(present(&referenced), "native metadata protects its object");
    assert!(!present(&orphan));
    drop(ownership);
    assert!(!writer.owns_artifact(
        &RequestRecordId::parse(&ids[0]).unwrap(),
        ArtifactKindV4::DownstreamRequest
    ));
    database
        .execute_batch("ALTER TABLE request_artifact RENAME TO request_artifact_unavailable")
        .await
        .unwrap();
    let mut unavailable = ArtifactReconcileTick::default();
    reconciler
        .reconcile_final_orphans(stale, &mut unavailable)
        .await;
    assert!(unavailable.errors >= 2);
    assert_eq!(
        unavailable.deleted, 0,
        "database failure never proves absence"
    );
    assert!(present(&owned) && present(&referenced));
    database
        .execute_batch("ALTER TABLE request_artifact_unavailable RENAME TO request_artifact")
        .await
        .unwrap();
    let mut recovered = ArtifactReconcileTick::default();
    reconciler
        .reconcile_final_orphans(stale, &mut recovered)
        .await;
    assert_eq!(recovered.deleted, 1);
    assert!(!present(&owned) && present(&referenced));
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn phase1_artifact_local_cleanup_respects_grace_writer_references_and_database_errors() {
    phase1_orphan_cleanup_contract(false).await;
}

#[tokio::test]
async fn phase1_artifact_mock_s3_cleanup_respects_grace_writer_references_and_database_errors() {
    phase1_orphan_cleanup_contract(true).await;
}

#[tokio::test]
async fn source28_upgrade_preserves_objects_before_native_orphan_grace_and_writer_ownership() {
    use crate::service::artifact::{ArtifactCaptureRequestV4, local::test_object_store};
    use cyder_database::test_support::SqliteFixtureConnection;
    use cyder_database::test_support::{phase2_preparation, source28};
    let db = source28::nonempty_sqlite("artifact-source28-current29.sqlite").await;
    // As in the migration acceptance fixture, replace only the synthetic v1
    // Provider placeholder in this owned DB. Restore the exact immutable trigger
    // before invoking the real upgrade; frozen Source28 assets stay unchanged.
    let trigger = source28::rows(
        &db,
        "SELECT sql AS value FROM sqlite_master WHERE name='trg_immutable_provider_version_update'",
    )
    .remove(0);
    let mut connection = SqliteFixtureConnection::connect(db.database_url()).unwrap();
    connection.immediate_batch(&format!(
        r#"DROP TRIGGER trg_immutable_provider_version_update;
        UPDATE provider_version SET config_json='{{"base_url_override":null,"use_proxy":false}}' WHERE id=2;
        {trigger};"#
    )).unwrap();
    source28::assert_boundary(&db);
    assert_ne!(
        source28::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
        )[0],
        "0"
    );
    let root = tempfile::tempdir().unwrap();
    let backend = Arc::new(ArtifactObjectBackend::local(
        test_object_store(&root, root.path().join("artifacts")),
        0,
    ));
    let mut config = RequestArtifactConfig::default();
    config.local_backend_mut().unwrap().min_free_bytes = 1;
    config.local_backend_mut().unwrap().min_free_percent = 1;
    let writer = Arc::new(ArtifactWriter::start(backend.clone(), config.clone()).await);
    let mut captures = Vec::new();
    for _ in 0..2 {
        captures.push(
            writer
                .capture(
                    ArtifactCaptureRequestV4::try_new(
                        &uuid::Uuid::new_v4().to_string(),
                        super::super::ArtifactKindV4::DownstreamRequest,
                        super::super::ArtifactContentTypeV4::Json,
                        super::super::ArtifactContentEncodingV4::Identity,
                        bytes::Bytes::from_static(b"{}"),
                        105,
                    )
                    .unwrap(),
                )
                .resolve_for_finalization(&CancellationToken::new())
                .await
                .into_parts(),
        );
    }
    let (owned, ownership) = captures.remove(0);
    let (orphan, orphan_ownership) = captures.remove(0);
    drop(orphan_ownership);
    let present = |m: &cyder_domain::request_evidence::ArtifactInitialManifestV4| {
        backend
            .head(
                m.request_id().clone(),
                m.artifact_kind(),
                m.object_key().unwrap(),
                m.stored_size_bytes().unwrap() as u64,
            )
            .is_ok()
    };
    connection
        .migrate_current(1_800_000_001_000, phase2_preparation::FailurePoint::None)
        .unwrap();
    assert!(
        present(&owned) && present(&orphan),
        "registered Source28 upgrade cannot remove external bytes"
    );
    assert_eq!(
        source28::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
        )[0],
        "0"
    );
    let reconciler =
        ArtifactReconciler::new(db.runtime(), writer.clone(), backend.clone(), &config).unwrap();
    let mut young = ArtifactReconcileTick::default();
    reconciler.reconcile_final_orphans(0, &mut young).await;
    assert_eq!(young.deleted, 0);
    assert!(present(&owned) && present(&orphan));
    let stale =
        chrono::Utc::now().timestamp_millis() + config.orphan_grace_seconds as i64 * 1000 + 1000;
    let mut old = ArtifactReconcileTick::default();
    reconciler.reconcile_final_orphans(stale, &mut old).await;
    assert_eq!(old.deleted, 1);
    assert!(present(&owned));
    assert!(!present(&orphan));
    drop(ownership);
    let mut released = ArtifactReconcileTick::default();
    reconciler
        .reconcile_final_orphans(stale, &mut released)
        .await;
    assert_eq!(released.deleted, 1);
    assert!(!present(&owned));
    assert!(writer.close_and_drain().await.completed);
    db.runtime().close_and_drain().await;
}
