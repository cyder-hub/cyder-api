use std::{
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use cyder_domain::request_evidence::{ArtifactKind, RequestRecordId};
use cyder_object_store::{
    ObjectStoreErrorKind, ObjectStoreOperation, ScanRequest, ScanSpace,
    test_support::{FaultScript, InMemoryObjectStore, ScriptedFault},
};
use flate2::read::GzDecoder;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::service::artifact::{ArtifactObjectStoreSpec, ArtifactTransportStore};

const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

#[derive(Default)]
struct TestMemoryAccount {
    used: AtomicUsize,
    limit: usize,
}

impl TestMemoryAccount {
    fn unlimited() -> Arc<Self> {
        Arc::new(Self {
            used: AtomicUsize::new(0),
            limit: usize::MAX,
        })
    }

    fn with_limit(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            used: AtomicUsize::new(0),
            limit,
        })
    }
}

impl ArtifactS3MemoryAccount for TestMemoryAccount {
    fn try_reserve(&self, bytes: usize) -> bool {
        let mut used = self.used.load(Ordering::Acquire);
        while let Some(next) = used.checked_add(bytes).filter(|next| *next <= self.limit) {
            match self
                .used
                .compare_exchange_weak(used, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return true,
                Err(current) => used = current,
            }
        }
        false
    }

    fn release(&self, bytes: usize) {
        self.used.fetch_sub(bytes, Ordering::AcqRel);
    }
}

fn spec() -> ArtifactObjectStoreSpec {
    ArtifactObjectStoreSpec::try_for_request(
        &RequestRecordId::parse(REQUEST_ID).unwrap(),
        ArtifactKind::DownstreamRequest,
    )
    .unwrap()
}

fn fixture(faults: FaultScript) -> (Arc<InMemoryObjectStore>, ArtifactTransportStore) {
    let memory = Arc::new(InMemoryObjectStore::new(faults));
    let store = ArtifactTransportStore::in_memory(Arc::clone(&memory));
    (memory, store)
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

fn finish_body(
    store: &ArtifactTransportStore,
    body: Bytes,
) -> Result<crate::service::artifact::ArtifactObjectWriteSuccess, ArtifactS3StreamWriteError> {
    let mut writer = ArtifactS3StreamWriter::new(spec(), TestMemoryAccount::unlimited());
    let cancellation = CancellationToken::new();
    for chunk in body.chunks(71_111) {
        writer.append(
            store,
            &Bytes::copy_from_slice(chunk),
            deadline(),
            &cancellation,
        )?;
    }
    writer.finish(store, deadline(), &cancellation)
}

fn read_decoded(memory: &InMemoryObjectStore) -> Vec<u8> {
    let mut reader = memory.open_reader_blocking(spec().object_key()).unwrap();
    let mut stored = Vec::new();
    reader.read_to_end(&mut stored).unwrap();
    let mut decoder = GzDecoder::new(stored.as_slice());
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded).unwrap();
    decoded
}

#[test]
fn finite_and_incremental_writes_reuse_exact_bytes_and_reject_conflicts() {
    let (memory, store) = fixture(FaultScript::default());
    let body = Bytes::from_static(b"finite and incremental object-store adapter");
    let first = finish_body(&store, body.clone()).unwrap();
    assert!(!first.reused_existing);
    let reused = finish_body(&store, body.clone()).unwrap();
    assert!(reused.reused_existing);
    assert_eq!(reused.object_sha256, first.object_sha256);
    assert_eq!(read_decoded(&memory), body);

    let conflict = finish_body(&store, Bytes::from_static(b"different bytes")).unwrap_err();
    assert!(matches!(
        conflict,
        ArtifactS3StreamWriteError::ObjectConflict(_)
    ));
    assert_eq!(read_decoded(&memory), body);
}

#[test]
fn multipart_write_publishes_exact_codec_bytes_and_leaves_no_upload() {
    let (memory, store) = fixture(FaultScript::default());
    let mut state = 0x9e37_79b9_u32;
    let body = Bytes::from(
        (0..(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 1024 * 1024))
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect::<Vec<_>>(),
    );
    let success = finish_body(&store, body.clone()).unwrap();
    assert!(!success.reused_existing);
    assert_eq!(read_decoded(&memory), body);
    let uploads = memory
        .scan_blocking(ScanRequest::try_new(ScanSpace::Multipart, None, None, 16).unwrap())
        .unwrap();
    assert!(uploads.entries.is_empty());
}

#[test]
fn multipart_upload_and_completion_failures_abort_without_publication() {
    for operation in [
        ObjectStoreOperation::UploadPart,
        ObjectStoreOperation::CompleteMultipart,
    ] {
        let faults = FaultScript::new([ScriptedFault {
            operation,
            kind: ObjectStoreErrorKind::Timeout,
            repeat: 1,
        }]);
        let (memory, store) = fixture(faults);
        let mut state = 0x85eb_ca6b_u32;
        let body = Bytes::from(
            (0..(ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES + 1024 * 1024))
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    state as u8
                })
                .collect::<Vec<_>>(),
        );
        let error = finish_body(&store, body).unwrap_err();
        assert!(matches!(error, ArtifactS3StreamWriteError::Store(_)));
        assert_eq!(
            memory
                .head_blocking(spec().object_key())
                .unwrap_err()
                .kind(),
            ObjectStoreErrorKind::NotFound
        );
        let uploads = memory
            .scan_blocking(ScanRequest::try_new(ScanSpace::Multipart, None, None, 16).unwrap())
            .unwrap();
        assert!(uploads.entries.is_empty());
    }
}

#[test]
fn capacity_cancellation_and_deadline_fail_before_publication() {
    let (memory, store) = fixture(FaultScript::default());
    let cancellation = CancellationToken::new();
    let mut capacity = ArtifactS3StreamWriter::new(spec(), TestMemoryAccount::with_limit(0));
    assert!(matches!(
        capacity.append(
            &store,
            &Bytes::from_static(b"capacity"),
            deadline(),
            &cancellation,
        ),
        Err(ArtifactS3StreamWriteError::CapacityExhausted)
    ));

    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let mut writer = ArtifactS3StreamWriter::new(spec(), TestMemoryAccount::unlimited());
    assert!(matches!(
        writer.append(
            &store,
            &Bytes::from_static(b"cancelled"),
            deadline(),
            &cancelled,
        ),
        Err(ArtifactS3StreamWriteError::Cancelled)
    ));

    let mut writer = ArtifactS3StreamWriter::new(spec(), TestMemoryAccount::unlimited());
    assert!(matches!(
        writer.append(
            &store,
            &Bytes::from_static(b"deadline"),
            Instant::now(),
            &cancellation,
        ),
        Err(ArtifactS3StreamWriteError::DeadlineExceeded)
    ));
    assert_eq!(
        memory
            .head_blocking(spec().object_key())
            .unwrap_err()
            .kind(),
        ObjectStoreErrorKind::NotFound
    );
}
