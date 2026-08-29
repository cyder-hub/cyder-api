//! Closed Artifact-only physical storage facade.

use std::{
    fmt,
    io::{self, Read},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use cyder_object_store::{
    MultipartUpload, ObjectKey, ObjectReader, ObjectStore, ObjectStoreError, ObjectStoreErrorKind,
    ScanCursor, ScanEntryKind, ScanRequest, ScanSpace, StagingObjectKey,
};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactKindV4, ArtifactLocalObjectStoreSpec, ArtifactObjectKeyV1,
    ArtifactObjectStoreAdapterError, ArtifactObjectStoreSpec, ArtifactS3MemoryAccount,
    ArtifactS3StreamWriteError, ArtifactS3StreamWriter, ArtifactStorageBackendV4,
    ArtifactTransportStore, artifact_namespace_marker,
    local::{
        LocalArtifactStreamWriter, LocalArtifactWriteError, LocalFinalObjectKeyV1,
        LocalStagingKeyV1, start_artifact_stream, write_artifact,
    },
};
use cyder_domain::request_evidence::RequestRecordId;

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
    Local(ArtifactLocalBackend),
    S3(ArtifactS3Backend),
}

pub(crate) struct ArtifactLocalBackend {
    store: ArtifactTransportStore,
    unknown_root_entries: usize,
}

pub(crate) struct ArtifactS3Backend {
    store: ArtifactTransportStore,
    operation_timeout: Duration,
    unknown_objects: AtomicUsize,
}

impl ArtifactObjectBackend {
    pub(crate) fn local(store: Arc<ObjectStore>, unknown_root_entries: usize) -> Self {
        Self::Local(ArtifactLocalBackend {
            store: ArtifactTransportStore::production(store),
            unknown_root_entries,
        })
    }

    #[cfg(test)]
    pub(crate) fn in_memory_local(
        store: Arc<cyder_object_store::test_support::InMemoryObjectStore>,
        unknown_root_entries: usize,
    ) -> Self {
        Self::Local(ArtifactLocalBackend {
            store: ArtifactTransportStore::in_memory(store),
            unknown_root_entries,
        })
    }

    pub(crate) fn s3(
        store: Arc<ObjectStore>,
        operation_timeout: Duration,
        unknown_objects: usize,
    ) -> Self {
        debug_assert_eq!(store.backend_kind(), cyder_object_store::BackendKind::S3);
        Self::S3(ArtifactS3Backend {
            store: ArtifactTransportStore::production(store),
            operation_timeout,
            unknown_objects: AtomicUsize::new(unknown_objects),
        })
    }

    #[cfg(test)]
    pub(crate) fn in_memory_s3(
        store: Arc<cyder_object_store::test_support::InMemoryObjectStore>,
        operation_timeout: Duration,
        unknown_objects: usize,
    ) -> Self {
        Self::S3(ArtifactS3Backend {
            store: ArtifactTransportStore::in_memory(store),
            operation_timeout,
            unknown_objects: AtomicUsize::new(unknown_objects),
        })
    }

    pub(crate) const fn storage_backend(&self) -> ArtifactStorageBackendV4 {
        match self {
            Self::Local(_) => ArtifactStorageBackendV4::Local,
            Self::S3(_) => ArtifactStorageBackendV4::S3,
        }
    }

    pub(crate) fn unknown_root_entries(&self) -> usize {
        match self {
            Self::Local(backend) => backend.unknown_root_entries,
            Self::S3(backend) => backend.unknown_objects.load(Ordering::Acquire),
        }
    }

    /// Returns local filesystem capacity when the selected backend is bounded
    /// by local disk. S3 capacity is governed by its own health probe and the
    /// shared memory budget, so it deliberately has no synthetic disk value.
    pub(crate) fn capacity(
        &self,
    ) -> Result<Option<ArtifactObjectCapacity>, ArtifactObjectCapacityError> {
        self.store()
            .capacity_blocking()
            .map(|capacity| {
                capacity.map(|capacity| ArtifactObjectCapacity {
                    total_bytes: capacity.total_bytes,
                    free_bytes: capacity.available_bytes,
                })
            })
            .map_err(ArtifactObjectCapacityError::Transport)
    }

    pub(crate) async fn probe_and_recover_s3(&self) -> Result<bool, ObjectStoreError> {
        let Self::S3(backend) = self else {
            return Ok(false);
        };
        let marker = artifact_namespace_marker().map_err(|_| {
            ObjectStoreError::new(
                cyder_object_store::BackendKind::S3,
                cyder_object_store::ObjectStoreOperation::Startup,
                ObjectStoreErrorKind::InvalidInput,
            )
        })?;
        let status = backend.store.startup(&marker).await?;
        backend.unknown_objects.store(
            usize::try_from(status.unknown_objects).unwrap_or(usize::MAX),
            Ordering::Release,
        );
        Ok(status.unknown_objects > 0)
    }

    fn store(&self) -> &ArtifactTransportStore {
        match self {
            Self::Local(backend) => &backend.store,
            Self::S3(backend) => &backend.store,
        }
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
            Self::Local(backend) => {
                let spec = ArtifactLocalObjectStoreSpec::try_for_request(
                    request_id,
                    artifact_kind,
                    nonce,
                )?;
                write_artifact(&backend.store, spec, body)
                    .map(|success| ArtifactObjectWriteSuccess {
                        stored_size_bytes: success.stored_size_bytes,
                        content_sha256: success.content_sha256,
                        object_sha256: success.object_sha256,
                        storage_backend: ArtifactStorageBackendV4::Local,
                        object_key: success.final_key.object_key().clone(),
                        reused_existing: success.reused_existing,
                    })
                    .map_err(ArtifactObjectWriteError::from)
            }
            Self::S3(backend) => {
                let spec = ArtifactObjectStoreSpec::try_for_request(&request_id, artifact_kind)?;
                let mut writer = ArtifactS3StreamWriter::new(spec, memory_account);
                let deadline = backend.operation_deadline().min(deadline);
                writer
                    .append(&backend.store, body, deadline, cancellation)
                    .map_err(ArtifactObjectWriteError::S3Stream)?;
                writer
                    .finish(&backend.store, deadline, cancellation)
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
            Self::Local(backend) => {
                let spec = ArtifactLocalObjectStoreSpec::try_for_request(
                    request_id,
                    artifact_kind,
                    nonce,
                )?;
                start_artifact_stream(&backend.store, spec)
                    .map(ArtifactObjectStreamWriter::Local)
                    .map_err(ArtifactObjectWriteError::from)
            }
            Self::S3(_) => {
                let spec = ArtifactObjectStoreSpec::try_for_request(&request_id, artifact_kind)?;
                Ok(ArtifactObjectStreamWriter::S3(ArtifactS3StreamWriter::new(
                    spec,
                    memory_account,
                )))
            }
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
            (Self::S3(backend), ArtifactObjectStreamWriter::S3(writer)) => writer
                .append(
                    &backend.store,
                    batch,
                    backend.operation_deadline(),
                    cancellation,
                )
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
            (Self::Local(backend), ArtifactObjectStreamWriter::Local(writer)) => writer
                .finalize(&backend.store)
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
                writer
                    .finish(&backend.store, backend.operation_deadline(), cancellation)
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
            (Self::Local(backend), ArtifactObjectStreamWriter::Local(writer)) => writer
                .abort(&backend.store)
                .map_err(ArtifactObjectWriteError::from),
            (Self::S3(backend), ArtifactObjectStreamWriter::S3(writer)) => writer
                .abort(&backend.store, backend.operation_deadline())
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
        let transport_spec =
            ArtifactObjectStoreSpec::try_from_persisted(&request_id, artifact_kind, object_key)
                .map_err(|_| ArtifactObjectReadOpenError::KeyInvalid)?;
        let metadata = self
            .store()
            .head_blocking(transport_spec.object_key())
            .map_err(map_read_store_error)?;
        if metadata.size_bytes != expected_stored_size_bytes {
            return Err(ArtifactObjectReadOpenError::SizeMismatch);
        }
        let reader = self
            .store()
            .open_reader_blocking(transport_spec.object_key())
            .map_err(map_read_store_error)?;
        Ok(ArtifactOpenedObject {
            reader: ArtifactObjectReader(reader),
            stored_size_bytes: metadata.size_bytes,
        })
    }

    pub(crate) fn head(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        object_key: &ArtifactObjectKeyV1,
        expected_stored_size_bytes: u64,
    ) -> Result<(), ArtifactObjectReadOpenError> {
        let transport_spec =
            ArtifactObjectStoreSpec::try_from_persisted(&request_id, artifact_kind, object_key)
                .map_err(|_| ArtifactObjectReadOpenError::KeyInvalid)?;
        let metadata = self
            .store()
            .head_blocking(transport_spec.object_key())
            .map_err(map_read_store_error)?;
        if metadata.size_bytes != expected_stored_size_bytes {
            return Err(ArtifactObjectReadOpenError::SizeMismatch);
        }
        Ok(())
    }

    pub(crate) fn staging_scan_cursor(
        &self,
    ) -> Result<ArtifactObjectScanCursor, ArtifactObjectScanError> {
        match self {
            Self::Local(_) => Ok(ArtifactObjectScanCursor::new(ScanSpace::Staging, None)),
            Self::S3(_) => Err(ArtifactObjectScanError::Unsupported),
        }
    }

    pub(crate) fn final_scan_cursor(&self) -> ArtifactObjectScanCursor {
        ArtifactObjectScanCursor::new(ScanSpace::Objects, Some("objects/v1/".to_string()))
    }

    pub(crate) fn probe_scan_cursor(
        &self,
    ) -> Result<ArtifactObjectScanCursor, ArtifactObjectScanError> {
        match self {
            Self::Local(_) => Err(ArtifactObjectScanError::Unsupported),
            Self::S3(_) => Ok(ArtifactObjectScanCursor::new(
                ScanSpace::Objects,
                Some("staging/v1/probes/".to_string()),
            )),
        }
    }

    pub(crate) fn multipart_scan_cursor(
        &self,
    ) -> Result<ArtifactObjectScanCursor, ArtifactObjectScanError> {
        match self {
            Self::Local(_) => Err(ArtifactObjectScanError::Unsupported),
            Self::S3(_) => Ok(ArtifactObjectScanCursor::new(
                ScanSpace::Multipart,
                Some("objects/v1/".to_string()),
            )),
        }
    }

    pub(crate) fn scan_batch(
        &self,
        cursor: &mut ArtifactObjectScanCursor,
        limit: usize,
    ) -> Result<ArtifactObjectScanBatch, ArtifactObjectScanError> {
        cursor.scan(self.store(), limit)
    }

    pub(crate) fn remove_staging(
        &self,
        key: &ArtifactObjectStagingKey,
    ) -> Result<(), ArtifactObjectFileError> {
        match key {
            ArtifactObjectStagingKey::Local { transport, .. } => self
                .store()
                .delete_staging_blocking(transport)
                .map_err(map_file_store_error),
        }
    }

    pub(crate) fn remove_final(
        &self,
        key: &ArtifactObjectFinalKey,
    ) -> Result<(), ArtifactObjectFileError> {
        self.store()
            .delete_blocking(&key.transport)
            .map_err(map_file_store_error)
    }

    pub(crate) fn remove_probe(&self, key: &ObjectKey) -> Result<(), ArtifactObjectFileError> {
        self.store()
            .delete_blocking(key)
            .map_err(map_file_store_error)
    }

    pub(crate) fn abort_multipart(
        &self,
        upload: MultipartUpload,
    ) -> Result<(), ArtifactObjectFileError> {
        self.store()
            .abort_multipart_blocking(upload)
            .map_err(map_file_store_error)
    }
}

impl ArtifactS3Backend {
    fn operation_deadline(&self) -> tokio::time::Instant {
        tokio::time::Instant::now() + self.operation_timeout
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

pub(crate) struct ArtifactObjectReader(ObjectReader);

impl Read for ArtifactObjectReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

pub(crate) struct ArtifactObjectScanCursor {
    space: ScanSpace,
    prefix: Option<String>,
    transport: Option<ScanCursor>,
    generation: u64,
}

impl ArtifactObjectScanCursor {
    fn new(space: ScanSpace, prefix: Option<String>) -> Self {
        Self {
            space,
            prefix,
            transport: None,
            generation: 0,
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    fn scan(
        &mut self,
        store: &ArtifactTransportStore,
        limit: usize,
    ) -> Result<ArtifactObjectScanBatch, ArtifactObjectScanError> {
        let request = ScanRequest::try_new(
            self.space,
            self.prefix.clone(),
            self.transport.take(),
            limit,
        )
        .map_err(ArtifactObjectScanError::Contract)?;
        let page = store
            .scan_blocking(request)
            .map_err(ArtifactObjectScanError::Store)?;
        let completed = page.next_cursor.is_none();
        self.transport = page.next_cursor;
        if completed {
            self.generation = self.generation.saturating_add(1);
        }
        let mut unknown = page.unknown;
        let entries = page
            .entries
            .into_iter()
            .map(|entry| match (self.space, entry.kind()) {
                (ScanSpace::Staging, ScanEntryKind::Staging) => entry
                    .staging_key()
                    .zip(entry.modified_at_unix_ms())
                    .and_then(|(transport, modified_at_millis)| {
                        LocalStagingKeyV1::parse(transport.as_str())
                            .ok()
                            .map(|business| ArtifactObjectScannedEntry::Staging {
                                key: ArtifactObjectStagingKey::Local {
                                    business,
                                    transport: transport.clone(),
                                },
                                modified_at_millis,
                            })
                    })
                    .unwrap_or_else(|| {
                        unknown = unknown.saturating_add(1);
                        ArtifactObjectScannedEntry::Unknown
                    }),
                (ScanSpace::Objects, ScanEntryKind::Object) => entry
                    .object_key()
                    .zip(entry.modified_at_unix_ms())
                    .and_then(|(transport, modified_at_millis)| {
                        if self.prefix.as_deref() == Some("staging/v1/probes/") {
                            canonical_probe_key(transport.as_str()).then(|| {
                                ArtifactObjectScannedEntry::Probe {
                                    key: transport.clone(),
                                    modified_at_millis,
                                }
                            })
                        } else {
                            LocalFinalObjectKeyV1::parse(transport.as_str())
                                .ok()
                                .map(|business| ArtifactObjectScannedEntry::Final {
                                    key: ArtifactObjectFinalKey {
                                        business,
                                        transport: transport.clone(),
                                    },
                                    modified_at_millis,
                                })
                        }
                    })
                    .unwrap_or_else(|| {
                        unknown = unknown.saturating_add(1);
                        ArtifactObjectScannedEntry::Unknown
                    }),
                (ScanSpace::Multipart, ScanEntryKind::Multipart) => entry
                    .multipart_upload()
                    .zip(entry.modified_at_unix_ms())
                    .and_then(|(upload, initiated_at_millis)| {
                        LocalFinalObjectKeyV1::parse(upload.key().as_str())
                            .ok()
                            .map(|business| ArtifactObjectScannedEntry::Multipart {
                                business,
                                upload: upload.clone(),
                                initiated_at_millis,
                            })
                    })
                    .unwrap_or_else(|| {
                        unknown = unknown.saturating_add(1);
                        ArtifactObjectScannedEntry::Unknown
                    }),
                (_, ScanEntryKind::Unknown) => ArtifactObjectScannedEntry::Unknown,
                _ => {
                    unknown = unknown.saturating_add(1);
                    ArtifactObjectScannedEntry::Unknown
                }
            })
            .collect();
        Ok(ArtifactObjectScanBatch {
            entries,
            examined: page.examined,
            unknown,
        })
    }
}

pub(crate) struct ArtifactObjectScanBatch {
    pub(crate) entries: Vec<ArtifactObjectScannedEntry>,
    pub(crate) examined: usize,
    pub(crate) unknown: usize,
}

pub(crate) enum ArtifactObjectScannedEntry {
    Unknown,
    Staging {
        key: ArtifactObjectStagingKey,
        modified_at_millis: i64,
    },
    Final {
        key: ArtifactObjectFinalKey,
        modified_at_millis: i64,
    },
    Probe {
        key: ObjectKey,
        modified_at_millis: i64,
    },
    Multipart {
        business: LocalFinalObjectKeyV1,
        upload: MultipartUpload,
        initiated_at_millis: i64,
    },
}

pub(crate) enum ArtifactObjectStagingKey {
    Local {
        business: LocalStagingKeyV1,
        transport: StagingObjectKey,
    },
}

impl ArtifactObjectStagingKey {
    pub(crate) fn request_id(&self) -> &RequestRecordId {
        match self {
            Self::Local { business, .. } => business.request_id(),
        }
    }

    pub(crate) fn artifact_kind(&self) -> ArtifactKindV4 {
        match self {
            Self::Local { business, .. } => business.artifact_kind(),
        }
    }
}

pub(crate) struct ArtifactObjectFinalKey {
    business: LocalFinalObjectKeyV1,
    transport: ObjectKey,
}

impl ArtifactObjectFinalKey {
    pub(crate) fn request_id(&self) -> &RequestRecordId {
        self.business.request_id()
    }

    pub(crate) fn artifact_kind(&self) -> ArtifactKindV4 {
        self.business.artifact_kind()
    }
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectCapacityError {
    #[error("Artifact backend capacity probe failed")]
    Transport(#[source] ObjectStoreError),
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectWriteError {
    #[error("Artifact object key mapping failed")]
    KeyMapping(#[from] ArtifactObjectStoreAdapterError),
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
            | LocalArtifactWriteError::Abort(_)
            | LocalArtifactWriteError::InspectExisting(_)
            | LocalArtifactWriteError::InspectExistingRead(_)
            | LocalArtifactWriteError::InspectExistingChanged
            | LocalArtifactWriteError::PublishedSizeMismatch) => Self::ObjectFinalize(error),
            error @ (LocalArtifactWriteError::Begin(_)
            | LocalArtifactWriteError::Write
            | LocalArtifactWriteError::SizeOverflow) => Self::ObjectWrite(error),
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
    Storage(#[source] ObjectStoreError),
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectFileError {
    #[error("Artifact object was not found")]
    NotFound,
    #[error("Artifact object operation failed")]
    Storage(#[source] ObjectStoreError),
}

impl ArtifactObjectFileError {
    pub(crate) const fn object_store_error(&self) -> Option<ObjectStoreError> {
        match self {
            Self::Storage(error) => Some(*error),
            Self::NotFound => None,
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactObjectScanError {
    #[error("Artifact object scan failed")]
    Store(#[source] ObjectStoreError),
    #[error("Artifact object scan request is invalid")]
    Contract(#[source] cyder_object_store::ContractError),
    #[error("Artifact scan is unavailable for the active backend")]
    Unsupported,
}

impl ArtifactObjectScanError {
    pub(crate) const fn object_store_error(&self) -> Option<ObjectStoreError> {
        match self {
            Self::Store(error) => Some(*error),
            Self::Contract(_) | Self::Unsupported => None,
        }
    }
}

fn map_read_store_error(error: ObjectStoreError) -> ArtifactObjectReadOpenError {
    match error.kind() {
        ObjectStoreErrorKind::NotFound => ArtifactObjectReadOpenError::NotFound,
        ObjectStoreErrorKind::Corrupt => ArtifactObjectReadOpenError::SizeInvalid,
        _ => ArtifactObjectReadOpenError::Storage(error),
    }
}

fn canonical_probe_key(value: &str) -> bool {
    let mut components = value.split('/');
    components.next() == Some("staging")
        && components.next() == Some("v1")
        && components.next() == Some("probes")
        && components
            .next()
            .is_some_and(|nonce| uuid::Uuid::parse_str(nonce).is_ok())
        && components.next().is_none()
}

fn map_file_store_error(error: ObjectStoreError) -> ArtifactObjectFileError {
    if error.kind() == ObjectStoreErrorKind::NotFound {
        ArtifactObjectFileError::NotFound
    } else {
        ArtifactObjectFileError::Storage(error)
    }
}
