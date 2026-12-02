//! Byte-transparent local and S3-compatible object transport contracts.
//!
//! Construction and startup validation are asynchronous because an S3-compatible
//! backend performs network probes. Ordinary object operations are deliberately
//! blocking: callers must invoke them from a dedicated blocking worker, never
//! directly from an asynchronous executor task. This crate does not create a
//! runtime, thread pool, worker, or background task, and it does not emit logs.

mod contract;
mod error;
mod key;
mod local;
mod options;
mod s3;
mod store;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use contract::{
    CompletedPart, ContractError, EntityTag, HealthCheck, HealthCheckKind, HealthCheckStatus,
    MultipartUpload, NamespaceMarker, ObjectCapacity, ObjectMetadata, ObjectReader,
    ObjectWriteCondition, ObjectWriteDisposition, ObjectWriteOutcome, ObjectWriteSpec,
    ObjectWriter, ScanCursor, ScanEntry, ScanEntryKind, ScanPage, ScanRequest, ScanSpace,
    StoreHealth, StoreHealthStatus, UploadedPart,
};
pub use error::{ObjectStoreError, ObjectStoreErrorKind, ObjectStoreOperation, ServiceErrorCode};
pub use key::{ObjectKey, ObjectKeyError, StagingObjectKey};
pub use options::{
    LocalStoreOptions, LocalStoreOptionsInput, OptionsError, RedactedSecret, S3StoreOptions,
    S3StoreOptionsInput, S3Timeouts,
};
pub use store::{BackendKind, LocalStore, ObjectStore, S3Store};
