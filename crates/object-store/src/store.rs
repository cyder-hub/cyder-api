use std::{fmt, io::Write, sync::Arc};

use tokio::runtime::Handle;

use crate::local::LocalStoreBackend;
use crate::s3::S3StoreBackend;
use crate::{
    CompletedPart, LocalStoreOptions, MultipartUpload, NamespaceMarker, ObjectCapacity, ObjectKey,
    ObjectMetadata, ObjectReader, ObjectStoreError, ObjectStoreErrorKind, ObjectStoreOperation,
    ObjectWriteOutcome, ObjectWriteSpec, ObjectWriter, S3StoreOptions, ScanPage, ScanRequest,
    StagingObjectKey, StoreHealth, UploadedPart,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BackendKind {
    Local,
    S3,
}

impl BackendKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "LOCAL",
            Self::S3 => "S3",
        }
    }
}

#[derive(Clone)]
pub struct LocalStore {
    pub(crate) inner: Arc<LocalStoreBackend>,
}

impl LocalStore {
    fn contract_only(options: LocalStoreOptions) -> Self {
        Self {
            inner: Arc::new(LocalStoreBackend::new(options)),
        }
    }
}

impl fmt::Debug for LocalStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("LocalStore")
    }
}

#[derive(Clone)]
pub struct S3Store {
    pub(crate) inner: Arc<S3StoreBackend>,
}

impl S3Store {
    fn new(options: S3StoreOptions, runtime: Handle) -> Self {
        Self {
            inner: Arc::new(S3StoreBackend::new(options, runtime)),
        }
    }
}

impl fmt::Debug for S3Store {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("S3Store")
    }
}

/// Runtime-selected concrete backend facade.
///
/// Both variants are always compiled in production. Construction and
/// [`ObjectStore::startup`] are async startup operations. Every method whose
/// name ends in `_blocking` must run on the caller's dedicated blocking worker.
/// S3 has no local staging namespace and reports no filesystem capacity;
/// Local has no multipart-upload transport. Unsupported capability calls return
/// [`ObjectStoreErrorKind::BackendUnavailable`].
pub enum ObjectStore {
    Local(LocalStore),
    S3(S3Store),
}

impl ObjectStore {
    pub async fn construct_local(options: LocalStoreOptions) -> Result<Self, ObjectStoreError> {
        // Task 8 installs the real dirfd-backed implementation behind this stable contract.
        Ok(Self::Local(LocalStore::contract_only(options)))
    }

    pub async fn construct_s3(
        options: S3StoreOptions,
        runtime: Handle,
    ) -> Result<Self, ObjectStoreError> {
        Ok(Self::S3(S3Store::new(options, runtime)))
    }

    pub const fn backend_kind(&self) -> BackendKind {
        match self {
            Self::Local(_) => BackendKind::Local,
            Self::S3(_) => BackendKind::S3,
        }
    }

    pub async fn startup(&self, marker: &NamespaceMarker) -> Result<StoreHealth, ObjectStoreError> {
        match self {
            Self::Local(store) => store.startup_blocking(marker),
            Self::S3(store) => store.inner.startup(marker).await,
        }
    }

    pub fn capacity_blocking(&self) -> Result<Option<ObjectCapacity>, ObjectStoreError> {
        match self {
            Self::Local(store) => store.capacity_blocking(),
            Self::S3(_) => Ok(None),
        }
    }

    pub fn head_blocking(&self, key: &ObjectKey) -> Result<ObjectMetadata, ObjectStoreError> {
        match self {
            Self::Local(store) => store.head_blocking(key),
            Self::S3(store) => store.inner.head_blocking(key),
        }
    }

    pub fn open_reader_blocking(&self, key: &ObjectKey) -> Result<ObjectReader, ObjectStoreError> {
        match self {
            Self::Local(store) => store.open_reader_blocking(key),
            Self::S3(store) => store.inner.open_reader_blocking(key),
        }
    }

    pub fn begin_write_blocking(
        &self,
        spec: ObjectWriteSpec,
    ) -> Result<ObjectWriter, ObjectStoreError> {
        match self {
            Self::Local(store) => store.begin_write_blocking(spec),
            Self::S3(store) => store.inner.begin_write_blocking(spec),
        }
    }

    pub fn finish_write_blocking(
        &self,
        writer: ObjectWriter,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        match self {
            Self::Local(store) => store.finish_write_blocking(writer),
            Self::S3(store) => store.inner.finish_write_blocking(writer),
        }
    }

    pub fn append_write_blocking(
        &self,
        writer: &mut ObjectWriter,
        bytes: &[u8],
    ) -> Result<(), ObjectStoreError> {
        writer.write_all(bytes).map_err(|_| {
            ObjectStoreError::new(
                self.backend_kind(),
                ObjectStoreOperation::AppendWrite,
                ObjectStoreErrorKind::Transport,
            )
        })
    }

    pub fn abort_write_blocking(&self, writer: ObjectWriter) -> Result<(), ObjectStoreError> {
        match self {
            Self::Local(store) => store.abort_write_blocking(writer),
            Self::S3(store) => store.inner.abort_write_blocking(writer),
        }
    }

    pub fn delete_blocking(&self, key: &ObjectKey) -> Result<(), ObjectStoreError> {
        match self {
            Self::Local(store) => store.delete_blocking(key),
            Self::S3(store) => store.inner.delete_blocking(key),
        }
    }

    pub fn delete_staging_blocking(&self, key: &StagingObjectKey) -> Result<(), ObjectStoreError> {
        match self {
            Self::Local(store) => store.delete_staging_blocking(key),
            Self::S3(_) => Err(self.unavailable(ObjectStoreOperation::Delete)),
        }
    }

    pub fn scan_blocking(&self, request: ScanRequest) -> Result<ScanPage, ObjectStoreError> {
        match self {
            Self::Local(store) => store.scan_blocking(request),
            Self::S3(store) => store.inner.scan_blocking(request),
        }
    }

    pub fn create_multipart_blocking(
        &self,
        spec: ObjectWriteSpec,
    ) -> Result<MultipartUpload, ObjectStoreError> {
        match self {
            Self::Local(_) => Err(self.unavailable(ObjectStoreOperation::CreateMultipart)),
            Self::S3(store) => store.inner.create_multipart_blocking(spec),
        }
    }

    pub fn upload_part_blocking(
        &self,
        upload: &MultipartUpload,
        part_number: u16,
        bytes: &[u8],
    ) -> Result<UploadedPart, ObjectStoreError> {
        match self {
            Self::Local(_) => Err(self.unavailable(ObjectStoreOperation::UploadPart)),
            Self::S3(store) => store.inner.upload_part_blocking(upload, part_number, bytes),
        }
    }

    pub fn complete_multipart_blocking(
        &self,
        upload: &MultipartUpload,
        parts: Vec<CompletedPart>,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        match self {
            Self::Local(_) => Err(self.unavailable(ObjectStoreOperation::CompleteMultipart)),
            Self::S3(store) => store.inner.complete_multipart_blocking(upload, parts),
        }
    }

    pub fn abort_multipart_blocking(
        &self,
        upload: MultipartUpload,
    ) -> Result<(), ObjectStoreError> {
        match self {
            Self::Local(_) => Err(self.unavailable(ObjectStoreOperation::AbortMultipart)),
            Self::S3(store) => store.inner.abort_multipart_blocking(upload),
        }
    }

    fn unavailable(&self, operation: ObjectStoreOperation) -> ObjectStoreError {
        ObjectStoreError::new(
            self.backend_kind(),
            operation,
            ObjectStoreErrorKind::BackendUnavailable,
        )
    }
}

impl fmt::Debug for ObjectStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(_) => formatter.write_str("ObjectStore::Local"),
            Self::S3(_) => formatter.write_str("ObjectStore::S3"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Write, path::PathBuf, time::Duration};

    use crate::{
        LocalStoreOptionsInput, RedactedSecret, S3StoreOptionsInput, S3Timeouts, ScanSpace,
    };

    use super::*;

    #[test]
    fn facade_has_exactly_the_two_production_backend_kinds() {
        let local = LocalStore::contract_only(
            LocalStoreOptions::try_new(LocalStoreOptionsInput {
                root: PathBuf::from("/tmp/cyder-object-store-contract"),
                protected_roots: vec![PathBuf::from("/tmp/cyder-protected")],
            })
            .unwrap(),
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let s3 = S3Store::new(
            S3StoreOptions::try_new(S3StoreOptionsInput {
                endpoint_url: "https://s3.example.test".to_string(),
                region: "test-1".to_string(),
                bucket: "test-bucket".to_string(),
                key_prefix: String::new(),
                access_key_id: RedactedSecret::new("access"),
                secret_access_key: RedactedSecret::new("secret"),
                timeouts: S3Timeouts {
                    connect: Duration::from_secs(5),
                    operation_attempt: Duration::from_secs(30),
                    operation: Duration::from_secs(120),
                    stream_idle: Duration::from_secs(30),
                },
            })
            .unwrap(),
            runtime.handle().clone(),
        );
        assert_eq!(ObjectStore::Local(local).backend_kind(), BackendKind::Local);
        assert_eq!(ObjectStore::S3(s3).backend_kind(), BackendKind::S3);
    }

    #[test]
    fn s3_facade_uses_injected_runtime_and_buffers_without_network_until_publish() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let options = S3StoreOptions::try_new(S3StoreOptionsInput {
            endpoint_url: "http://127.0.0.1:9000".to_string(),
            region: "test-1".to_string(),
            bucket: "private-bucket".to_string(),
            key_prefix: "private/prefix".to_string(),
            access_key_id: RedactedSecret::new("private-access"),
            secret_access_key: RedactedSecret::new("private-secret"),
            timeouts: S3Timeouts {
                connect: Duration::from_secs(1),
                operation_attempt: Duration::from_secs(2),
                operation: Duration::from_secs(3),
                stream_idle: Duration::from_secs(5),
            },
        })
        .unwrap();
        let store = runtime
            .block_on(ObjectStore::construct_s3(options, runtime.handle().clone()))
            .unwrap();
        assert_eq!(store.backend_kind(), BackendKind::S3);
        assert_eq!(store.capacity_blocking().unwrap(), None);

        let spec = ObjectWriteSpec::new(
            ObjectKey::parse("objects/v1/buffered.bin").unwrap(),
            crate::ObjectWriteCondition::IfAbsent,
        );
        let mut writer = store.begin_write_blocking(spec).unwrap();
        writer.write_all(b"buffered-exact-bytes").unwrap();
        store.abort_write_blocking(writer).unwrap();

        let staging = ObjectWriteSpec::new(
            ObjectKey::parse("objects/v1/rejected.bin").unwrap(),
            crate::ObjectWriteCondition::IfAbsent,
        )
        .with_staging_key(crate::StagingObjectKey::parse("staging/v1/rejected.tmp").unwrap());
        assert_eq!(
            store.begin_write_blocking(staging).unwrap_err().kind(),
            ObjectStoreErrorKind::InvalidInput
        );

        let staging_scan = ScanRequest::try_new(ScanSpace::Staging, None, None, 1).unwrap();
        assert_eq!(
            store.scan_blocking(staging_scan).unwrap_err().kind(),
            ObjectStoreErrorKind::BackendUnavailable
        );
        assert_eq!(
            store
                .delete_staging_blocking(
                    &crate::StagingObjectKey::parse("staging/v1/rejected.tmp").unwrap()
                )
                .unwrap_err()
                .kind(),
            ObjectStoreErrorKind::BackendUnavailable
        );
    }

    #[test]
    fn local_facade_rejects_only_the_s3_multipart_capability() {
        let local = LocalStore::contract_only(
            LocalStoreOptions::try_new(LocalStoreOptionsInput {
                root: PathBuf::from("/tmp/cyder-object-store-contract"),
                protected_roots: vec![PathBuf::from("/tmp/cyder-protected")],
            })
            .unwrap(),
        );
        let store = ObjectStore::Local(local);
        let multipart_scan = ScanRequest::try_new(ScanSpace::Multipart, None, None, 1).unwrap();
        assert_eq!(
            store.scan_blocking(multipart_scan).unwrap_err().kind(),
            ObjectStoreErrorKind::BackendUnavailable
        );
        assert_eq!(
            store
                .create_multipart_blocking(ObjectWriteSpec::new(
                    ObjectKey::parse("objects/v1/value.bin").unwrap(),
                    crate::ObjectWriteCondition::IfAbsent,
                ))
                .unwrap_err()
                .kind(),
            ObjectStoreErrorKind::BackendUnavailable
        );
    }
}
