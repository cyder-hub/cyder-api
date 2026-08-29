//! Artifact-specific S3 writer composition over `cyder-object-store`.

#[cfg(test)]
mod minio_conformance;
mod writer;
pub(crate) use writer::*;
