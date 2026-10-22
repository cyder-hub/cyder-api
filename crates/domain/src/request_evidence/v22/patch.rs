use super::*;
use crate::{
    channel::ApiRequestContractId, enums::TimeoutPhase, usage::v2::UsageProducerProfileV2,
};
use serde::{Deserialize, Serialize};

pub const MAX_PATCH_VERSIONS_V22: usize = 4;
pub const MAX_PATCH_RULES_V22: usize =
    MAX_PATCH_VERSIONS_V22 * crate::payload::MAX_REQUEST_PATCH_RULES;
pub const MAX_PATCH_RELATIONS_V22: usize = MAX_PATCH_RULES_V22 * MAX_PATCH_RULES_V22;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TerminalStageV22 {
    Admission,
    Parse,
    PreDispatch,
    Upstream,
    Transform,
    DownstreamDelivery,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchRuleReferenceV22 {
    pub version_id: FactIdV22,
    pub rule_ordinal: u16,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchRelationV22 {
    pub lower: PatchRuleReferenceV22,
    pub higher: PatchRuleReferenceV22,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchApplicationResultV22 {
    NotNeeded,
    NotApplied,
    Applied,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PatchEvaluationIssueCodeV22 {
    UnsupportedRequestContract,
    DuplicateScope,
    InvalidRules,
    Conflict,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchEvaluationIssueV22 {
    pub code: PatchEvaluationIssueCodeV22,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<PatchRuleReferenceV22>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchV22 {
    pub version_ids: Vec<FactIdV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_rules: Option<Vec<PatchRuleReferenceV22>>,
    pub result: PatchApplicationResultV22,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evaluation_issue: Option<PatchEvaluationIssueV22>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<PatchRelationV22>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<PatchRelationV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_rule: Option<PatchRuleReferenceV22>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetailV22 {
    pub terminal_stage: TerminalStageV22,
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
    pub downstream_url: Option<CapturedUrlV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_summary_original_bytes: Option<NonnegativeV22>,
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
    pub rules_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_reason: Option<crate::request_evidence::ChannelApiSelectionReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_upstream_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_upstream_url: Option<CapturedUrlV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer_profile: Option<UsageProducerProfileV2>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<PatchV22>,
}
