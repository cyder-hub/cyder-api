use std::{
    fmt,
    future::Future,
    io,
    io::Read,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use bytes::Bytes;
use thiserror::Error;
use tokio::{sync::mpsc, task::JoinHandle, time::Instant};
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactObjectOperation, ArtifactRuntimeErrorClass, ArtifactS3FailureKind,
    ArtifactS3FailureObservation, ArtifactS3Namespace, ArtifactS3ObjectKey, ArtifactS3RuntimeError,
    ArtifactS3ServiceCode,
};
use crate::service::{
    artifact::{ARTIFACT_READ_CHUNK_BYTES, ArtifactKindV4, ArtifactObjectKeyV1},
    request_evidence::RequestRecordId,
};

const ARTIFACT_S3_READ_CHANNEL_CAPACITY: usize = 4;

#[async_trait]
pub(crate) trait ArtifactS3ReadBody: Send {
    async fn next_chunk(&mut self) -> Result<Option<Bytes>, ArtifactS3RuntimeError>;
}

pub(crate) struct ArtifactS3GetObject {
    pub(crate) content_length: Option<i64>,
    pub(crate) body: Box<dyn ArtifactS3ReadBody>,
}

impl fmt::Debug for ArtifactS3GetObject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3GetObject")
            .field("content_length", &self.content_length)
            .finish_non_exhaustive()
    }
}

#[async_trait]
pub(crate) trait ArtifactS3ReadTransport: Send + Sync {
    async fn get_object_for_read(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<ArtifactS3GetObject, ArtifactS3RuntimeError>;
}

#[derive(Clone)]
pub(crate) struct ArtifactS3SequentialReader {
    namespace: ArtifactS3Namespace,
    stream_idle_timeout: Duration,
}

impl ArtifactS3SequentialReader {
    pub(crate) const fn new(namespace: ArtifactS3Namespace, stream_idle_timeout: Duration) -> Self {
        Self {
            namespace,
            stream_idle_timeout,
        }
    }

    pub(crate) async fn open<T: ArtifactS3ReadTransport + ?Sized>(
        &self,
        transport: &T,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        logical_key: &ArtifactObjectKeyV1,
        expected_stored_size: u64,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<ArtifactS3SequentialRead, ArtifactS3ReadOpenError> {
        let logical_key = ArtifactObjectKeyV1::parse_for_request(
            &request_id,
            artifact_kind,
            logical_key.as_str(),
        )
        .map_err(|_| ArtifactS3ReadOpenError::KeyInvalid)?;
        let physical_key = self.namespace.final_key(&logical_key);
        let get = bounded_get(
            transport.get_object_for_read(&physical_key),
            deadline,
            cancellation,
        )
        .await;
        let object = match get {
            Ok(object) => object,
            Err(error) if error.class == ArtifactRuntimeErrorClass::NotFound => {
                return Err(ArtifactS3ReadOpenError::Missing);
            }
            Err(error) => return Err(ArtifactS3ReadOpenError::Runtime(error)),
        };
        if let Some(content_length) = object.content_length {
            let observed =
                u64::try_from(content_length).map_err(|_| ArtifactS3ReadOpenError::Corrupt)?;
            if observed != expected_stored_size {
                return Err(ArtifactS3ReadOpenError::Corrupt);
            }
        }

        let (sender, receiver) = mpsc::channel(ARTIFACT_S3_READ_CHANNEL_CAPACITY);
        let terminal_error = Arc::new(Mutex::new(None));
        let idle_timeout = self.stream_idle_timeout;
        let pump_cancellation = cancellation.clone();
        let pump_terminal_error = Arc::clone(&terminal_error);
        let pump = tokio::spawn(async move {
            pump_body(
                object.body,
                sender,
                pump_terminal_error,
                idle_timeout,
                deadline,
                pump_cancellation,
            )
            .await
        });
        Ok(ArtifactS3SequentialRead {
            reader: ArtifactS3ReadBridge {
                receiver,
                current: Bytes::new(),
                current_offset: 0,
                terminal_error,
            },
            completion: ArtifactS3ReadCompletion { pump },
        })
    }
}

impl fmt::Debug for ArtifactS3SequentialReader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3SequentialReader")
            .field("stream_idle_timeout", &self.stream_idle_timeout)
            .finish_non_exhaustive()
    }
}

pub(crate) struct ArtifactS3SequentialRead {
    reader: ArtifactS3ReadBridge,
    completion: ArtifactS3ReadCompletion,
}

impl ArtifactS3SequentialRead {
    pub(crate) fn into_parts(self) -> (ArtifactS3ReadBridge, ArtifactS3ReadCompletion) {
        (self.reader, self.completion)
    }
}

impl fmt::Debug for ArtifactS3SequentialRead {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3SequentialRead")
            .finish_non_exhaustive()
    }
}

pub(crate) struct ArtifactS3ReadBridge {
    receiver: mpsc::Receiver<Result<Bytes, ArtifactS3RuntimeError>>,
    current: Bytes,
    current_offset: usize,
    terminal_error: Arc<Mutex<Option<ArtifactS3RuntimeError>>>,
}

impl Read for ArtifactS3ReadBridge {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            if self.current_offset < self.current.len() {
                let available = &self.current[self.current_offset..];
                let count = available.len().min(buffer.len());
                buffer[..count].copy_from_slice(&available[..count]);
                self.current_offset += count;
                return Ok(count);
            }
            self.current = Bytes::new();
            self.current_offset = 0;
            match self.receiver.blocking_recv() {
                Some(Ok(chunk)) if chunk.is_empty() => {}
                Some(Ok(chunk)) => self.current = chunk,
                Some(Err(error)) => {
                    return Err(io::Error::new(io::ErrorKind::ConnectionAborted, error));
                }
                None => {
                    if let Some(error) = self.terminal_error.lock().unwrap().take() {
                        return Err(io::Error::new(io::ErrorKind::ConnectionAborted, error));
                    }
                    return Ok(0);
                }
            }
        }
    }
}

impl fmt::Debug for ArtifactS3ReadBridge {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3ReadBridge")
            .field(
                "buffered_current_bytes",
                &self.current.len().saturating_sub(self.current_offset),
            )
            .finish_non_exhaustive()
    }
}

pub(crate) struct ArtifactS3ReadCompletion {
    pump: JoinHandle<ArtifactS3ReadPumpOutcome>,
}

impl ArtifactS3ReadCompletion {
    pub(crate) async fn wait(self) -> ArtifactS3ReadPumpOutcome {
        self.pump.await.unwrap_or_else(|_| {
            ArtifactS3ReadPumpOutcome::Runtime(runtime_error(ArtifactS3FailureKind::Protocol))
        })
    }
}

impl fmt::Debug for ArtifactS3ReadCompletion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3ReadCompletion")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactS3ReadPumpOutcome {
    Complete,
    ConsumerCancelled,
    Runtime(ArtifactS3RuntimeError),
}

impl ArtifactS3ReadPumpOutcome {
    pub(crate) const fn runtime_error(self) -> Option<ArtifactS3RuntimeError> {
        match self {
            Self::Runtime(error) => Some(error),
            Self::Complete | Self::ConsumerCancelled => None,
        }
    }
}

async fn bounded_get<F>(
    future: F,
    deadline: Instant,
    cancellation: &CancellationToken,
) -> Result<ArtifactS3GetObject, ArtifactS3RuntimeError>
where
    F: Future<Output = Result<ArtifactS3GetObject, ArtifactS3RuntimeError>>,
{
    tokio::pin!(future);
    tokio::select! {
        biased;
        () = cancellation.cancelled() => Err(runtime_error(ArtifactS3FailureKind::Cancelled)),
        () = tokio::time::sleep_until(deadline) => Err(runtime_error(ArtifactS3FailureKind::Timeout)),
        result = &mut future => result,
    }
}

async fn pump_body(
    mut body: Box<dyn ArtifactS3ReadBody>,
    sender: mpsc::Sender<Result<Bytes, ArtifactS3RuntimeError>>,
    terminal_error: Arc<Mutex<Option<ArtifactS3RuntimeError>>>,
    idle_timeout: Duration,
    deadline: Instant,
    cancellation: CancellationToken,
) -> ArtifactS3ReadPumpOutcome {
    loop {
        let next = tokio::select! {
            biased;
            () = cancellation.cancelled() => {
                Err(runtime_error(ArtifactS3FailureKind::Cancelled))
            }
            () = tokio::time::sleep_until(deadline) => {
                Err(runtime_error(ArtifactS3FailureKind::Timeout))
            }
            result = tokio::time::timeout(idle_timeout, body.next_chunk()) => {
                result.unwrap_or_else(|_| Err(runtime_error(ArtifactS3FailureKind::Timeout)))
            }
        };
        match next {
            Ok(Some(chunk)) => {
                for slice in chunk.chunks(ARTIFACT_READ_CHUNK_BYTES) {
                    let send = sender.send(Ok(Bytes::copy_from_slice(slice)));
                    tokio::pin!(send);
                    tokio::select! {
                        biased;
                        () = cancellation.cancelled() => {
                            let error = runtime_error(ArtifactS3FailureKind::Cancelled);
                            *terminal_error.lock().unwrap() = Some(error);
                            return ArtifactS3ReadPumpOutcome::Runtime(error);
                        }
                        () = tokio::time::sleep_until(deadline) => {
                            let error = runtime_error(ArtifactS3FailureKind::Timeout);
                            *terminal_error.lock().unwrap() = Some(error);
                            return ArtifactS3ReadPumpOutcome::Runtime(error);
                        }
                        result = &mut send => {
                            if result.is_err() {
                                return ArtifactS3ReadPumpOutcome::ConsumerCancelled;
                            }
                        }
                    }
                }
            }
            Ok(None) => return ArtifactS3ReadPumpOutcome::Complete,
            Err(error) => {
                *terminal_error.lock().unwrap() = Some(error);
                let _ = sender.try_send(Err(error));
                return ArtifactS3ReadPumpOutcome::Runtime(error);
            }
        }
    }
}

fn runtime_error(kind: ArtifactS3FailureKind) -> ArtifactS3RuntimeError {
    ArtifactS3RuntimeError::classify(
        ArtifactObjectOperation::Get,
        1,
        ArtifactS3FailureObservation {
            kind,
            http_status: None,
            service_code: ArtifactS3ServiceCode::Unknown,
        },
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum ArtifactS3ReadOpenError {
    #[error("Artifact S3 Object Key is invalid")]
    KeyInvalid,
    #[error("Artifact S3 object was not found")]
    Missing,
    #[error("Artifact S3 object metadata is corrupt")]
    Corrupt,
    #[error("Artifact S3 object read is unavailable")]
    Runtime(#[source] ArtifactS3RuntimeError),
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, future::pending, sync::Mutex};

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::service::artifact::{
        ArtifactCodecCompletion, ArtifactCodecWriter, ArtifactReadEncoding, ArtifactS3KeyPrefix,
        BlockingReadOutcome, lower_digest, stream_gzip_object, stream_identity_object,
    };

    const REQUEST_ID: &str = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";

    enum FakeGet {
        Object {
            content_length: Option<i64>,
            steps: VecDeque<FakeBodyStep>,
        },
        Error(ArtifactS3RuntimeError),
        Pending,
    }

    enum FakeBodyStep {
        Chunk(Bytes),
        Error(ArtifactS3RuntimeError),
        Pending,
    }

    struct FakeBody {
        steps: VecDeque<FakeBodyStep>,
    }

    #[async_trait]
    impl ArtifactS3ReadBody for FakeBody {
        async fn next_chunk(&mut self) -> Result<Option<Bytes>, ArtifactS3RuntimeError> {
            match self.steps.pop_front() {
                Some(FakeBodyStep::Chunk(bytes)) => Ok(Some(bytes)),
                Some(FakeBodyStep::Error(error)) => Err(error),
                Some(FakeBodyStep::Pending) => pending().await,
                None => Ok(None),
            }
        }
    }

    struct FakeTransport {
        action: Mutex<Option<FakeGet>>,
    }

    impl FakeTransport {
        fn new(action: FakeGet) -> Self {
            Self {
                action: Mutex::new(Some(action)),
            }
        }
    }

    #[async_trait]
    impl ArtifactS3ReadTransport for FakeTransport {
        async fn get_object_for_read(
            &self,
            _key: &ArtifactS3ObjectKey,
        ) -> Result<ArtifactS3GetObject, ArtifactS3RuntimeError> {
            let action = self.action.lock().unwrap().take().unwrap();
            match action {
                FakeGet::Object {
                    content_length,
                    steps,
                } => Ok(ArtifactS3GetObject {
                    content_length,
                    body: Box::new(FakeBody { steps }),
                }),
                FakeGet::Error(error) => Err(error),
                FakeGet::Pending => pending().await,
            }
        }
    }

    fn reader(idle: Duration) -> ArtifactS3SequentialReader {
        ArtifactS3SequentialReader::new(
            ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse("owned-prefix").unwrap()),
            idle,
        )
    }

    fn request_id() -> RequestRecordId {
        RequestRecordId::parse(REQUEST_ID).unwrap()
    }

    fn logical_key() -> ArtifactObjectKeyV1 {
        ArtifactObjectKeyV1::for_request(&request_id(), ArtifactKindV4::DownstreamRequest)
    }

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    fn encoded(body: &[u8]) -> (Bytes, ArtifactCodecCompletion) {
        let mut codec = ArtifactCodecWriter::new(Vec::new());
        codec.append(body).unwrap();
        let (bytes, completion) = codec.finish().unwrap();
        (Bytes::from(bytes), completion)
    }

    fn object(bytes: Bytes, chunk_bytes: usize) -> FakeGet {
        let content_length = i64::try_from(bytes.len()).unwrap();
        let steps = bytes
            .chunks(chunk_bytes)
            .map(|chunk| FakeBodyStep::Chunk(Bytes::copy_from_slice(chunk)))
            .collect();
        FakeGet::Object {
            content_length: Some(content_length),
            steps,
        }
    }

    async fn open(
        transport: &FakeTransport,
        expected_stored_size: u64,
        cancellation: &CancellationToken,
    ) -> Result<ArtifactS3SequentialRead, ArtifactS3ReadOpenError> {
        reader(Duration::from_secs(5))
            .open(
                transport,
                request_id(),
                ArtifactKindV4::DownstreamRequest,
                &logical_key(),
                expected_stored_size,
                deadline(),
                cancellation,
            )
            .await
    }

    async fn run_common_verifier(
        read: ArtifactS3SequentialRead,
        encoding: ArtifactReadEncoding,
        completion: &ArtifactCodecCompletion,
    ) -> (Vec<u8>, BlockingReadOutcome, ArtifactS3ReadPumpOutcome) {
        let (bridge, pump) = read.into_parts();
        let (sender, mut receiver) = mpsc::channel(4);
        let expected_stored_size = u64::try_from(completion.stored_size_bytes).unwrap();
        let expected_original_size = u64::try_from(completion.original_size_bytes).unwrap();
        let expected_object_hash = completion.object_sha256.clone();
        let expected_content_hash = completion.content_sha256.clone();
        let verifier = tokio::task::spawn_blocking(move || match encoding {
            ArtifactReadEncoding::Gzip => {
                stream_gzip_object(bridge, expected_stored_size, &expected_object_hash, sender)
            }
            ArtifactReadEncoding::Identity => stream_identity_object(
                bridge,
                expected_stored_size,
                expected_original_size,
                &expected_object_hash,
                &expected_content_hash,
                sender,
            ),
        });
        let mut emitted = Vec::new();
        while let Some(item) = receiver.recv().await {
            emitted.extend_from_slice(&item.unwrap());
        }
        let outcome = verifier.await.unwrap();
        if let BlockingReadOutcome::Verified(Some(tail)) = &outcome {
            emitted.extend_from_slice(tail);
        }
        let pump = pump.wait().await;
        (emitted, outcome, pump)
    }

    #[tokio::test]
    async fn gzip_passthrough_and_identity_share_exact_common_verifier() {
        let body = (0_u32..180_000)
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let (stored, completion) = encoded(&body);
        for encoding in [ArtifactReadEncoding::Gzip, ArtifactReadEncoding::Identity] {
            let transport = FakeTransport::new(object(stored.clone(), 91_337));
            let read = open(
                &transport,
                u64::try_from(stored.len()).unwrap(),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
            let (emitted, outcome, pump) = run_common_verifier(read, encoding, &completion).await;
            assert!(matches!(outcome, BlockingReadOutcome::Verified(_)));
            assert_eq!(pump, ArtifactS3ReadPumpOutcome::Complete);
            match encoding {
                ArtifactReadEncoding::Gzip => assert_eq!(emitted, stored),
                ArtifactReadEncoding::Identity => assert_eq!(emitted, body),
            }
        }
    }

    #[tokio::test]
    async fn missing_and_declared_size_mismatch_are_distinct_open_failures() {
        let not_found = ArtifactS3RuntimeError::classify(
            ArtifactObjectOperation::Get,
            1,
            ArtifactS3FailureObservation {
                kind: ArtifactS3FailureKind::Service,
                http_status: Some(404),
                service_code: ArtifactS3ServiceCode::NoSuchKey,
            },
        );
        assert_eq!(
            open(
                &FakeTransport::new(FakeGet::Error(not_found)),
                1,
                &CancellationToken::new(),
            )
            .await
            .unwrap_err(),
            ArtifactS3ReadOpenError::Missing
        );
        assert_eq!(
            open(
                &FakeTransport::new(FakeGet::Object {
                    content_length: Some(2),
                    steps: VecDeque::new(),
                }),
                1,
                &CancellationToken::new(),
            )
            .await
            .unwrap_err(),
            ArtifactS3ReadOpenError::Corrupt
        );
    }

    #[tokio::test]
    async fn same_size_end_corruption_withholds_no_more_than_sixty_four_kib() {
        let body = (0_u32..250_000)
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let (stored, completion) = encoded(&body);
        let mut corrupt = stored.to_vec();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 0x5a;
        let read = open(
            &FakeTransport::new(object(Bytes::from(corrupt), 200_000)),
            u64::try_from(stored.len()).unwrap(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        let (emitted, outcome, pump) =
            run_common_verifier(read, ArtifactReadEncoding::Gzip, &completion).await;
        assert_eq!(outcome, BlockingReadOutcome::Corrupt);
        assert_eq!(pump, ArtifactS3ReadPumpOutcome::Complete);
        assert!(emitted.len() < stored.len());
        assert!(stored.len() - emitted.len() <= ARTIFACT_READ_CHUNK_BYTES);
    }

    #[tokio::test]
    async fn invalid_gzip_and_content_hash_are_corrupt_not_storage_failures() {
        let body = b"identity verification body".repeat(8_000);
        let (stored, completion) = encoded(&body);

        let mut invalid_gzip = stored.to_vec();
        invalid_gzip[0] ^= 0xff;
        let read = open(
            &FakeTransport::new(object(Bytes::from(invalid_gzip), 32_000)),
            u64::try_from(stored.len()).unwrap(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        let (_, outcome, pump) =
            run_common_verifier(read, ArtifactReadEncoding::Identity, &completion).await;
        assert_eq!(outcome, BlockingReadOutcome::Corrupt);
        assert_eq!(pump, ArtifactS3ReadPumpOutcome::Complete);

        let mut wrong_content = completion.clone();
        wrong_content.content_sha256 = lower_digest(Sha256::digest(b"wrong"));
        let read = open(
            &FakeTransport::new(object(stored.clone(), 32_000)),
            u64::try_from(stored.len()).unwrap(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        let (_, outcome, _) =
            run_common_verifier(read, ArtifactReadEncoding::Identity, &wrong_content).await;
        assert_eq!(outcome, BlockingReadOutcome::Corrupt);
    }

    #[tokio::test]
    async fn midstream_transport_failure_is_storage_failed_and_never_corrupt() {
        let body = b"transport failure body".repeat(10_000);
        let (stored, completion) = encoded(&body);
        let mut steps = VecDeque::new();
        steps.push_back(FakeBodyStep::Chunk(stored.slice(..stored.len() / 2)));
        steps.push_back(FakeBodyStep::Error(runtime_error(
            ArtifactS3FailureKind::Transport,
        )));
        let transport = FakeTransport::new(FakeGet::Object {
            content_length: Some(i64::try_from(stored.len()).unwrap()),
            steps,
        });
        let read = open(
            &transport,
            u64::try_from(stored.len()).unwrap(),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        let (_, outcome, pump) =
            run_common_verifier(read, ArtifactReadEncoding::Identity, &completion).await;
        assert_eq!(outcome, BlockingReadOutcome::StorageFailed);
        assert!(matches!(
            pump,
            ArtifactS3ReadPumpOutcome::Runtime(error)
                if error.class == ArtifactRuntimeErrorClass::Transport
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn open_deadline_and_cancellation_are_bounded_and_distinct() {
        let timeout = reader(Duration::from_secs(5))
            .open(
                &FakeTransport::new(FakeGet::Pending),
                request_id(),
                ArtifactKindV4::DownstreamRequest,
                &logical_key(),
                1,
                Instant::now(),
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            timeout,
            ArtifactS3ReadOpenError::Runtime(error)
                if error.class == ArtifactRuntimeErrorClass::Timeout
        ));

        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let cancelled = reader(Duration::from_secs(5))
            .open(
                &FakeTransport::new(FakeGet::Pending),
                request_id(),
                ArtifactKindV4::DownstreamRequest,
                &logical_key(),
                1,
                deadline(),
                &cancellation,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            cancelled,
            ArtifactS3ReadOpenError::Runtime(error)
                if error.class == ArtifactRuntimeErrorClass::Cancelled
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn stream_idle_timeout_reaches_common_verifier_as_storage_failure() {
        let body = b"idle body".repeat(1_000);
        let (stored, completion) = encoded(&body);
        let mut steps = VecDeque::new();
        steps.push_back(FakeBodyStep::Chunk(stored.slice(..stored.len() / 2)));
        steps.push_back(FakeBodyStep::Pending);
        let transport = FakeTransport::new(FakeGet::Object {
            content_length: Some(i64::try_from(stored.len()).unwrap()),
            steps,
        });
        let read = reader(Duration::from_secs(5))
            .open(
                &transport,
                request_id(),
                ArtifactKindV4::DownstreamRequest,
                &logical_key(),
                u64::try_from(stored.len()).unwrap(),
                deadline(),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        let verification = tokio::spawn(async move {
            run_common_verifier(read, ArtifactReadEncoding::Gzip, &completion).await
        });
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(6)).await;
        let (_, outcome, pump) = verification.await.unwrap();
        assert_eq!(outcome, BlockingReadOutcome::StorageFailed);
        assert!(matches!(
            pump,
            ArtifactS3ReadPumpOutcome::Runtime(error)
                if error.class == ArtifactRuntimeErrorClass::Timeout
        ));
    }

    #[tokio::test]
    async fn cancellation_escapes_full_backpressure_queue_without_false_corruption() {
        let body = Bytes::from(vec![0x5a; ARTIFACT_READ_CHUNK_BYTES * 12]);
        let cancellation = CancellationToken::new();
        let read = open(
            &FakeTransport::new(object(body.clone(), body.len())),
            u64::try_from(body.len()).unwrap(),
            &cancellation,
        )
        .await
        .unwrap();
        let (bridge, completion) = read.into_parts();
        tokio::task::yield_now().await;
        cancellation.cancel();
        let outcome = completion.wait().await;
        assert!(matches!(
            outcome,
            ArtifactS3ReadPumpOutcome::Runtime(error)
                if error.class == ArtifactRuntimeErrorClass::Cancelled
        ));
        drop(bridge);
    }

    #[tokio::test]
    async fn concurrent_readers_are_independent_and_exact() {
        let body = (0_u32..80_000)
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let (stored, completion) = encoded(&body);
        let mut tasks = Vec::new();
        for index in 0..16 {
            let stored = stored.clone();
            let completion = completion.clone();
            tasks.push(tokio::spawn(async move {
                let transport = FakeTransport::new(object(stored.clone(), 7_919 + index));
                let read = open(
                    &transport,
                    u64::try_from(stored.len()).unwrap(),
                    &CancellationToken::new(),
                )
                .await
                .unwrap();
                run_common_verifier(read, ArtifactReadEncoding::Gzip, &completion).await
            }));
        }
        for task in tasks {
            let (emitted, outcome, pump) = task.await.unwrap();
            assert_eq!(emitted, stored);
            assert!(matches!(outcome, BlockingReadOutcome::Verified(_)));
            assert_eq!(pump, ArtifactS3ReadPumpOutcome::Complete);
        }
    }

    #[test]
    fn debug_surfaces_do_not_expose_namespace_key_or_hash() {
        let reader = reader(Duration::from_secs(5));
        let forbidden = ["owned-prefix", REQUEST_ID, &"a".repeat(64)];
        let debug = format!("{reader:?}");
        assert!(forbidden.iter().all(|value| !debug.contains(value)));
        let error =
            ArtifactS3ReadOpenError::Runtime(runtime_error(ArtifactS3FailureKind::Transport));
        let debug = format!("{error:?}");
        assert!(forbidden.iter().all(|value| !debug.contains(value)));
    }
}
