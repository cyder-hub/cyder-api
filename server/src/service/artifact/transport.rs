//! Application seam over the concrete production object-store facade.

use std::sync::Arc;

use bytes::Bytes;
use cyder_object_store::{
    CompletedPart, MultipartUpload, NamespaceMarker, ObjectCapacity, ObjectKey, ObjectMetadata,
    ObjectReader, ObjectStore, ObjectStoreError, ObjectWriteOutcome, ObjectWriteSpec, ObjectWriter,
    ScanPage, ScanRequest, StagingObjectKey, StoreHealth, UploadedPart,
};

#[cfg(test)]
use cyder_object_store::test_support::InMemoryObjectStore;

/// Production contains exactly one concrete `ObjectStore::{Local,S3}`. The
/// second variant exists only in test builds so application codec, evidence,
/// and reconciliation tests can inject deterministic transport faults.
pub(crate) enum ArtifactTransportStore {
    Production(Arc<ObjectStore>),
    #[cfg(test)]
    InMemory(Arc<InMemoryObjectStore>),
}

impl ArtifactTransportStore {
    pub(crate) fn production(store: Arc<ObjectStore>) -> Self {
        Self::Production(store)
    }

    #[cfg(test)]
    pub(crate) fn in_memory(store: Arc<InMemoryObjectStore>) -> Self {
        Self::InMemory(store)
    }

    pub(crate) async fn startup(
        &self,
        marker: &NamespaceMarker,
    ) -> Result<StoreHealth, ObjectStoreError> {
        match self {
            Self::Production(store) => store.startup(marker).await,
            #[cfg(test)]
            Self::InMemory(store) => store.startup(marker).await,
        }
    }

    pub(crate) fn capacity_blocking(&self) -> Result<Option<ObjectCapacity>, ObjectStoreError> {
        match self {
            Self::Production(store) => store.capacity_blocking(),
            #[cfg(test)]
            Self::InMemory(store) => store.capacity_blocking(),
        }
    }

    pub(crate) fn head_blocking(
        &self,
        key: &ObjectKey,
    ) -> Result<ObjectMetadata, ObjectStoreError> {
        match self {
            Self::Production(store) => store.head_blocking(key),
            #[cfg(test)]
            Self::InMemory(store) => store.head_blocking(key),
        }
    }

    pub(crate) fn open_reader_blocking(
        &self,
        key: &ObjectKey,
    ) -> Result<ObjectReader, ObjectStoreError> {
        match self {
            Self::Production(store) => store.open_reader_blocking(key),
            #[cfg(test)]
            Self::InMemory(store) => store.open_reader_blocking(key),
        }
    }

    pub(crate) fn begin_write_blocking(
        &self,
        spec: ObjectWriteSpec,
    ) -> Result<ObjectWriter, ObjectStoreError> {
        match self {
            Self::Production(store) => store.begin_write_blocking(spec),
            #[cfg(test)]
            Self::InMemory(store) => store.begin_write_blocking(spec),
        }
    }

    pub(crate) fn finish_write_blocking(
        &self,
        writer: ObjectWriter,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        match self {
            Self::Production(store) => store.finish_write_blocking(writer),
            #[cfg(test)]
            Self::InMemory(store) => store.finish_write_blocking(writer),
        }
    }

    pub(crate) fn append_write_blocking(
        &self,
        writer: &mut ObjectWriter,
        bytes: &[u8],
    ) -> Result<(), ObjectStoreError> {
        match self {
            Self::Production(store) => store.append_write_blocking(writer, bytes),
            #[cfg(test)]
            Self::InMemory(store) => store.append_write_blocking(writer, bytes),
        }
    }

    pub(crate) fn abort_write_blocking(
        &self,
        writer: ObjectWriter,
    ) -> Result<(), ObjectStoreError> {
        match self {
            Self::Production(store) => store.abort_write_blocking(writer),
            #[cfg(test)]
            Self::InMemory(store) => store.abort_write_blocking(writer),
        }
    }

    pub(crate) fn delete_blocking(&self, key: &ObjectKey) -> Result<(), ObjectStoreError> {
        match self {
            Self::Production(store) => store.delete_blocking(key),
            #[cfg(test)]
            Self::InMemory(store) => store.delete_blocking(key),
        }
    }

    pub(crate) fn delete_staging_blocking(
        &self,
        key: &StagingObjectKey,
    ) -> Result<(), ObjectStoreError> {
        match self {
            Self::Production(store) => store.delete_staging_blocking(key),
            #[cfg(test)]
            Self::InMemory(store) => store.delete_staging_blocking(key),
        }
    }

    pub(crate) fn scan_blocking(&self, request: ScanRequest) -> Result<ScanPage, ObjectStoreError> {
        match self {
            Self::Production(store) => store.scan_blocking(request),
            #[cfg(test)]
            Self::InMemory(store) => store.scan_blocking(request),
        }
    }

    pub(crate) fn create_multipart_blocking(
        &self,
        spec: ObjectWriteSpec,
    ) -> Result<MultipartUpload, ObjectStoreError> {
        match self {
            Self::Production(store) => store.create_multipart_blocking(spec),
            #[cfg(test)]
            Self::InMemory(store) => store.create_multipart_blocking(spec),
        }
    }

    pub(crate) fn upload_part_blocking(
        &self,
        upload: &MultipartUpload,
        part_number: u16,
        bytes: Bytes,
    ) -> Result<UploadedPart, ObjectStoreError> {
        match self {
            Self::Production(store) => {
                store.upload_part_blocking(upload, part_number, bytes.as_ref())
            }
            #[cfg(test)]
            Self::InMemory(store) => store.upload_part_blocking(upload, part_number, bytes),
        }
    }

    pub(crate) fn complete_multipart_blocking(
        &self,
        upload: &MultipartUpload,
        parts: Vec<CompletedPart>,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        match self {
            Self::Production(store) => store.complete_multipart_blocking(upload, parts),
            #[cfg(test)]
            Self::InMemory(store) => store.complete_multipart_blocking(upload, parts),
        }
    }

    pub(crate) fn abort_multipart_blocking(
        &self,
        upload: MultipartUpload,
    ) -> Result<(), ObjectStoreError> {
        match self {
            Self::Production(store) => store.abort_multipart_blocking(upload),
            #[cfg(test)]
            Self::InMemory(store) => store.abort_multipart_blocking(upload),
        }
    }
}
