//! Request Artifact storage, capture, read, and reconciliation adapters.

use cyder_domain::request_evidence::*;

pub(crate) const ARTIFACT_ROOT_MARKER_NAME: &str = ".cyder-request-artifact-root-v1";
pub(crate) const ARTIFACT_ROOT_MARKER_CONTENT: &[u8] = b"cyder-request-artifact-root:v1\n";

pub(crate) mod adapter;
pub(crate) mod backend;
pub(crate) mod codec;
pub(crate) mod error;
pub(crate) mod handle;
pub(crate) mod local;
pub(crate) mod reader;
pub(crate) mod reconciler;
pub(crate) mod s3;
pub(crate) mod status;
pub(crate) mod store;
pub(crate) mod transport;
pub(crate) mod writer;

pub(crate) use adapter::*;
pub(crate) use backend::*;
pub(crate) use codec::*;
pub(crate) use error::*;
pub(crate) use handle::*;
pub(crate) use reader::*;
pub(crate) use reconciler::*;
pub(crate) use s3::*;
pub(crate) use status::*;
pub(crate) use store::*;
pub(crate) use transport::*;
pub(crate) use writer::*;
