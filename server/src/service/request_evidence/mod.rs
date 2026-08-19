//! Immutable request evidence domain used by the proxy and persistence layers.
#![allow(dead_code, unused_imports)] // The vertical slice is wired into runtime in R4.1 tasks 2-6.

pub(crate) mod handle;
pub(crate) mod normalization;
pub(crate) mod types;
pub(crate) mod writer;

pub(crate) use handle::*;
pub(crate) use normalization::{
    ERROR_SUMMARY_MAX_BYTES, URL_MAX_BYTES, normalize_error_summary, normalize_url,
};
pub(crate) use types::*;
pub(crate) use writer::{
    EvidenceWriter, RequestRecordPersistedContext, RequestRecordPersistedSink,
};
