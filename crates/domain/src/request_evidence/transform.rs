use serde::{Deserialize, Serialize};
use strum_macros::EnumString;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformSegmentV3 {
    Request,
    NonStreamResponse,
    StreamResponse,
}

impl TransformSegmentV3 {
    pub const ALL: [Self; 3] = [Self::Request, Self::NonStreamResponse, Self::StreamResponse];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "REQUEST",
            Self::NonStreamResponse => "NON_STREAM_RESPONSE",
            Self::StreamResponse => "STREAM_RESPONSE",
        }
    }

    pub(super) const fn is_response(self) -> bool {
        matches!(self, Self::NonStreamResponse | Self::StreamResponse)
    }
}

pub(crate) const TRANSFORM_DIAGNOSTIC_LIMIT: usize = 32;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformOutcomeKind {
    Passthrough,
    Lossless,
    ControlledLossMinor,
    ControlledLossMajor,
    ExplicitReject,
    FatalError,
    ObservationDegraded,
}

impl TransformOutcomeKind {
    pub const ALL: [Self; 7] = [
        Self::Passthrough,
        Self::Lossless,
        Self::ControlledLossMinor,
        Self::ControlledLossMajor,
        Self::ExplicitReject,
        Self::FatalError,
        Self::ObservationDegraded,
    ];

    /// Diagnostic V3 summary priority, most severe first.
    pub const SUMMARY_PRIORITY: [Self; 7] = [
        Self::FatalError,
        Self::ExplicitReject,
        Self::ControlledLossMajor,
        Self::ObservationDegraded,
        Self::ControlledLossMinor,
        Self::Lossless,
        Self::Passthrough,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passthrough => "passthrough",
            Self::Lossless => "lossless",
            Self::ControlledLossMinor => "controlled_loss_minor",
            Self::ControlledLossMajor => "controlled_loss_major",
            Self::ExplicitReject => "explicit_reject",
            Self::FatalError => "fatal_error",
            Self::ObservationDegraded => "observation_degraded",
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformAction {
    PassThrough,
    Send,
    Drop,
    Synthesize,
    Reject,
    Terminate,
}

impl TransformAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PassThrough => "pass_through",
            Self::Send => "send",
            Self::Drop => "drop",
            Self::Synthesize => "synthesize",
            Self::Reject => "reject",
            Self::Terminate => "terminate",
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformPhase {
    RequestDecode,
    RequestEncode,
    ResponseObserve,
    ResponseDecode,
    ResponseEncode,
    StreamDecode,
    StreamEncode,
}

impl TransformPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RequestDecode => "request_decode",
            Self::RequestEncode => "request_encode",
            Self::ResponseObserve => "response_observe",
            Self::ResponseDecode => "response_decode",
            Self::ResponseEncode => "response_encode",
            Self::StreamDecode => "stream_decode",
            Self::StreamEncode => "stream_encode",
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformSemanticUnit {
    RequestEnvelope,
    ResponseEnvelope,
    StreamFrame,
    TopKParameter,
    ToolDefinitions,
    ToolRoleMessage,
    ResponsesUnknownItem,
    Text,
    Refusal,
    ImageUrl,
    ImageData,
    AudioData,
    FileUrl,
    FileData,
    FileId,
    ExecutableCode,
    ToolCall,
    ToolResult,
    ReasoningContent,
    ImageDelta,
    ToolCallDelta,
    ReasoningDelta,
    BlobDelta,
    StreamError,
    Usage,
    Model,
    Role,
    StructuredOutput,
    Metadata,
    Lifecycle,
}

impl TransformSemanticUnit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RequestEnvelope => "request_envelope",
            Self::ResponseEnvelope => "response_envelope",
            Self::StreamFrame => "stream_frame",
            Self::TopKParameter => "top_k_parameter",
            Self::ToolDefinitions => "tool_definitions",
            Self::ToolRoleMessage => "tool_role_message",
            Self::ResponsesUnknownItem => "responses_unknown_item",
            Self::Text => "text",
            Self::Refusal => "refusal",
            Self::ImageUrl => "image_url",
            Self::ImageData => "image_data",
            Self::AudioData => "audio_data",
            Self::FileUrl => "file_url",
            Self::FileData => "file_data",
            Self::FileId => "file_id",
            Self::ExecutableCode => "executable_code",
            Self::ToolCall => "tool_call",
            Self::ToolResult => "tool_result",
            Self::ReasoningContent => "reasoning_content",
            Self::ImageDelta => "image_delta",
            Self::ToolCallDelta => "tool_call_delta",
            Self::ReasoningDelta => "reasoning_delta",
            Self::BlobDelta => "blob_delta",
            Self::StreamError => "stream_error",
            Self::Usage => "usage",
            Self::Model => "model",
            Self::Role => "role",
            Self::StructuredOutput => "structured_output",
            Self::Metadata => "metadata",
            Self::Lifecycle => "lifecycle",
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformReasonCode {
    SameWirePassthrough,
    PolicyOverride,
    LosslessConversion,
    UnsupportedTopK,
    UnsupportedToolDefinitions,
    UnsupportedToolRoleMessage,
    UnsupportedToolCallDelta,
    UnsupportedReasoning,
    UnsupportedBlobDelta,
    UnsupportedStructuredError,
    UnsupportedRefusal,
    UnsupportedContent,
    UnsupportedImageDetail,
    MediaDetailNotPortable,
    MediaFilenameNotPortable,
    MediaDataUrlParametersNotPortable,
    TextDocumentMimeNormalized,
    StructuredOutputMetadataDropped,
    StructuredOutputOuterMetadataNotPortable,
    StructuredOutputEnvelopeNotPortable,
    GeminiPropertyOrderingDropped,
    UnsupportedImageDelta,
    UnknownSemanticUnit,
    DeterministicTextDowngrade,
    ObservationParseFailed,
    SourceDecodeFailed,
    TargetEncodeFailed,
    TargetSerializeFailed,
    InvalidProtocolShape,
    DiagnosticOverflow,
    SyntheticEnvelope,
    SyntheticAnthropicMaxTokens,
    SyntheticCorrelationId,
    SyntheticIndex,
    SystemInstructionMerged,
    ConsecutiveRoleMerged,
    ToolStrictnessNotPortable,
    ParallelToolPolicyNotPortable,
    ThoughtSignatureNotPortable,
    ThoughtSignatureRequired,
    ToolCorrelationSeedRequired,
    ReasoningEffortClampedToHigh,
    NoSemanticOutput,
    UpstreamUsageMissing,
    UpstreamApplicationFailed,
    IllegalUpstreamTerminal,
    UnknownIncompleteReason,
    UnknownStopReason,
    UsageComponentConflict,
    UsageSnapshotRegressed,
    UsageOverflow,
    StreamEventTypeMismatch,
    StrictSchemaConstraintNotPortable,
}

impl TransformReasonCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SameWirePassthrough => "same_wire_passthrough",
            Self::PolicyOverride => "policy_override",
            Self::LosslessConversion => "lossless_conversion",
            Self::UnsupportedTopK => "unsupported_top_k",
            Self::UnsupportedToolDefinitions => "unsupported_tool_definitions",
            Self::UnsupportedToolRoleMessage => "unsupported_tool_role_message",
            Self::UnsupportedToolCallDelta => "unsupported_tool_call_delta",
            Self::UnsupportedReasoning => "unsupported_reasoning",
            Self::UnsupportedBlobDelta => "unsupported_blob_delta",
            Self::UnsupportedStructuredError => "unsupported_structured_error",
            Self::UnsupportedRefusal => "unsupported_refusal",
            Self::UnsupportedContent => "unsupported_content",
            Self::UnsupportedImageDetail => "unsupported_image_detail",
            Self::MediaDetailNotPortable => "media_detail_not_portable",
            Self::MediaFilenameNotPortable => "media_filename_not_portable",
            Self::MediaDataUrlParametersNotPortable => "media_data_url_parameters_not_portable",
            Self::TextDocumentMimeNormalized => "text_document_mime_normalized",
            Self::StructuredOutputMetadataDropped => "structured_output_metadata_dropped",
            Self::StructuredOutputOuterMetadataNotPortable => {
                "structured_output_outer_metadata_not_portable"
            }
            Self::StructuredOutputEnvelopeNotPortable => "structured_output_envelope_not_portable",
            Self::GeminiPropertyOrderingDropped => "gemini_property_ordering_dropped",
            Self::UnsupportedImageDelta => "unsupported_image_delta",
            Self::UnknownSemanticUnit => "unknown_semantic_unit",
            Self::DeterministicTextDowngrade => "deterministic_text_downgrade",
            Self::ObservationParseFailed => "observation_parse_failed",
            Self::SourceDecodeFailed => "source_decode_failed",
            Self::TargetEncodeFailed => "target_encode_failed",
            Self::TargetSerializeFailed => "target_serialize_failed",
            Self::InvalidProtocolShape => "invalid_protocol_shape",
            Self::DiagnosticOverflow => "diagnostic_overflow",
            Self::SyntheticEnvelope => "synthetic_envelope",
            Self::SyntheticAnthropicMaxTokens => "synthetic_anthropic_max_tokens",
            Self::SyntheticCorrelationId => "synthetic_correlation_id",
            Self::SyntheticIndex => "synthetic_index",
            Self::SystemInstructionMerged => "system_instruction_merged",
            Self::ConsecutiveRoleMerged => "consecutive_role_merged",
            Self::ToolStrictnessNotPortable => "tool_strictness_not_portable",
            Self::ParallelToolPolicyNotPortable => "parallel_tool_policy_not_portable",
            Self::ThoughtSignatureNotPortable => "thought_signature_not_portable",
            Self::ThoughtSignatureRequired => "thought_signature_required",
            Self::ToolCorrelationSeedRequired => "tool_correlation_seed_required",
            Self::ReasoningEffortClampedToHigh => "reasoning_effort_clamped_to_high",
            Self::NoSemanticOutput => "no_semantic_output",
            Self::UpstreamUsageMissing => "upstream_usage_missing",
            Self::UpstreamApplicationFailed => "upstream_application_failed",
            Self::IllegalUpstreamTerminal => "illegal_upstream_terminal",
            Self::UnknownIncompleteReason => "unknown_incomplete_reason",
            Self::UnknownStopReason => "unknown_stop_reason",
            Self::UsageComponentConflict => "usage_component_conflict",
            Self::UsageSnapshotRegressed => "usage_snapshot_regressed",
            Self::UsageOverflow => "usage_overflow",
            Self::StreamEventTypeMismatch => "stream_event_type_mismatch",
            Self::StrictSchemaConstraintNotPortable => "strict_schema_constraint_not_portable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, EnumString)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformFailureOrigin {
    DownstreamInput,
    TargetCapability,
    UpstreamPayload,
    TargetEncoding,
    InternalInvariant,
}

impl TransformFailureOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DownstreamInput => "downstream_input",
            Self::TargetCapability => "target_capability",
            Self::UpstreamPayload => "upstream_payload",
            Self::TargetEncoding => "target_encoding",
            Self::InternalInvariant => "internal_invariant",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_schema_reason_has_stable_bounded_wire_and_log_names() {
        let reason = TransformReasonCode::StrictSchemaConstraintNotPortable;
        assert_eq!(reason.as_str(), "strict_schema_constraint_not_portable");
        assert_eq!(
            serde_json::to_value(reason).unwrap(),
            serde_json::json!("STRICT_SCHEMA_CONSTRAINT_NOT_PORTABLE")
        );
        assert_eq!(
            serde_json::from_value::<TransformReasonCode>(serde_json::json!(
                "STRICT_SCHEMA_CONSTRAINT_NOT_PORTABLE"
            ))
            .unwrap(),
            reason
        );
        assert_eq!(
            "STRICT_SCHEMA_CONSTRAINT_NOT_PORTABLE"
                .parse::<TransformReasonCode>()
                .unwrap(),
            reason
        );
    }
}
