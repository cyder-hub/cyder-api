use super::TransformProtocol;
use super::capability::{ProtocolCapabilityMatrix, TransformValueKind};
use cyder_domain::request_evidence::{TransformAction, TransformOutcomeKind, TransformReasonCode};

use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};

/// Read-only vocabulary for the six approved request parameter treatments.
/// This is a projection of actual transform facts, not a configurable DSL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GenerationParameterAction {
    Preserve,
    LosslessMappingOrNormalization,
    Supply,
    ExplicitOverride,
    ControlledLoss,
    Reject,
}

impl GenerationParameterAction {
    pub(crate) fn for_fact(fact: &super::TransformDiagnosticFact) -> Self {
        if matches!(
            fact.action,
            TransformAction::Reject | TransformAction::Terminate
        ) {
            return Self::Reject;
        }
        if fact.action == TransformAction::Synthesize
            && fact.reason_code == TransformReasonCode::PolicyOverride
        {
            return Self::ExplicitOverride;
        }
        if matches!(
            fact.outcome,
            TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::ControlledLossMajor
        ) {
            return Self::ControlledLoss;
        }
        match fact.action {
            TransformAction::PassThrough => Self::Preserve,
            TransformAction::Send => Self::LosslessMappingOrNormalization,
            TransformAction::Synthesize
                if fact.reason_code == TransformReasonCode::PolicyOverride =>
            {
                Self::ExplicitOverride
            }
            TransformAction::Synthesize => Self::Supply,
            TransformAction::Drop => Self::ControlledLoss,
            TransformAction::Reject | TransformAction::Terminate => Self::Reject,
        }
    }
}

impl TransformProtocol {
    fn is_openai(self) -> bool {
        matches!(
            self,
            Self::Downstream(DownstreamProtocol::Openai) | Self::Upstream(UpstreamProtocol::Openai)
        )
    }

    fn is_gemini(self) -> bool {
        matches!(
            self,
            Self::Downstream(DownstreamProtocol::Gemini) | Self::Upstream(UpstreamProtocol::Gemini)
        )
    }

    fn is_anthropic(self) -> bool {
        matches!(
            self,
            Self::Downstream(DownstreamProtocol::Anthropic)
                | Self::Upstream(UpstreamProtocol::Anthropic)
        )
    }

    fn is_responses(self) -> bool {
        matches!(
            self,
            Self::Downstream(DownstreamProtocol::Responses)
                | Self::Upstream(UpstreamProtocol::Responses)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PolicyDecision {
    pub outcome: TransformOutcomeKind,
    pub action: TransformAction,
    pub reason_code: TransformReasonCode,
}

impl PolicyDecision {
    const fn lossless() -> Self {
        Self {
            outcome: TransformOutcomeKind::Lossless,
            action: TransformAction::Send,
            reason_code: TransformReasonCode::LosslessConversion,
        }
    }

    const fn minor_drop(reason_code: TransformReasonCode) -> Self {
        Self {
            outcome: TransformOutcomeKind::ControlledLossMinor,
            action: TransformAction::Drop,
            reason_code,
        }
    }

    const fn major_reject(reason_code: TransformReasonCode) -> Self {
        Self {
            outcome: TransformOutcomeKind::ExplicitReject,
            action: TransformAction::Reject,
            reason_code,
        }
    }
}

pub(crate) struct PolicyEngine;

impl PolicyEngine {
    fn target_capabilities(target: TransformProtocol) -> Option<ProtocolCapabilityMatrix> {
        match target {
            TransformProtocol::Downstream(protocol) => {
                Some(ProtocolCapabilityMatrix::for_downstream(protocol))
            }
            TransformProtocol::Upstream(protocol) => {
                Some(ProtocolCapabilityMatrix::for_upstream(protocol))
            }
            TransformProtocol::Unified => None,
        }
    }

    fn evaluate_capability_matrix(
        target: TransformProtocol,
        kind: TransformValueKind,
    ) -> Option<PolicyDecision> {
        let capabilities = Self::target_capabilities(target)?;

        match kind {
            TransformValueKind::TopKParameter if !capabilities.request.top_k_parameter => Some(
                PolicyDecision::minor_drop(TransformReasonCode::UnsupportedTopK),
            ),
            TransformValueKind::ToolDefinitions if !capabilities.request.tool_definitions => Some(
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedToolDefinitions),
            ),
            TransformValueKind::ToolRoleMessage if !capabilities.request.tool_role_messages => {
                Some(PolicyDecision::major_reject(
                    TransformReasonCode::UnsupportedToolRoleMessage,
                ))
            }
            TransformValueKind::ReasoningHistory if !capabilities.request.reasoning_history => {
                Some(PolicyDecision::major_reject(
                    TransformReasonCode::UnsupportedReasoning,
                ))
            }
            TransformValueKind::ToolCallDelta if !capabilities.stream.tool_call_deltas => Some(
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedToolCallDelta),
            ),
            TransformValueKind::ReasoningDelta if !capabilities.stream.reasoning_deltas => Some(
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedReasoning),
            ),
            TransformValueKind::BlobDelta if !capabilities.stream.blob_deltas => Some(
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedBlobDelta),
            ),
            TransformValueKind::StreamError if !capabilities.stream.structured_errors => Some(
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedStructuredError),
            ),
            TransformValueKind::ReasoningContent if !capabilities.response.reasoning_content => {
                Some(PolicyDecision::major_reject(
                    TransformReasonCode::UnsupportedReasoning,
                ))
            }
            TransformValueKind::Refusal
                if !capabilities.response.refusal || !capabilities.structured_content.refusal =>
            {
                Some(PolicyDecision::major_reject(
                    TransformReasonCode::UnsupportedRefusal,
                ))
            }
            _ => None,
        }
    }

    pub(crate) fn evaluate(
        source: TransformProtocol,
        target: TransformProtocol,
        kind: TransformValueKind,
    ) -> PolicyDecision {
        if let Some(decision) = Self::evaluate_capability_matrix(target, kind) {
            return decision;
        }

        match (source, target, kind) {
            (_, target, TransformValueKind::ExecutableCode) if target.is_anthropic() => {
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedContent)
            }
            (_, target, TransformValueKind::ImageUrl) if target.is_gemini() => {
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedContent)
            }
            (_, target, TransformValueKind::FileUrl | TransformValueKind::ExecutableCode)
                if target.is_responses() =>
            {
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedContent)
            }
            (source, TransformProtocol::Unified, TransformValueKind::ResponsesUnknownItem)
                if source.is_responses() =>
            {
                PolicyDecision::major_reject(TransformReasonCode::UnknownSemanticUnit)
            }
            (_, target, TransformValueKind::FileUrl)
            | (_, target, TransformValueKind::ExecutableCode)
                if target.is_openai() =>
            {
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedContent)
            }
            (
                _,
                TransformProtocol::Downstream(DownstreamProtocol::Openai),
                TransformValueKind::AudioData
                | TransformValueKind::FileData
                | TransformValueKind::FileId,
            ) => PolicyDecision::major_reject(TransformReasonCode::UnsupportedContent),
            (_, target, TransformValueKind::FileId)
                if !target.is_openai() && !target.is_responses() =>
            {
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedContent)
            }
            (_, target, TransformValueKind::AudioData) if target.is_anthropic() => {
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedContent)
            }
            (_, target, TransformValueKind::ImageDelta)
                if target.is_openai() || target.is_gemini() || target.is_anthropic() =>
            {
                PolicyDecision::major_reject(TransformReasonCode::UnsupportedImageDelta)
            }
            _ => PolicyDecision::lossless(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_parameter_actions_do_not_label_approximate_mapping_as_lossless() {
        for (action, outcome, reason_code, expected) in [
            (
                TransformAction::PassThrough,
                TransformOutcomeKind::Passthrough,
                TransformReasonCode::SameWirePassthrough,
                GenerationParameterAction::Preserve,
            ),
            (
                TransformAction::Send,
                TransformOutcomeKind::Lossless,
                TransformReasonCode::LosslessConversion,
                GenerationParameterAction::LosslessMappingOrNormalization,
            ),
            (
                TransformAction::Synthesize,
                TransformOutcomeKind::Lossless,
                TransformReasonCode::SyntheticEnvelope,
                GenerationParameterAction::Supply,
            ),
            (
                TransformAction::Synthesize,
                TransformOutcomeKind::ControlledLossMinor,
                TransformReasonCode::PolicyOverride,
                GenerationParameterAction::ExplicitOverride,
            ),
            (
                TransformAction::Drop,
                TransformOutcomeKind::ControlledLossMinor,
                TransformReasonCode::UnsupportedTopK,
                GenerationParameterAction::ControlledLoss,
            ),
            (
                TransformAction::Reject,
                TransformOutcomeKind::ExplicitReject,
                TransformReasonCode::UnknownSemanticUnit,
                GenerationParameterAction::Reject,
            ),
            (
                TransformAction::Send,
                TransformOutcomeKind::ControlledLossMinor,
                TransformReasonCode::UnsupportedReasoning,
                GenerationParameterAction::ControlledLoss,
            ),
            (
                TransformAction::Terminate,
                TransformOutcomeKind::FatalError,
                TransformReasonCode::SourceDecodeFailed,
                GenerationParameterAction::Reject,
            ),
        ] {
            let fact = super::super::TransformDiagnosticFact {
                sequence: 0,
                phase: super::super::TransformPhase::RequestEncode,
                semantic_unit: super::super::TransformSemanticUnit::RequestEnvelope,
                action,
                outcome,
                reason_code,
                safe_summary: None,
            };
            assert_eq!(GenerationParameterAction::for_fact(&fact), expected);
        }
    }

    #[test]
    fn unsupported_minor_parameter_is_dropped_with_a_stable_reason() {
        let decision = PolicyEngine::evaluate(
            TransformProtocol::Unified,
            TransformProtocol::Upstream(UpstreamProtocol::Openai),
            TransformValueKind::TopKParameter,
        );
        assert_eq!(decision.outcome, TransformOutcomeKind::ControlledLossMinor);
        assert_eq!(decision.action, TransformAction::Drop);
        assert_eq!(decision.reason_code, TransformReasonCode::UnsupportedTopK);
    }

    #[test]
    fn anthropic_sends_portable_media_natively_and_rejects_executable_code() {
        for kind in [
            TransformValueKind::ImageUrl,
            TransformValueKind::ImageData,
            TransformValueKind::FileUrl,
            TransformValueKind::FileData,
        ] {
            let allowed = PolicyEngine::evaluate(
                TransformProtocol::Unified,
                TransformProtocol::Upstream(UpstreamProtocol::Anthropic),
                kind,
            );
            assert_eq!(allowed.outcome, TransformOutcomeKind::Lossless, "{kind:?}");
            assert_eq!(allowed.action, TransformAction::Send, "{kind:?}");
        }

        let executable = PolicyEngine::evaluate(
            TransformProtocol::Unified,
            TransformProtocol::Upstream(UpstreamProtocol::Anthropic),
            TransformValueKind::ExecutableCode,
        );
        assert_eq!(executable.outcome, TransformOutcomeKind::ExplicitReject);
        assert_eq!(executable.action, TransformAction::Reject);

        let rejected = PolicyEngine::evaluate(
            TransformProtocol::Unified,
            TransformProtocol::Upstream(UpstreamProtocol::Openai),
            TransformValueKind::FileUrl,
        );
        assert_eq!(rejected.outcome, TransformOutcomeKind::ExplicitReject);
        assert_eq!(rejected.action, TransformAction::Reject);
    }

    #[test]
    fn openai_response_target_rejects_unencodable_media() {
        for kind in [
            TransformValueKind::AudioData,
            TransformValueKind::FileData,
            TransformValueKind::FileId,
        ] {
            let response_decision = PolicyEngine::evaluate(
                TransformProtocol::Unified,
                TransformProtocol::Downstream(DownstreamProtocol::Openai),
                kind,
            );
            assert_eq!(
                response_decision.outcome,
                TransformOutcomeKind::ExplicitReject
            );
            assert_eq!(response_decision.action, TransformAction::Reject);
            assert_eq!(
                response_decision.reason_code,
                TransformReasonCode::UnsupportedContent
            );

            let request_decision = PolicyEngine::evaluate(
                TransformProtocol::Unified,
                TransformProtocol::Upstream(UpstreamProtocol::Openai),
                kind,
            );
            assert_eq!(request_decision.outcome, TransformOutcomeKind::Lossless);
            assert_eq!(request_decision.action, TransformAction::Send);
        }
    }

    #[test]
    fn responses_request_target_sends_native_inline_media_and_rejects_external_file_io() {
        for kind in [
            TransformValueKind::ImageUrl,
            TransformValueKind::ImageData,
            TransformValueKind::AudioData,
            TransformValueKind::FileData,
            TransformValueKind::FileId,
        ] {
            let decision = PolicyEngine::evaluate(
                TransformProtocol::Unified,
                TransformProtocol::Upstream(UpstreamProtocol::Responses),
                kind,
            );
            assert_eq!(decision.outcome, TransformOutcomeKind::Lossless, "{kind:?}");
            assert_eq!(decision.action, TransformAction::Send, "{kind:?}");
        }

        for kind in [
            TransformValueKind::FileUrl,
            TransformValueKind::ExecutableCode,
        ] {
            let decision = PolicyEngine::evaluate(
                TransformProtocol::Unified,
                TransformProtocol::Upstream(UpstreamProtocol::Responses),
                kind,
            );
            assert_eq!(decision.outcome, TransformOutcomeKind::ExplicitReject);
            assert_eq!(decision.action, TransformAction::Reject);
            assert_eq!(
                decision.reason_code,
                TransformReasonCode::UnsupportedContent
            );
        }
    }
}
