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
    use cyder_domain::request_evidence::{EncodedArtifactManifestV4, RequestRecordId};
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
        "00000000-0000-0000-0000-000000001001".into(),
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
                        now,
                    )
                    .unwrap(),
                )
                .resolve_for_finalization(&CancellationToken::new())
                .await
                .into_parts(),
        );
    }
    // Objects already exist while Source16 advances through the registered
    // 27→28 boundary. Migration has no object-store deletion side effect.
    crate::current_statistics_fixture::seed(&database).await;
    let (referenced, reference_ownership) = captures.remove(1);
    let encoded = EncodedArtifactManifestV4::from_manifest(&referenced).unwrap();
    database.execute_batch(format!("INSERT INTO request_artifact(request_record_id,artifact_kind,capture_outcome,storage_backend,object_state,object_state_updated_at,manifest_schema_version,manifest_payload,manifest_sha256) VALUES(1001,'DOWNSTREAM_REQUEST','COMPLETE','{}','PRESENT',{now},4,'{}',X'{}')",
        referenced.storage_backend().unwrap().as_str(),encoded.canonical_payload().replace('\'',"''"),encoded.digest().to_hex())).await.unwrap();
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
        "migration preserves external objects until normal cleanup"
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
    assert!(
        present(&referenced),
        "a retained manifest protects its object"
    );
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
