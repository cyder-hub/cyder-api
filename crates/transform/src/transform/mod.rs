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
pub(crate) mod channel_events;
pub(crate) mod channel_usage;
mod chat_reasoning;
pub(crate) mod clinepass_response;
#[cfg(test)]
mod contract_fixtures;
pub(crate) mod diagnostics;
pub(crate) mod facade;
pub(crate) mod input_images;
pub(crate) mod media;
pub(crate) mod policy;
pub(crate) mod providers;
pub(crate) mod public_identity;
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
    TransformSafeSummary, TransformSuccess,
};
use diagnostics::{TransformDiagnosticFact as DiagnosticFact, record_captured_transform_fact};
pub use facade::{transform_request_data, transform_result};
use policy::PolicyEngine;
pub(crate) use stream::AnthropicActiveBlockKind;
pub use stream::{AnthropicActiveBlockState, AnthropicSessionState, StreamTransformer};
pub use wire::protocols_share_wire_format;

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
