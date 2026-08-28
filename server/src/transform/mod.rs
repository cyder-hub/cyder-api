use {
    cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol},
    cyder_domain::request_evidence::{
        TransformAction, TransformFailureOrigin, TransformOutcomeKind, TransformPhase,
        TransformReasonCode, TransformSemanticUnit,
    },
};

pub(crate) mod adapter;
pub(crate) mod audit;
pub(crate) mod capability;
pub(crate) mod diagnostics;
pub(crate) mod facade;
pub(crate) mod media;
pub(crate) mod policy;
pub(crate) mod providers;
pub mod quality;
pub(crate) mod request;
mod request_conflict;
pub(crate) mod response;
pub(crate) mod stream;
mod stream_audit;
pub(crate) mod structured;
pub mod unified;
mod wire;
use capability::TransformValueKind;
pub(crate) use diagnostics::TransformDiagnosticCollector;
pub(in crate::transform) use diagnostics::record_stream_diagnostic;
pub use diagnostics::{
    TransformDiagnosticFact, TransformFailure, TransformOutcomeSummary, TransformResult,
    TransformSafeSummary, TransformSeverity, TransformSuccess,
};
use diagnostics::{TransformDiagnosticFact as DiagnosticFact, record_captured_transform_fact};
pub(crate) use diagnostics::{merge_transform_summaries, transform_failure};
pub use facade::{
    ResponseApplicationOutcome, ResponseTransformValue, finalize_request_data,
    transform_request_data, transform_result, transform_result_with_usage,
};
pub(crate) use facade::{
    validate_final_generation_request, validate_final_generation_request_for_downstream,
};
use policy::PolicyEngine;
pub(crate) use stream::AnthropicActiveBlockKind;
pub use stream::{
    AnthropicActiveBlockState, AnthropicSessionState, GeminiSessionState, ResponsesSessionState,
    SessionContext, StreamBatchTransformOutput, StreamFrameDisposition, StreamTransformOutput,
    StreamTransformer,
};
pub(crate) use stream::{
    FatalStreamEncodeError, FatalStreamErrorFact, SourceStreamTermination,
    encode_fatal_stream_error,
};
pub(crate) use wire::protocols_share_wire_format;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TransformProtocol {
    Unified,
    Downstream(DownstreamProtocol),
    Upstream(UpstreamProtocol),
}

pub(crate) fn apply_transform_policy(
    source: TransformProtocol,
    target: TransformProtocol,
    kind: TransformValueKind,
    _context: &'static str,
) -> bool {
    let decision = PolicyEngine::evaluate(source, target, kind);
    if decision.outcome != TransformOutcomeKind::Lossless {
        let stream_semantic = matches!(
            kind,
            TransformValueKind::ImageDelta
                | TransformValueKind::ToolCallDelta
                | TransformValueKind::ReasoningDelta
                | TransformValueKind::BlobDelta
                | TransformValueKind::StreamError
        );
        let phase = if stream_semantic {
            if matches!(target, TransformProtocol::Unified) {
                TransformPhase::StreamDecode
            } else {
                TransformPhase::StreamEncode
            }
        } else {
            match (source, target) {
                (TransformProtocol::Downstream(_), TransformProtocol::Unified) => {
                    TransformPhase::RequestDecode
                }
                (TransformProtocol::Unified, TransformProtocol::Upstream(_)) => {
                    TransformPhase::RequestEncode
                }
                (TransformProtocol::Upstream(_), TransformProtocol::Unified) => {
                    TransformPhase::ResponseDecode
                }
                (TransformProtocol::Unified, TransformProtocol::Downstream(_)) => {
                    TransformPhase::ResponseEncode
                }
                _ => TransformPhase::ResponseEncode,
            }
        };
        record_captured_transform_fact(DiagnosticFact::from_policy(phase, kind.into(), decision));
    }

    matches!(decision.action, TransformAction::Send)
}
