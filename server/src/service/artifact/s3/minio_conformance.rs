use std::{sync::Arc, time::Duration};

use bytes::Bytes;
use cyder_database::{
    TestDatabase,
    request_record::{RequestRecordRepository, models_list_record_fixture},
};
use cyder_domain::request_evidence::*;
use cyder_object_store::{
    ObjectKey, ObjectStore, ObjectStoreErrorKind, ObjectWriteCondition, ObjectWriteSpec,
    ScanRequest, ScanSpace, test_support::FixedMinioFixture,
};
use sha2::{Digest, Sha256};

use crate::{
    config::RequestArtifactConfig,
    service::artifact::{
        ArtifactCaptureRequestV4, ArtifactContentEncodingV4, ArtifactContentTypeV4,
        ArtifactObjectBackend, ArtifactObjectStoreSpec, ArtifactReadEncoding,
        ArtifactReadOpenError, ArtifactReadStream, ArtifactReadStreamError, ArtifactReader,
        ArtifactReconciler, ArtifactStreamCaptureRequestV4, ArtifactStreamFinalOutcomeV4,
        ArtifactWriter, artifact_namespace_marker, lower_digest,
    },
};

const FINITE_ID: &str = "d12cc9e5-12f7-45eb-a020-71a0b742fef1";
const MISSING_ID: &str = "d12cc9e5-12f7-45eb-a020-71a0b742fef2";
const CORRUPT_ID: &str = "d12cc9e5-12f7-45eb-a020-71a0b742fef3";
const ORPHAN_ID: &str = "d12cc9e5-12f7-45eb-a020-71a0b742fef4";
const MULTIPART_ORPHAN_ID: &str = "d12cc9e5-12f7-45eb-a020-71a0b742fef5";

fn config() -> RequestArtifactConfig {
    RequestArtifactConfig {
        worker_concurrency: 2,
        reconcile_batch_size: 128,
        orphan_grace_seconds: 1,
        ..RequestArtifactConfig::default()
    }
}

async fn collect_stream(
    mut stream: ArtifactReadStream,
) -> (Vec<u8>, Option<ArtifactReadStreamError>) {
    let mut bytes = Vec::new();
    let mut error = None;
    while let Some(chunk) = stream.next_chunk().await {
        match chunk {
            Ok(chunk) => bytes.extend_from_slice(&chunk),
            Err(actual) => {
                error = Some(actual);
                break;
            }
        }
    }
    stream.wait_finished().await;
    (bytes, error)
}

async fn raw_read(store: Arc<ObjectStore>, key: ObjectKey) -> Bytes {
    tokio::task::spawn_blocking(move || {
        let mut reader = store.open_reader_blocking(&key).unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut reader, &mut bytes).unwrap();
        Bytes::from(bytes)
    })
    .await
    .unwrap()
}

async fn raw_replace(store: Arc<ObjectStore>, key: ObjectKey, bytes: Bytes) {
    tokio::task::spawn_blocking(move || {
        let mut writer = store
            .begin_write_blocking(
                ObjectWriteSpec::new(key, ObjectWriteCondition::Unconditional)
                    .with_expected_size(bytes.len() as u64),
            )
            .unwrap();
        store
            .append_write_blocking(&mut writer, bytes.as_ref())
            .unwrap();
        store.finish_write_blocking(writer).unwrap();
    })
    .await
    .unwrap();
}

async fn raw_delete(store: Arc<ObjectStore>, key: ObjectKey) {
    tokio::task::spawn_blocking(move || store.delete_blocking(&key))
        .await
        .unwrap()
        .unwrap();
}

async fn raw_head_kind(store: Arc<ObjectStore>, key: ObjectKey) -> Option<ObjectStoreErrorKind> {
    tokio::task::spawn_blocking(move || store.head_blocking(&key).err().map(|error| error.kind()))
        .await
        .unwrap()
}

async fn persist(
    database: &TestDatabase,
    request_id_value: &str,
    manifests: Vec<ArtifactInitialManifestV4>,
) {
    let envelope = EvidenceEnvelopeV16::try_new(EvidenceEnvelopeV16Input {
        request_record: models_list_record_fixture(request_id_value, 1_700_000_000_000),
        usage_fact: None,
        billing_context: None,
        rating_context: None,
        initial_cost_fact: None,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: Vec::new(),
        artifact_initial_manifests: manifests,
    })
    .unwrap();
    RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
        .await
        .unwrap();
}

async fn persisted(
    database: &TestDatabase,
    request_id_value: &str,
    kind: ArtifactKindV4,
) -> cyder_database::request_artifact::PersistedRequestArtifactV4 {
    RequestRecordRepository::get_artifact_by_request_and_kind(
        database.runtime().as_ref(),
        &RequestRecordId::parse(request_id_value).unwrap(),
        kind,
    )
    .await
    .unwrap()
    .unwrap()
}

fn key(manifest: &ArtifactInitialManifestV4) -> ObjectKey {
    ObjectKey::parse(manifest.object_key().unwrap().as_str()).unwrap()
}

fn finite_request(id: &str, body: Bytes) -> ArtifactCaptureRequestV4 {
    ArtifactCaptureRequestV4::try_new(
        id,
        ArtifactKindV4::DownstreamRequest,
        ArtifactContentTypeV4::Json,
        ArtifactContentEncodingV4::Identity,
        body,
        1_700_000_000_030,
    )
    .unwrap()
}

fn deterministic_body(size: usize) -> Bytes {
    let mut state = 0x4d59_5df4_d0f3_3173_u64;
    let mut bytes = vec![0_u8; size];
    for byte in &mut bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    Bytes::from(bytes)
}

async fn artifact_case(fixture: FixedMinioFixture) {
    let store = fixture.store();
    let health = store
        .startup(&artifact_namespace_marker().unwrap())
        .await
        .unwrap();
    assert_eq!(health.unknown_objects, 0);
    let backend = Arc::new(ArtifactObjectBackend::s3(
        Arc::clone(&store),
        Duration::from_secs(15),
        health.unknown_objects as usize,
    ));
    let database = TestDatabase::new_sqlite_default("artifact-fixed-minio-e2e.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let writer = Arc::new(ArtifactWriter::start(Arc::clone(&backend), config()).await);
    let reader = ArtifactReader::new(
        database.runtime(),
        Arc::clone(&writer),
        Arc::clone(&backend),
    );

    let finite_body = Bytes::from_static(b"fixed MinIO Artifact finite body");
    let finite = writer
        .capture(finite_request(FINITE_ID, finite_body.clone()))
        .resolve()
        .await
        .unwrap();
    assert_eq!(finite.capture_outcome(), ArtifactCaptureOutcomeV4::Complete);
    let reused = writer
        .capture(finite_request(FINITE_ID, finite_body.clone()))
        .resolve()
        .await
        .unwrap();
    assert_eq!(reused.object_key(), finite.object_key());
    assert_eq!(reused.object_sha256(), finite.object_sha256());

    let multipart_body = deterministic_body(9 * 1024 * 1024);
    let (mut stream, stream_handle) = writer
        .start_stream(
            ArtifactStreamCaptureRequestV4::try_new(
                FINITE_ID,
                ArtifactKindV4::UpstreamResponse,
                ArtifactContentTypeV4::Text,
                ArtifactContentEncodingV4::Identity,
                1_700_000_000_031,
            )
            .unwrap(),
        )
        .into_parts();
    for chunk in multipart_body.chunks(64 * 1024) {
        stream.try_append(Bytes::copy_from_slice(chunk)).unwrap();
    }
    stream.finish(ArtifactStreamFinalOutcomeV4::Complete);
    let streamed = stream_handle.resolve().await.unwrap();
    assert_eq!(
        streamed.capture_outcome(),
        ArtifactCaptureOutcomeV4::Complete
    );
    assert!(streamed.stored_size_bytes().unwrap() > 8 * 1024 * 1024);
    persist(&database, FINITE_ID, vec![finite.clone(), streamed.clone()]).await;

    let finite_identity = reader
        .open(
            RequestRecordId::parse(FINITE_ID).unwrap(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactReadEncoding::Identity,
        )
        .await
        .unwrap();
    let (finite_read, finite_error) = collect_stream(finite_identity).await;
    assert_eq!(finite_error, None);
    assert_eq!(finite_read, finite_body);

    let stream_gzip = reader
        .open(
            RequestRecordId::parse(FINITE_ID).unwrap(),
            ArtifactKindV4::UpstreamResponse,
            ArtifactReadEncoding::Gzip,
        )
        .await
        .unwrap();
    let (gzip_bytes, gzip_error) = collect_stream(stream_gzip).await;
    assert_eq!(gzip_error, None);
    assert_eq!(
        gzip_bytes.len() as i64,
        streamed.stored_size_bytes().unwrap()
    );
    assert_eq!(
        lower_digest(Sha256::digest(&gzip_bytes)),
        streamed.object_sha256().unwrap()
    );
    let stream_identity = reader
        .open(
            RequestRecordId::parse(FINITE_ID).unwrap(),
            ArtifactKindV4::UpstreamResponse,
            ArtifactReadEncoding::Identity,
        )
        .await
        .unwrap();
    let (stream_read, stream_error) = collect_stream(stream_identity).await;
    assert_eq!(stream_error, None);
    assert_eq!(stream_read, multipart_body);

    let missing_body = Bytes::from_static(b"fixed MinIO missing body");
    let missing = writer
        .capture(finite_request(MISSING_ID, missing_body))
        .resolve()
        .await
        .unwrap();
    persist(&database, MISSING_ID, vec![missing.clone()]).await;
    raw_delete(Arc::clone(&store), key(&missing)).await;
    assert_eq!(
        reader
            .open(
                RequestRecordId::parse(MISSING_ID).unwrap(),
                ArtifactKindV4::DownstreamRequest,
                ArtifactReadEncoding::Identity,
            )
            .await
            .unwrap_err(),
        ArtifactReadOpenError::Missing
    );
    assert_eq!(
        persisted(&database, MISSING_ID, ArtifactKindV4::DownstreamRequest)
            .await
            .object_state,
        ArtifactObjectStateV4::Missing
    );

    let corrupt = writer
        .capture(finite_request(
            CORRUPT_ID,
            Bytes::from_static(b"fixed MinIO corrupt body"),
        ))
        .resolve()
        .await
        .unwrap();
    persist(&database, CORRUPT_ID, vec![corrupt.clone()]).await;
    let corrupt_key = key(&corrupt);
    let mut corrupt_bytes = raw_read(Arc::clone(&store), corrupt_key.clone())
        .await
        .to_vec();
    let corrupt_offset = corrupt_bytes.len() / 2;
    corrupt_bytes[corrupt_offset] ^= 0xff;
    raw_replace(Arc::clone(&store), corrupt_key, Bytes::from(corrupt_bytes)).await;
    let corrupt_stream = reader
        .open(
            RequestRecordId::parse(CORRUPT_ID).unwrap(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactReadEncoding::Identity,
        )
        .await
        .unwrap();
    let (_, corrupt_error) = collect_stream(corrupt_stream).await;
    assert!(corrupt_error.is_some());
    assert_eq!(
        persisted(&database, CORRUPT_ID, ArtifactKindV4::DownstreamRequest)
            .await
            .object_state,
        ArtifactObjectStateV4::Corrupt
    );

    let orphan = writer
        .capture(finite_request(
            ORPHAN_ID,
            Bytes::from_static(b"fixed MinIO orphan body"),
        ))
        .resolve()
        .await
        .unwrap();
    let probe_key =
        ObjectKey::parse("staging/v1/probes/d12cc9e5-12f7-45eb-a020-71a0b742fef6").unwrap();
    raw_replace(
        Arc::clone(&store),
        probe_key.clone(),
        Bytes::from_static(b"stale probe"),
    )
    .await;
    let multipart_spec = ArtifactObjectStoreSpec::try_for_request(
        &RequestRecordId::parse(MULTIPART_ORPHAN_ID).unwrap(),
        ArtifactKindV4::UpstreamResponse,
    )
    .unwrap();
    tokio::task::spawn_blocking({
        let store = Arc::clone(&store);
        move || store.create_multipart_blocking(multipart_spec.write_spec().clone())
    })
    .await
    .unwrap()
    .unwrap();
    let reconciler = ArtifactReconciler::new(
        database.runtime(),
        Arc::clone(&writer),
        Arc::clone(&backend),
        &config(),
    )
    .unwrap();
    let tick = reconciler.tick(i64::MAX / 2).await;
    assert_eq!(tick.deleted, 3);
    assert_eq!(
        raw_head_kind(Arc::clone(&store), key(&orphan)).await,
        Some(ObjectStoreErrorKind::NotFound)
    );
    assert_eq!(
        raw_head_kind(Arc::clone(&store), probe_key).await,
        Some(ObjectStoreErrorKind::NotFound)
    );
    assert_eq!(raw_head_kind(Arc::clone(&store), key(&finite)).await, None);
    let multipart_entries = tokio::task::spawn_blocking({
        let store = Arc::clone(&store);
        move || {
            store.scan_blocking(ScanRequest::try_new(ScanSpace::Multipart, None, None, 32).unwrap())
        }
    })
    .await
    .unwrap()
    .unwrap();
    assert!(multipart_entries.entries.is_empty());

    let conflict = writer
        .capture(finite_request(
            FINITE_ID,
            Bytes::from_static(b"different fixed MinIO body"),
        ))
        .resolve()
        .await
        .unwrap();
    assert_eq!(
        conflict.failure_code(),
        Some(ArtifactFailureCodeV4::ObjectConflict)
    );
    assert!(!writer.runtime_snapshot().accepting);
    writer.close_and_drain().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the fixed loopback-only MinIO conformance container"]
async fn fixed_minio_artifact_end_to_end() {
    let fixture = FixedMinioFixture::create(
        tokio::runtime::Handle::current(),
        "stage2/artifact".to_string(),
    )
    .await;
    let outcome = tokio::spawn(artifact_case(fixture.clone())).await;
    fixture.cleanup().await;
    if let Err(error) = outcome {
        if error.is_panic() {
            std::panic::resume_unwind(error.into_panic());
        }
        panic!("fixed MinIO Artifact E2E task was cancelled");
    }
}
