//! Artifact-specific S3 adapter foundations.

pub(crate) mod client;
mod error;
mod key;
mod probe;
mod reader;
mod reconciler;
mod writer;

#[cfg(test)]
mod conformance;
#[cfg(test)]
mod minio_conformance;

pub(crate) use client::*;
pub(crate) use error::*;
pub(crate) use key::*;
pub(crate) use probe::*;
pub(crate) use reader::*;
pub(crate) use reconciler::*;
pub(crate) use writer::*;
