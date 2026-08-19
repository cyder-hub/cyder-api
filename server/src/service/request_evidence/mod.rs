//! Immutable request evidence domain used by the proxy and persistence layers.

pub(crate) mod envelope;
pub(crate) mod handle;
pub(crate) mod normalization;
pub(crate) mod status;
pub(crate) mod types;
pub(crate) mod writer;

pub(crate) use envelope::*;
pub(crate) use handle::*;
pub(crate) use normalization::normalize_url;
#[cfg(test)]
pub(crate) use normalization::{ERROR_SUMMARY_MAX_BYTES, URL_MAX_BYTES, normalize_error_summary};
pub(crate) use status::*;
pub(crate) use types::*;
#[cfg(test)]
pub(crate) use writer::TestRequestRecordPersistedSinkHub;
pub(crate) use writer::{
    EvidenceAdmissionResult, EvidenceSubmission, EvidenceWriter, RequestRecordPersistedContext,
    RequestRecordPersistedSink, RequestRecordPersistedSinkError,
};
