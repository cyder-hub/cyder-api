use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt;

use cyder_tools::log::debug;

use super::adapter::{downstream_adapter_for, noop_finalize_request, upstream_adapter_for};
use super::audit::normalize_same_wire_responses_tool_call_ids;
use super::diagnostics::{
    capture_transform_diagnostics, merge_transform_summaries, record_captured_transform_fact,
    transform_failure, transform_success,
};
use super::request_conflict::registered_request_conflict;
use super::{
    TransformAction, TransformFailure, TransformFailureOrigin, TransformOutcomeKind,
    TransformOutcomeSummary, TransformPhase, TransformReasonCode, TransformResult,
    TransformSafeSummary, TransformSemanticUnit,
};
use cyder_domain::channel::ChannelApiIdentity;
#[cfg(test)]
use cyder_domain::channel::{ChannelApiId, ChannelType};
use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinalRequestValidationError {
    pub path: &'static str,
    pub reason: &'static str,
}

impl fmt::Display for FinalRequestValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.path, self.reason)
    }
}

fn require_non_empty_string(
    data: &Value,
    path: &'static str,
    field: &str,
) -> Result<(), FinalRequestValidationError> {
    if data
        .get(field)
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
    {
        Ok(())
    } else {
        Err(FinalRequestValidationError {
            path,
            reason: "must be a non-empty string",
        })
    }
}

mod anthropic;
mod assessment;
mod clinepass;
mod cliproxyapi;
mod controls;
mod deepseek;
mod newapi;
mod ollama_cloud;
mod openai;
mod opencode_zen;
mod openrouter;
mod responses;
mod siliconflow;
mod transform;
mod validation;
mod xai;

use anthropic::*;
pub use assessment::{GenerationLossLevel, GenerationRequestAssessment, assess_generation_request};
use openai::*;
use responses::*;
pub(in crate::transform) use transform::{finalize_request_data, transform_request_data};
pub(in crate::transform) use validation::{
    validate_final_generation_request, validate_final_generation_request_for_downstream,
};

#[cfg(test)]
mod tests;
