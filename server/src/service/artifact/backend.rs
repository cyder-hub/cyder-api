//! Closed Artifact-only physical storage facade.

use std::{
    fmt, io,
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use bytes::Bytes;
use thiserror::Error;
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactKindV4, ArtifactObjectKeyV1, ArtifactS3Client, ArtifactS3MemoryAccount,
    ArtifactS3StartupError, ArtifactS3StreamWriteError, ArtifactS3StreamWriter,
    ArtifactStorageBackendV4,
    local::{
        LocalArtifactCapacityError, LocalArtifactFileError, LocalArtifactObjectReader,
        LocalArtifactReadOpenError, LocalArtifactRoot, LocalArtifactScanCursor,
        LocalArtifactScanError, LocalArtifactScannedEntry, LocalArtifactStreamWriter,
        LocalArtifactWriteError, LocalFinalObjectKeyV1, LocalStagingKeyV1,
    },
};
use crate::service::request_evidence::RequestRecordId;

const STAGING_NONCE_HEX_LEN: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ArtifactStagingNonceV1([u8; 16]);

impl ArtifactStagingNonceV1 {
    pub(crate) const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub(crate) fn parse(value: &str) -> Result<Self, ArtifactStagingNonceError> {
        if value.len() != STAGING_NONCE_HEX_LEN
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        {
            return Err(ArtifactStagingNonceError);
        }
        let mut bytes = [0_u8; 16];
        for (index, byte) in bytes.iter_mut().enumerate() {
            let offset = index * 2;
            *byte = u8::from_str_radix(&value[offset..offset + 2], 16)
                .map_err(|_| ArtifactStagingNonceError)?;
        }
        Ok(Self(bytes))
    }

    pub(crate) fn encode(self) -> String {
        const LOWER_HEX: &[u8; 16] = b"0123456789abcdef";
        let mut encoded = String::with_capacity(STAGING_NONCE_HEX_LEN);
        for byte in self.0 {
            encoded.push(char::from(LOWER_HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(LOWER_HEX[usize::from(byte & 0x0f)]));
        }
        encoded
    }
}

impl fmt::Debug for ArtifactStagingNonceV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactStagingNonceV1(<redacted>)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("Artifact staging nonce is invalid")]
pub(crate) struct ArtifactStagingNonceError;

/// Runtime-selected backend. The variant is fixed at startup and is shared by
/// every Artifact component; persisted manifest metadata never dispatches it.
pub(crate) enum ArtifactObjectBackend {
    Local(Arc<LocalArtifactRoot>),
    S3(ArtifactS3Backend),
}

pub(crate) struct ArtifactS3Backend {
    client: Arc<ArtifactS3Client>,
    runtime: Handle,
    unknown_objects: AtomicUsize,
}

impl ArtifactObjectBackend {
    pub(crate) fn local(root: Arc<LocalArtifactRoot>) -> Self {
        Self::Local(root)
    }

    pub(crate) fn s3(
        client: Arc<ArtifactS3Client>,
        unknown_objects: usize,
    ) -> Result<Self, ArtifactObjectBackendInitializationError> {
        let runtime = Handle::try_current()
            .map_err(|_| ArtifactObjectBackendInitializationError::RuntimeUnavailable)?;
        Ok(Self::S3(ArtifactS3Backend {
            client,
            runtime,
            unknown_objects: AtomicUsize::new(unknown_objects),
        }))
    }

    pub(crate) const fn storage_backend(&self) -> ArtifactStorageBackendV4 {
        match self {
            Self::Local(_) => ArtifactStorageBackendV4::Local,
            Self::S3(_) => ArtifactStorageBackendV4::S3,
        }
    }

    pub(crate) fn unknown_root_entries(&self) -> usize {
        match self {
            Self::Local(root) => root.unknown_root_entries(),
            Self::S3(backend) => backend.unknown_objects.load(Ordering::Acquire),
        }
    }

    /// Returns local filesystem capacity when the selected backend is bounded
    /// by local disk. S3 capacity is governed by its own health probe and the
    /// shared memory budget, so it deliberately has no synthetic disk value.
    pub(crate) fn capacity(
        &self,
    ) -> Result<Option<ArtifactObjectCapacity>, ArtifactObjectCapacityError> {
        match self {
            Self::Local(root) => root
                .filesystem_capacity()
                .map(|capacity| {
                    Some(ArtifactObjectCapacity {
                        total_bytes: capacity.total_bytes,
                        free_bytes: capacity.free_bytes,
                    })
                })
                .map_err(ArtifactObjectCapacityError::Local),
            Self::S3(_) => Ok(None),
        }
    }

    pub(crate) fn s3_client(&self) -> Option<&Arc<ArtifactS3Client>> {
        match self {
            Self::Local(_) => None,
            Self::S3(backend) => Some(&backend.client),
        }
    }

    pub(crate) async fn probe_and_recover_s3(&self) -> Result<bool, ArtifactS3StartupError> {
        let Self::S3(backend) = self else {
            return Ok(false);
        };
        let status = backend.client.startup_gate().await?;
        backend.unknown_objects.store(
            usize::try_from(status.namespace.unknown_objects).unwrap_or(usize::MAX),
            Ordering::Release,
        );
        Ok(status.observation_degraded())
    }

    pub(crate) fn write(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        body: &Bytes,
        nonce: ArtifactStagingNonceV1,
        memory_account: Arc<dyn ArtifactS3MemoryAccount>,
        deadline: tokio::time::Instant,
        cancellation: &CancellationToken,
    ) -> Result<ArtifactObjectWriteSuccess, ArtifactObjectWriteError> {
        match self {
            Self::Local(root) => root
                .write_artifact(request_id, artifact_kind, body, nonce)
                .map(|success| ArtifactObjectWriteSuccess {
                    stored_size_bytes: success.stored_size_bytes,
                    content_sha256: success.content_sha256,
                    object_sha256: success.object_sha256,
                    storage_backend: ArtifactStorageBackendV4::Local,
                    object_key: success.final_key.object_key().clone(),
                    reused_existing: success.reused_existing,
                })
                .map_err(ArtifactObjectWriteError::from),
            Self::S3(backend) => {
                let mut writer =
                    backend
                        .client
                        .start_stream_writer(request_id, artifact_kind, memory_account);
                backend
                    .runtime
                    .block_on(async {
                        backend
                            .client
                            .append_stream_writer(
                                &mut writer,
                                body,
                                backend.client.operation_deadline().min(deadline),
                                cancellation,
                            )
                            .await?;
                        backend
                            .client
                            .finish_stream_writer(
                                writer,
                                backend.client.operation_deadline().min(deadline),
                                cancellation,
                            )
                            .await
                    })
                    .map_err(ArtifactObjectWriteError::S3Stream)
            }
        }
    }

    pub(crate) fn start_stream(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        nonce: ArtifactStagingNonceV1,
        memory_account: Arc<dyn ArtifactS3MemoryAccount>,
    ) -> Result<ArtifactObjectStreamWriter, ArtifactObjectWriteError> {
        match self {
            Self::Local(root) => root
                .start_artifact_stream(request_id, artifact_kind, nonce)
                .map(ArtifactObjectStreamWriter::Local)
                .map_err(ArtifactObjectWriteError::from),
            Self::S3(backend) => Ok(ArtifactObjectStreamWriter::S3(
                backend
                    .client
                    .start_stream_writer(request_id, artifact_kind, memory_account),
            )),
        }
    }

    pub(crate) fn append_stream(
        &self,
        writer: &mut ArtifactObjectStreamWriter,
        batch: &Bytes,
        cancellation: &CancellationToken,
    ) -> Result<(), ArtifactObjectWriteError> {
        match (self, writer) {
            (Self::Local(_), ArtifactObjectStreamWriter::Local(writer)) => {
                writer.append(batch).map_err(ArtifactObjectWriteError::from)
            }
            (Self::S3(backend), ArtifactObjectStreamWriter::S3(writer)) => backend
                .runtime
                .block_on(backend.client.append_stream_writer(
                    writer,
                    batch,
                    backend.client.operation_deadline(),
                    cancellation,
                ))
                .map_err(ArtifactObjectWriteError::S3Stream),
            _ => Err(ArtifactObjectWriteError::BackendMismatch),
        }
    }

    pub(crate) fn finalize_stream(
        &self,
        writer: ArtifactObjectStreamWriter,
        cancellation: &CancellationToken,
    ) -> Result<(ArtifactObjectWriteSuccess, i64), ArtifactObjectWriteError> {
        match (self, writer) {
            (Self::Local(root), ArtifactObjectStreamWriter::Local(writer)) => writer
                .finalize(root)
                .map(|(success, original_size_bytes)| {
                    (
                        ArtifactObjectWriteSuccess {
                            stored_size_bytes: success.stored_size_bytes,
                            content_sha256: success.content_sha256,
                            object_sha256: success.object_sha256,
                            storage_backend: ArtifactStorageBackendV4::Local,
                            object_key: success.final_key.object_key().clone(),
                            reused_existing: success.reused_existing,
                        },
                        original_size_bytes,
                    )
                })
                .map_err(ArtifactObjectWriteError::from),
            (Self::S3(backend), ArtifactObjectStreamWriter::S3(writer)) => {
                let original_size_bytes = writer.original_size_bytes();
                backend
                    .runtime
                    .block_on(backend.client.finish_stream_writer(
                        writer,
                        backend.client.operation_deadline(),
                        cancellation,
                    ))
                    .map(|success| (success, original_size_bytes))
                    .map_err(ArtifactObjectWriteError::S3Stream)
            }
            _ => Err(ArtifactObjectWriteError::BackendMismatch),
        }
    }

    pub(crate) fn abort_stream(
        &self,
        writer: ArtifactObjectStreamWriter,
    ) -> Result<(), ArtifactObjectWriteError> {
        match (self, writer) {
            (Self::Local(root), ArtifactObjectStreamWriter::Local(writer)) => {
                writer.abort(root).map_err(ArtifactObjectWriteError::from)
            }
            (Self::S3(backend), ArtifactObjectStreamWriter::S3(writer)) => backend
                .runtime
                .block_on(
                    backend
                        .client
                        .abort_stream_writer(writer, backend.client.operation_deadline()),
                )
                .map_err(ArtifactObjectWriteError::S3Stream),
            _ => Err(ArtifactObjectWriteError::BackendMismatch),
        }
    }

    pub(crate) fn open(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        object_key: &ArtifactObjectKeyV1,
        expected_stored_size_bytes: u64,
    ) -> Result<ArtifactOpenedObject, ArtifactObjectReadOpenError> {
        match self {
            Self::Local(root) => {
                let key = LocalFinalObjectKeyV1::parse_for_request(
                    request_id,
                    artifact_kind,
                    object_key.as_str(),
                )
                .map_err(|_| ArtifactObjectReadOpenError::KeyInvalid)?;
                root.open_object_for_read(&key, expected_stored_size_bytes)
                    .map(|opened| {
                        let (reader, stored_size_bytes) = opened.into_parts();
                        ArtifactOpenedObject {
                            reader: ArtifactObjectReader::Local(reader),
                            stored_size_bytes,
                        }
                    })
                    .map_err(ArtifactObjectReadOpenError::from)
            }
            Self::S3(_) => Err(ArtifactObjectReadOpenError::Storage),
        }
    }

    pub(crate) fn staging_scan_cursor(
        &self,
    ) -> Result<ArtifactObjectScanCursor, ArtifactObjectScanError> {
        match self {
            Self::Local(root) => root
                .staging_scan_cursor()
                .map(ArtifactObjectScanCursor::Local)
                .map_err(ArtifactObjectScanError::Local),
            Self::S3(_) => Err(ArtifactObjectScanError::Unsupported),
        }
    }

    pub(crate) fn final_scan_cursor(
        &self,
    ) -> Result<ArtifactObjectScanCursor, ArtifactObjectScanError> {
        match self {
            Self::Local(root) => root
                .final_scan_cursor()
                .map(ArtifactObjectScanCursor::Local)
                .map_err(ArtifactObjectScanError::Local),
            Self::S3(_) => Err(ArtifactObjectScanError::Unsupported),
        }
    }

    pub(crate) fn scan_batch(
        &self,
        cursor: &mut ArtifactObjectScanCursor,
        limit: usize,
    ) -> Result<ArtifactObjectScanBatch, ArtifactObjectScanError> {
        match (self, cursor) {
            (Self::Local(root), ArtifactObjectScanCursor::Local(cursor)) => {
                let batch = root
                    .scan_batch(cursor, limit)
                    .map_err(ArtifactObjectScanError::Local)?;
                Ok(ArtifactObjectScanBatch {
                    entries: batch
                        .entries
                        .into_iter()
                        .map(|entry| match entry {
                            LocalArtifactScannedEntry::Structural => {
                                ArtifactObjectScannedEntry::Structural
                            }
                            LocalArtifactScannedEntry::Unknown => {
                                ArtifactObjectScannedEntry::Unknown
                            }
                            LocalArtifactScannedEntry::Staging {
                                key,
                                modified_at_millis,
                            } => ArtifactObjectScannedEntry::Staging {
                                key: ArtifactObjectStagingKey::Local(key),
                                modified_at_millis,
                            },
                            LocalArtifactScannedEntry::Final {
                                key,
                                modified_at_millis,
                            } => ArtifactObjectScannedEntry::Final {
                                key: ArtifactObjectFinalKey::Local(key),
                                modified_at_millis,
                            },
                        })
                        .collect(),
                    examined: batch.examined,
                    unknown: batch.unknown,
                })
            }
            _ => Err(ArtifactObjectScanError::Unsupported),
        }
    }

    pub(crate) fn remove_staging(
        &self,
        key: &ArtifactObjectStagingKey,
    ) -> Result<(), ArtifactObjectFileError> {
        match (self, key) {
            (Self::Local(root), ArtifactObjectStagingKey::Local(key)) => root
                .remove_staging(key)
                .map_err(ArtifactObjectFileError::from),
            _ => Err(ArtifactObjectFileError::Unsupported),
        }
    }

    pub(crate) fn remove_final(
        &self,
        key: &ArtifactObjectFinalKey,
    ) -> Result<(), ArtifactObjectFileError> {
        match (self, key) {
            (Self::Local(root), ArtifactObjectFinalKey::Local(key)) => root
                .remove_final(key)
                .map_err(ArtifactObjectFileError::from),
            _ => Err(ArtifactObjectFileError::Unsupported),
        }
    }
}

impl fmt::Debug for ArtifactObjectBackend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(_) => formatter.write_str("ArtifactObjectBackend::Local"),
            Self::S3(_) => formatter.write_str("ArtifactObjectBackend::S3"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactObjectCapacity {
    pub(crate) total_bytes: u64,
    pub(crate) free_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArtifactObjectWriteSuccess {
    pub(crate) stored_size_bytes: i64,
    pub(crate) content_sha256: String,
    pub(crate) object_sha256: String,
    pub(crate) storage_backend: ArtifactStorageBackendV4,
    pub(crate) object_key: ArtifactObjectKeyV1,
    #[allow(dead_code)]
    pub(crate) reused_existing: bool,
}

pub(crate) enum ArtifactObjectStreamWriter {
    Local(LocalArtifactStreamWriter),
    S3(ArtifactS3StreamWriter),
}

impl fmt::Debug for ArtifactObjectStreamWriter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(writer) => writer.fmt(formatter),
            Self::S3(writer) => writer.fmt(formatter),
        }
    }
}

pub(crate) struct ArtifactOpenedObject {
    reader: ArtifactObjectReader,
    stored_size_bytes: u64,
}

impl ArtifactOpenedObject {
    pub(crate) fn into_parts(self) -> (ArtifactObjectReader, u64) {
        (self.reader, self.stored_size_bytes)
    }
}

pub(crate) enum ArtifactObjectReader {
    Local(LocalArtifactObjectReader),
}

impl Read for ArtifactObjectReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Local(reader) => reader.read(buffer),
        }
    }
}

pub(crate) enum ArtifactObjectScanCursor {
    Local(LocalArtifactScanCursor),
}

impl ArtifactObjectScanCursor {
    pub(crate) fn generation(&self) -> u64 {
        match self {
            Self::Local(cursor) => cursor.generation,
        }
    }
}

pub(crate) struct ArtifactObjectScanBatch {
    pub(crate) entries: Vec<ArtifactObjectScannedEntry>,
    pub(crate) examined: usize,
    pub(crate) unknown: usize,
}

pub(crate) enum ArtifactObjectScannedEntry {
    Structural,
    Unknown,
    Staging {
        key: ArtifactObjectStagingKey,
        modified_at_millis: i64,
    },
    Final {
        key: ArtifactObjectFinalKey,
        modified_at_millis: i64,
    },
}

pub(crate) enum ArtifactObjectStagingKey {
    Local(LocalStagingKeyV1),
}

impl ArtifactObjectStagingKey {
    pub(crate) fn request_id(&self) -> &RequestRecordId {
        match self {
            Self::Local(key) => key.request_id(),
        }
    }

    pub(crate) fn artifact_kind(&self) -> ArtifactKindV4 {
        match self {
            Self::Local(key) => key.artifact_kind(),
        }
    }
}

pub(crate) enum ArtifactObjectFinalKey {
    Local(LocalFinalObjectKeyV1),
}

impl ArtifactObjectFinalKey {
    pub(crate) fn request_id(&self) -> &RequestRecordId {
        match self {
            Self::Local(key) => key.request_id(),
        }
    }

    pub(crate) fn artifact_kind(&self) -> ArtifactKindV4 {
        match self {
            Self::Local(key) => key.artifact_kind(),
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectCapacityError {
    #[error("Artifact backend capacity probe failed")]
    Local(#[source] LocalArtifactCapacityError),
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectWriteError {
    #[error("Artifact compression failed")]
    Compression,
    #[error("Artifact object conflicts with an existing object")]
    ObjectConflict,
    #[error("Artifact object finalization failed")]
    ObjectFinalize(#[source] LocalArtifactWriteError),
    #[error("Artifact object write failed")]
    ObjectWrite(#[source] LocalArtifactWriteError),
    #[error("Artifact S3 stream write failed")]
    S3Stream(#[source] ArtifactS3StreamWriteError),
    #[error("Artifact writer/backend pairing is invalid")]
    BackendMismatch,
}

impl From<LocalArtifactWriteError> for ArtifactObjectWriteError {
    fn from(error: LocalArtifactWriteError) -> Self {
        match error {
            LocalArtifactWriteError::Compression => Self::Compression,
            LocalArtifactWriteError::ObjectConflict => Self::ObjectConflict,
            error @ (LocalArtifactWriteError::Finalize(_)
            | LocalArtifactWriteError::InspectExisting(_)
            | LocalArtifactWriteError::InspectExistingIo { .. }
            | LocalArtifactWriteError::InspectExistingRead(_)
            | LocalArtifactWriteError::InspectExistingChanged) => Self::ObjectFinalize(error),
            error @ (LocalArtifactWriteError::Create(_)
            | LocalArtifactWriteError::Write
            | LocalArtifactWriteError::SyncFile(_)
            | LocalArtifactWriteError::SizeOverflow) => Self::ObjectWrite(error),
            #[cfg(test)]
            error @ LocalArtifactWriteError::Injected { .. } => Self::ObjectWrite(error),
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectReadOpenError {
    #[error("Artifact Object Key is invalid for the active backend")]
    KeyInvalid,
    #[error("Artifact object was not found")]
    NotFound,
    #[error("Artifact object size differs from metadata")]
    SizeMismatch,
    #[error("Artifact object size is invalid")]
    SizeInvalid,
    #[error("Artifact object storage is unavailable")]
    Storage,
}

impl From<LocalArtifactReadOpenError> for ArtifactObjectReadOpenError {
    fn from(error: LocalArtifactReadOpenError) -> Self {
        match error {
            LocalArtifactReadOpenError::NotFound => Self::NotFound,
            LocalArtifactReadOpenError::SizeMismatch => Self::SizeMismatch,
            LocalArtifactReadOpenError::SizeInvalid => Self::SizeInvalid,
            LocalArtifactReadOpenError::InspectFailed | LocalArtifactReadOpenError::Storage(_) => {
                Self::Storage
            }
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectFileError {
    #[error("Artifact object was not found")]
    NotFound,
    #[error("Artifact object operation failed")]
    Storage(#[source] LocalArtifactFileError),
    #[error("Artifact operation is unavailable for the active backend")]
    Unsupported,
}

impl From<LocalArtifactFileError> for ArtifactObjectFileError {
    fn from(error: LocalArtifactFileError) -> Self {
        match error {
            LocalArtifactFileError::NotFound => Self::NotFound,
            error => Self::Storage(error),
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectScanError {
    #[error("Artifact object scan failed")]
    Local(#[source] LocalArtifactScanError),
    #[error("Artifact scan is unavailable for the active backend")]
    Unsupported,
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectBackendInitializationError {
    #[error("Artifact S3 backend requires an active Tokio runtime")]
    RuntimeUnavailable,
}
