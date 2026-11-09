use std::{io::Read, sync::Arc, time::Duration};

use bytes::Bytes;
use cyder_domain::request_evidence::{
    ArtifactCaptureOutcome, ArtifactContentEncoding, ArtifactContentType, ArtifactKind,
    ArtifactPartialReason,
};
use cyder_object_store::{ObjectKey, ObjectStore, test_support::FixedMinioFixture};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use crate::{
    config::RequestArtifactConfig,
    service::artifact::{
        ArtifactCaptureRequest, ArtifactObjectBackend, ArtifactStreamCaptureRequest,
        ArtifactStreamFinalOutcome, ArtifactWriter, artifact_namespace_marker, lower_digest,
    },
};

const FINITE_ID: &str = "d12cc9e5-12f7-45eb-a020-71a0b742fef1";
const COMPLETE_STREAM_ID: &str = "d12cc9e5-12f7-45eb-a020-71a0b742fef2";
const PARTIAL_STREAM_ID: &str = "d12cc9e5-12f7-45eb-a020-71a0b742fef3";
const RECOVERY_ID: &str = "d12cc9e5-12f7-45eb-a020-71a0b742fef4";

fn config() -> RequestArtifactConfig {
    RequestArtifactConfig {
        worker_concurrency: 2,
        queue_capacity: 16,
        ..RequestArtifactConfig::default()
    }
}

fn deterministic_body(size: usize) -> Bytes {
    let mut body = vec![0_u8; size];
    let mut state = 0x4d59_5df4_d0f3_3173_u64;
    for byte in &mut body {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    Bytes::from(body)
}

fn finite_request(id: &str, body: Bytes) -> ArtifactCaptureRequest {
    ArtifactCaptureRequest::try_new(
        id,
        ArtifactKind::DownstreamRequest,
        ArtifactContentType::Json,
        ArtifactContentEncoding::Identity,
        body,
        1_700_000_000_030,
    )
    .unwrap()
}

fn stream_request(id: &str) -> ArtifactStreamCaptureRequest {
    ArtifactStreamCaptureRequest::try_new(
        id,
        ArtifactKind::UpstreamResponse,
        ArtifactContentType::Text,
        ArtifactContentEncoding::Identity,
        1_700_000_000_031,
    )
    .unwrap()
}

async fn raw_read(store: Arc<ObjectStore>, key: &str) -> Bytes {
    let key = ObjectKey::parse(key).unwrap();
    tokio::task::spawn_blocking(move || {
        let mut reader = store.open_reader_blocking(&key).unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        Bytes::from(bytes)
    })
    .await
    .unwrap()
}

fn decode_gzip(bytes: &[u8]) -> Vec<u8> {
    let mut decoder = GzDecoder::new(bytes);
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded).unwrap();
    decoded
}

async fn artifact_case(fixture: FixedMinioFixture) {
    let store = fixture.store();
    let health = store
        .startup(&artifact_namespace_marker().unwrap())
        .await
        .unwrap();
    assert_eq!(health.unknown_objects, 0);
    fixture
        .put_raw_logical(
            "foreign/operator-note",
            Bytes::from_static(b"must survive Artifact activity"),
        )
        .await;
    let backend = Arc::new(ArtifactObjectBackend::s3(
        Arc::clone(&store),
        Duration::from_secs(15),
        0,
    ));
    let writer = Arc::new(ArtifactWriter::start(backend, config()).await);

    let finite_body = Bytes::from_static(b"fixed MinIO current Artifact finite body");
    let finite = writer
        .capture(finite_request(FINITE_ID, finite_body.clone()))
        .resolve()
        .await
        .unwrap();
    assert_eq!(finite.capture_outcome(), ArtifactCaptureOutcome::Complete);
    let finite_stored = raw_read(Arc::clone(&store), finite.object_key().unwrap().as_str()).await;
    assert_eq!(decode_gzip(&finite_stored), finite_body);
    assert_eq!(
        lower_digest(Sha256::digest(&finite_stored)),
        finite.object_sha256().unwrap()
    );

    // More than the 8 MiB S3 threshold forces the production multipart path.
    let multipart_body = deterministic_body(9 * 1024 * 1024);
    let (mut stream, stream_handle) = writer
        .start_stream(stream_request(COMPLETE_STREAM_ID))
        .into_parts();
    stream.try_append(multipart_body.clone()).unwrap();
    stream.finish(ArtifactStreamFinalOutcome::Complete);
    let complete = stream_handle.resolve().await.unwrap();
    assert_eq!(complete.capture_outcome(), ArtifactCaptureOutcome::Complete);
    let complete_stored =
        raw_read(Arc::clone(&store), complete.object_key().unwrap().as_str()).await;
    assert!(
        complete_stored.len() > 8 * 1024 * 1024,
        "the incompressible fixture must exercise the S3 multipart path"
    );
    assert_eq!(decode_gzip(&complete_stored), multipart_body);
    assert_eq!(
        lower_digest(Sha256::digest(&complete_stored)),
        complete.object_sha256().unwrap()
    );

    let retained_prefix = Bytes::from_static(b"data: retained image preview\n\n");
    let (mut partial_stream, partial_handle) = writer
        .start_stream(stream_request(PARTIAL_STREAM_ID))
        .into_parts();
    partial_stream.try_append(retained_prefix.clone()).unwrap();
    partial_stream.finish(ArtifactStreamFinalOutcome::Partial(
        ArtifactPartialReason::ClientCancelled,
    ));
    let partial = partial_handle.resolve().await.unwrap();
    assert_eq!(partial.capture_outcome(), ArtifactCaptureOutcome::Partial);
    assert_eq!(
        partial.partial_reason(),
        Some(ArtifactPartialReason::ClientCancelled)
    );
    let partial_stored = raw_read(Arc::clone(&store), partial.object_key().unwrap().as_str()).await;
    assert_eq!(decode_gzip(&partial_stored), retained_prefix);

    // A partial terminal is request-local: the writer remains healthy and a
    // later capture uses the same bounded worker pool successfully.
    let recovery = writer
        .capture(finite_request(
            RECOVERY_ID,
            Bytes::from_static(b"capture after partial stream"),
        ))
        .resolve()
        .await
        .unwrap();
    assert_eq!(recovery.capture_outcome(), ArtifactCaptureOutcome::Complete);
    let snapshot = writer.runtime_snapshot();
    assert!(snapshot.accepting);
    assert_eq!(snapshot.active_stream_sessions, 0);
    assert_eq!(snapshot.buffered_plaintext_bytes, 0);
    assert_eq!(snapshot.buffered_stream_batch_bytes, 0);
    assert_eq!(snapshot.in_flight, 0);
    writer.close_and_drain().await;

    let final_health = store
        .startup(&artifact_namespace_marker().unwrap())
        .await
        .unwrap();
    assert_eq!(
        final_health.unknown_objects, 1,
        "Artifact writes must preserve an object outside the managed namespace"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the fixed loopback-only MinIO conformance container"]
async fn fixed_minio_artifact_end_to_end() {
    run_fixed_minio_artifact_end_to_end().await;
}

pub(crate) async fn run_fixed_minio_artifact_end_to_end() {
    let fixture = FixedMinioFixture::create(
        tokio::runtime::Handle::current(),
        format!("cyder-artifact-test/{}", uuid::Uuid::new_v4()),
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
