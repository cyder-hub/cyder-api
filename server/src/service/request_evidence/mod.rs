//! Immutable request evidence domain used by the proxy and persistence layers.

pub(crate) mod diagnostic;
pub(crate) mod envelope;
pub(crate) mod finalizer;
pub(crate) mod handle;
pub(crate) mod normalization;
pub(crate) mod status;
pub(crate) mod transform;
pub(crate) mod types;
pub(crate) mod writer;

pub(crate) use diagnostic::*;
pub(crate) use envelope::*;
pub(crate) use finalizer::*;
pub(crate) use handle::*;
pub(crate) use normalization::normalize_url;
pub(crate) use status::*;
pub(crate) use transform::*;
pub(crate) use types::*;
#[cfg(test)]
pub(crate) use writer::TestRequestRecordPersistedSinkHub;
pub(crate) use writer::{
    EvidenceAdmissionResult, EvidenceSubmission, EvidenceWriter, RequestRecordPersistedContext,
    RequestRecordPersistedSink, RequestRecordPersistedSinkError, RequestRecordPersistedSinkFanout,
};
