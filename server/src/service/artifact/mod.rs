//! Typed request and response payload Artifact contracts.
//!
//! Artifact schema v3 exposes four canonical stages and COMPLETE/PARTIAL/FAILED
//! outcomes while retaining the Local v1 object layout and gzip representation.
//! Filesystem and persistence adapters live behind this closed domain boundary.

pub(crate) mod handle;
pub(crate) mod local;
pub(crate) mod reader;
pub(crate) mod reconciler;
pub(crate) mod status;
pub(crate) mod store;
pub(crate) mod types;
pub(crate) mod writer;

pub(crate) use handle::*;
pub(crate) use reader::*;
pub(crate) use reconciler::*;
pub(crate) use status::*;
pub(crate) use store::*;
pub(crate) use types::*;
pub(crate) use writer::*;
