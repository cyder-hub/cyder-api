//! Typed request and response payload Artifact contracts.
//!
//! Artifact schema v4 exposes four canonical stages and COMPLETE/PARTIAL/FAILED
//! outcomes while retaining the Local v1 object layout and gzip representation.
//! Filesystem and persistence adapters live behind this closed domain boundary.

pub(crate) const ARTIFACT_ROOT_MARKER_NAME: &str = ".cyder-request-artifact-root-v1";
pub(crate) const ARTIFACT_ROOT_MARKER_CONTENT: &[u8] = b"cyder-request-artifact-root:v1\n";

pub(crate) mod backend;
pub(crate) mod codec;
pub(crate) mod handle;
pub(crate) mod local;
pub(crate) mod reader;
pub(crate) mod reconciler;
pub(crate) mod s3;
pub(crate) mod status;
pub(crate) mod store;
pub(crate) mod types;
pub(crate) mod writer;

pub(crate) use backend::*;
pub(crate) use codec::*;
pub(crate) use handle::*;
pub(crate) use reader::*;
pub(crate) use reconciler::*;
pub(crate) use s3::*;
pub(crate) use status::*;
pub(crate) use store::*;
pub(crate) use types::*;
pub(crate) use writer::*;
