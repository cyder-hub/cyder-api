use super::*;
use crate::usage::observation::UsageProducerProfile;
use crate::{channel::ApiRequestContractId, enums::TimeoutPhase};
use serde::{Deserialize, Serialize};

pub const MAX_PATCH_VERSIONS: usize = 4;
pub const MAX_PATCH_RULES: usize = MAX_PATCH_VERSIONS * crate::payload::MAX_REQUEST_PATCH_RULES;
pub const MAX_PATCH_RELATIONS: usize = MAX_PATCH_RULES * MAX_PATCH_RULES;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TerminalStage {
    Admission,
    Parse,
    PreDispatch,
    Upstream,
    Transform,
    DownstreamDelivery,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchRuleReference {
    pub version_id: FactId,
    pub rule_ordinal: u16,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchRelation {
    pub lower: PatchRuleReference,
    pub higher: PatchRuleReference,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchApplicationResult {
    NotNeeded,
    NotApplied,
    Applied,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchEvaluationIssueCode {
    UnsupportedRequestContract,
    DuplicateScope,
    InvalidRules,
    Conflict,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchEvaluationIssue {
    pub code: PatchEvaluationIssueCode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<PatchRuleReference>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchEvidence {
    pub version_ids: Vec<FactId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_rules: Option<Vec<PatchRuleReference>>,
    pub result: PatchApplicationResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evaluation_issue: Option<PatchEvaluationIssue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<PatchRelation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<PatchRelation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_rule: Option<PatchRuleReference>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestDetail {
    pub terminal_stage: TerminalStage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downstream_http_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_http_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_phase: Option<TimeoutPhase>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downstream_url: Option<CapturedUrl>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_summary_original_bytes: Option<Nonnegative>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_request_sent_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_response_headers_after_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_first_body_chunk_after_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_upstream_response_idle_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_contract: Option<ApiRequestContractId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_reason: Option<crate::request_evidence::ChannelApiSelectionReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_upstream_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_upstream_url: Option<CapturedUrl>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer_profile: Option<UsageProducerProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<PatchEvidence>,
}
