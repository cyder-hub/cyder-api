//! Artifact-specific S3 writer composition over `cyder-object-store`.

#[cfg(any(test, feature = "test-support"))]
pub(crate) mod minio_conformance;
mod writer;
pub(crate) use writer::*;
