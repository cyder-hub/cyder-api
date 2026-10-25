use super::*;

#[tokio::test]
async fn phase3_artifact_service_retains_identity_and_verified_restore_with_logging_unavailable() {
    use crate::service::artifact::ArtifactCaptureRequestV4;
    use cyder_database::test_support::SqliteFixtureConnection;
    use cyder_database::{
        DatabaseIoConfig, TestDatabase,
        terminal_v22::{TerminalRequestInputV22, TerminalStoreV22},
        test_support::phase2_terminal,
    };
    use cyder_domain::{
        cost::accounting::AccountingMode,
        id::IdGenerator,
        request_evidence::v22::{RequestArtifactV22, TerminalRecordV22},
    };
    use cyder_object_store::{ObjectKey, ObjectWriteCondition, ObjectWriteSpec};
    use std::time::Duration;
    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        value: i64,
    }

    let source =
        cyder_database::test_support::source29::empty_sqlite("phase3-artifact-source29.sqlite")
            .await;
    phase2_terminal::seed(&source, AccountingMode::CostOnly, false).await;
    let value = phase2_terminal::input(1001, AccountingMode::CostOnly, None);
    let id = value.terminal().input().record.request_id.clone();
    let objects = Arc::new(cyder_object_store::test_support::InMemoryObjectStore::default());
    let backend = Arc::new(ArtifactObjectBackend::in_memory_s3(
        objects.clone(),
        Duration::from_secs(5),
        0,
    ));
    let config = crate::config::RequestArtifactConfig::default();
    let writer = Arc::new(ArtifactWriter::start(backend, config.clone()).await);
    let original = Bytes::from_static(b"{\"restore\":\"independent object\",\"counter\":7}");
    let (manifest, ownership) = writer
        .capture(
            ArtifactCaptureRequestV4::try_new(
                id.as_str(),
                ArtifactKindV4::DownstreamResponse,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                original.clone(),
                105,
            )
            .unwrap(),
        )
        .resolve_for_finalization(&tokio_util::sync::CancellationToken::new())
        .await
        .into_parts();
    let mut graph = value.terminal().input().clone();
    graph.artifacts =
        vec![RequestArtifactV22::from_capture(graph.record.record_id, &id, &manifest).unwrap()];
    TerminalStoreV22::persist(
        &source,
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
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
        source.database_url(), Duration::from_secs(5), source.runtime().id_generator().as_ref(),
        cyder_domain::credit::AccountCurrency::Usd,
    ).unwrap());
    source.refresh_statistics_schema_boundary();
    drop(ownership);
    assert!(writer.close_and_drain().await.completed);
    assert!(source.runtime().close_and_drain().await.completed);

    let directory = tempfile::tempdir().unwrap();
    let backup_db = directory.path().join("matched-backup.sqlite");
    let restored_db = directory.path().join("restored.sqlite");
    let key = ObjectKey::parse(manifest.object_key().unwrap().as_str()).unwrap();
    let stored_key = key.clone();
    let source_url = source.database_url().to_owned();
    let backup_path = backup_db.clone();
    let restored_path = restored_db.clone();
    let (object_backup, database_digest) = {
        let mut bytes = Vec::new();
        objects
            .open_reader_blocking(&stored_key)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        let mut connection = SqliteFixtureConnection::connect(&source_url).unwrap();
        connection.vacuum_into(&backup_path).unwrap();
        std::fs::copy(&backup_path, restored_path).unwrap();
        let digest = Sha256::digest(std::fs::read(backup_path).unwrap());
        // The backup must survive loss of the source object, not share its state.
        objects.delete_blocking(&stored_key).unwrap();
        (bytes, digest)
    };
    assert_eq!(
        lower_digest(Sha256::digest(&object_backup)),
        manifest.object_sha256().unwrap()
    );

    let database = Arc::new(
        DatabaseRuntime::connect(
            restored_db.to_str().unwrap(),
            2,
            DatabaseIoConfig::default(),
            Arc::new(IdGenerator::new(31)),
        )
        .await
        .unwrap(),
    );
    SqliteFixtureConnection::connect(restored_db.to_str().unwrap()).unwrap().batch_execute(
        "CREATE TRIGGER artifact_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;"
    ).unwrap();
    let restored = Arc::new(cyder_object_store::test_support::InMemoryObjectStore::default());
    let backend = Arc::new(ArtifactObjectBackend::in_memory_s3(
        restored.clone(),
        Duration::from_secs(5),
        0,
    ));
    let writer = Arc::new(ArtifactWriter::start(backend.clone(), config).await);
    let reader = ArtifactReader::new(database.clone(), writer.clone(), backend);
    assert!(matches!(
        reader
            .open(
                id.clone(),
                ArtifactKindV4::DownstreamResponse,
                ArtifactReadEncoding::Identity
            )
            .await,
        Err(ArtifactReadOpenError::Missing)
    ));
    tokio::task::spawn_blocking(move || {
        let mut output = restored
            .begin_write_blocking(ObjectWriteSpec::new(key, ObjectWriteCondition::IfAbsent))
            .unwrap();
        restored
            .append_write_blocking(&mut output, &object_backup)
            .unwrap();
        restored.finish_write_blocking(output).unwrap();
    })
    .await
    .unwrap();
    let service =
        crate::service::admin::request_record::RequestRecordReadService::new(database.clone());
    let metadata = RequestArtifactRepositoryV22::get_record_context(&database, id.as_str())
        .await
        .unwrap()
        .artifacts
        .remove(0);
    let other_id = RequestRecordId::parse(uuid::Uuid::new_v4().to_string()).unwrap();
    assert!(matches!(
        service
            .open_artifact_for_access(
                other_id,
                metadata.clone(),
                ArtifactReadEncoding::Identity,
                &reader
            )
            .await,
        Err(ArtifactReadOpenError::Corrupt)
    ));
    let mut stream = service
        .open_artifact_for_access(id, metadata, ArtifactReadEncoding::Identity, &reader)
        .await
        .unwrap();
    let verified = stream.verification();
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(chunk) = stream.next_chunk().await {
            bytes.extend_from_slice(&chunk.unwrap());
        }
        stream.wait_finished().await;
    })
    .await
    .unwrap();
    assert_eq!(bytes, original.as_ref());
    assert!(verified.load(std::sync::atomic::Ordering::Acquire));
    assert_eq!(
        SqliteFixtureConnection::connect(restored_db.to_str().unwrap())
            .unwrap()
            .get_result::<Count>("SELECT COUNT(*) AS value FROM operation_audit")
            .unwrap()
            .value,
        0
    );
    assert_eq!(
        database_digest,
        Sha256::digest(std::fs::read(backup_db).unwrap())
    );
    assert!(writer.close_and_drain().await.completed);
    assert!(database.close_and_drain().await.completed);
}

#[test]
fn artifact_read_stream_debug_does_not_expose_content() {
    let (_tx, rx) = tokio::sync::mpsc::channel(1);
    let (_done_tx, done_rx) = tokio::sync::oneshot::channel();
    let stream = ArtifactReadStream {
        receiver: rx,
        completion: done_rx,
        verified: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        content_length: 17,
        encoding: ArtifactReadEncoding::Identity,
        content_type: ArtifactContentTypeV4::Json,
        source_content_encoding: ArtifactContentEncodingV4::Identity,
    };
    let debug = format!("{stream:?}");
    assert!(debug.contains("content_length: 17"));
}

#[tokio::test]
async fn verified_gzip_reader_withholds_tail_and_detects_same_size_corruption() {
    let data = vec![0x61; ARTIFACT_READ_CHUNK_BYTES + 13];
    for valid in [true, false] {
        let expected = lower_digest(Sha256::digest(&data));
        let mut actual = data.clone();
        if !valid {
            actual[ARTIFACT_READ_CHUNK_BYTES + 12] ^= 1;
        }
        let (tx, mut rx) = mpsc::channel(READ_CHANNEL_CAPACITY);
        let size = actual.len() as u64;
        let work = tokio::task::spawn_blocking(move || {
            stream_gzip_object(std::io::Cursor::new(actual), size, &expected, tx)
        });
        let prefix = rx.recv().await.unwrap().unwrap();
        assert_eq!(prefix.len(), ARTIFACT_READ_CHUNK_BYTES);
        assert!(
            rx.recv().await.is_none(),
            "final bytes must stay withheld until verification/writeback"
        );
        let outcome = work.await.unwrap();
        match (valid, outcome) {
            (true, BlockingReadOutcome::Verified(Some(tail))) => {
                assert_eq!(tail.as_ref(), &[0x61; 13])
            }
            (false, BlockingReadOutcome::Corrupt) => (),
            (_, outcome) => panic!("unexpected verified reader outcome: {outcome:?}"),
        }
    }
}

#[tokio::test]
async fn bounded_gzip_reader_observes_closed_consumer_without_finishing_delivery() {
    let data = vec![0x62; ARTIFACT_READ_CHUNK_BYTES * 20];
    let expected = lower_digest(Sha256::digest(&data));
    let size = data.len() as u64;
    let (tx, mut rx) = mpsc::channel(READ_CHANNEL_CAPACITY);
    let work = tokio::task::spawn_blocking(move || {
        stream_gzip_object(std::io::Cursor::new(data), size, &expected, tx)
    });
    assert_eq!(
        rx.recv().await.unwrap().unwrap().len(),
        ARTIFACT_READ_CHUNK_BYTES
    );
    drop(rx);
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(5), work)
            .await
            .unwrap()
            .unwrap(),
        BlockingReadOutcome::Cancelled
    );
}

#[tokio::test]
async fn identity_reader_preserves_decode_bound_and_hash_before_releasing_tail() {
    use std::io::Write;
    let original = b"private-identity-fixture-bytes";
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(original).unwrap();
    let compressed = gzip.finish().unwrap();
    for exact in [true, false] {
        let object_hash = lower_digest(Sha256::digest(&compressed));
        let content_hash = lower_digest(Sha256::digest(original));
        let data = compressed.clone();
        let size = data.len() as u64;
        let decoded_size = original.len() as u64 - u64::from(!exact);
        let (tx, mut rx) = mpsc::channel(READ_CHANNEL_CAPACITY);
        let work = tokio::task::spawn_blocking(move || {
            stream_identity_object(
                std::io::Cursor::new(data),
                size,
                decoded_size,
                &object_hash,
                &content_hash,
                tx,
            )
        });
        assert!(
            rx.recv().await.is_none(),
            "one-chunk bodies remain withheld"
        );
        match (exact, work.await.unwrap()) {
            (true, BlockingReadOutcome::Verified(Some(tail))) => {
                assert_eq!(tail.as_ref(), original)
            }
            (false, BlockingReadOutcome::Corrupt) => (),
            (_, outcome) => panic!("unexpected identity reader outcome: {outcome:?}"),
        }
    }
}
