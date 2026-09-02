//! Read-only Transform diagnostic classification contracts.
//!
//! These types classify immutable request and Diagnostic V3 facts without
//! changing their evidence schema or persistence representation.

use serde::{Deserialize, Serialize};
use strum_macros::EnumString;

use crate::request_evidence::{TransformOutcomeKind, TransformSegmentV3};

/// Request- or segment-level outcome exposed by Transform diagnostic read models.
///
/// The declaration order is intentionally not a severity contract. Callers must
/// use [`Self::severity`] or [`Self::is_more_severe_than`] when comparing values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, EnumString)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformDiagnosticOutcome {
    NotRequired,
    Passthrough,
    Lossless,
    ControlledLossMinor,
    ControlledLossMajor,
    ExplicitReject,
    FatalError,
    ObservationDegraded,
    EvidenceIncomplete,
}

impl TransformDiagnosticOutcome {
    /// Stable request-level priority order, most severe first.
    pub const ALL: [Self; 9] = [
        Self::FatalError,
        Self::ExplicitReject,
        Self::ControlledLossMajor,
        Self::EvidenceIncomplete,
        Self::ObservationDegraded,
        Self::ControlledLossMinor,
        Self::Lossless,
        Self::Passthrough,
        Self::NotRequired,
    ];

    pub const ATTENTION: [Self; 6] = [
        Self::FatalError,
        Self::ExplicitReject,
        Self::ControlledLossMajor,
        Self::EvidenceIncomplete,
        Self::ObservationDegraded,
        Self::ControlledLossMinor,
    ];

    pub const NORMAL: [Self; 3] = [Self::Lossless, Self::Passthrough, Self::NotRequired];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotRequired => "NOT_REQUIRED",
            Self::Passthrough => "PASSTHROUGH",
            Self::Lossless => "LOSSLESS",
            Self::ControlledLossMinor => "CONTROLLED_LOSS_MINOR",
            Self::ControlledLossMajor => "CONTROLLED_LOSS_MAJOR",
            Self::ExplicitReject => "EXPLICIT_REJECT",
            Self::FatalError => "FATAL_ERROR",
            Self::ObservationDegraded => "OBSERVATION_DEGRADED",
            Self::EvidenceIncomplete => "EVIDENCE_INCOMPLETE",
        }
    }

    /// Explicit severity used by request classification and SQL parity tests.
    pub const fn severity(self) -> u8 {
        match self {
            Self::NotRequired => 0,
            Self::Passthrough => 1,
            Self::Lossless => 2,
            Self::ControlledLossMinor => 3,
            Self::ObservationDegraded => 4,
            Self::EvidenceIncomplete => 5,
            Self::ControlledLossMajor => 6,
            Self::ExplicitReject => 7,
            Self::FatalError => 8,
        }
    }

    pub const fn is_attention(self) -> bool {
        matches!(
            self,
            Self::ControlledLossMinor
                | Self::ControlledLossMajor
                | Self::ExplicitReject
                | Self::FatalError
                | Self::ObservationDegraded
                | Self::EvidenceIncomplete
        )
    }

    pub const fn is_more_severe_than(self, other: Self) -> bool {
        self.severity() > other.severity()
    }
}

impl From<TransformOutcomeKind> for TransformDiagnosticOutcome {
    fn from(value: TransformOutcomeKind) -> Self {
        match value {
            TransformOutcomeKind::Passthrough => Self::Passthrough,
            TransformOutcomeKind::Lossless => Self::Lossless,
            TransformOutcomeKind::ControlledLossMinor => Self::ControlledLossMinor,
            TransformOutcomeKind::ControlledLossMajor => Self::ControlledLossMajor,
            TransformOutcomeKind::ExplicitReject => Self::ExplicitReject,
            TransformOutcomeKind::FatalError => Self::FatalError,
            TransformOutcomeKind::ObservationDegraded => Self::ObservationDegraded,
        }
    }
}

/// The five persisted outcomes that are legal on an Issue row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, EnumString)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformIssueOutcome {
    ControlledLossMinor,
    ControlledLossMajor,
    ExplicitReject,
    FatalError,
    ObservationDegraded,
}

impl TransformIssueOutcome {
    pub const ALL: [Self; 5] = [
        Self::FatalError,
        Self::ExplicitReject,
        Self::ControlledLossMajor,
        Self::ObservationDegraded,
        Self::ControlledLossMinor,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ControlledLossMinor => "CONTROLLED_LOSS_MINOR",
            Self::ControlledLossMajor => "CONTROLLED_LOSS_MAJOR",
            Self::ExplicitReject => "EXPLICIT_REJECT",
            Self::FatalError => "FATAL_ERROR",
            Self::ObservationDegraded => "OBSERVATION_DEGRADED",
        }
    }
}

impl From<TransformIssueOutcome> for TransformOutcomeKind {
    fn from(value: TransformIssueOutcome) -> Self {
        match value {
            TransformIssueOutcome::ControlledLossMinor => Self::ControlledLossMinor,
            TransformIssueOutcome::ControlledLossMajor => Self::ControlledLossMajor,
            TransformIssueOutcome::ExplicitReject => Self::ExplicitReject,
            TransformIssueOutcome::FatalError => Self::FatalError,
            TransformIssueOutcome::ObservationDegraded => Self::ObservationDegraded,
        }
    }
}

impl TryFrom<TransformOutcomeKind> for TransformIssueOutcome {
    type Error = TransformOutcomeKind;

    fn try_from(value: TransformOutcomeKind) -> Result<Self, Self::Error> {
        match value {
            TransformOutcomeKind::ControlledLossMinor => Ok(Self::ControlledLossMinor),
            TransformOutcomeKind::ControlledLossMajor => Ok(Self::ControlledLossMajor),
            TransformOutcomeKind::ExplicitReject => Ok(Self::ExplicitReject),
            TransformOutcomeKind::FatalError => Ok(Self::FatalError),
            TransformOutcomeKind::ObservationDegraded => Ok(Self::ObservationDegraded),
            TransformOutcomeKind::Passthrough | TransformOutcomeKind::Lossless => Err(value),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, EnumString)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformSegmentStatus {
    NotReached,
    NotRequired,
    Observed,
    EvidenceIncomplete,
}

impl TransformSegmentStatus {
    pub const ALL: [Self; 4] = [
        Self::NotReached,
        Self::NotRequired,
        Self::Observed,
        Self::EvidenceIncomplete,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotReached => "NOT_REACHED",
            Self::NotRequired => "NOT_REQUIRED",
            Self::Observed => "OBSERVED",
            Self::EvidenceIncomplete => "EVIDENCE_INCOMPLETE",
        }
    }
}

/// Validated evidence for one observed segment.
///
/// An Issue without its required summary cannot be represented here. Evidence
/// reconstruction must reject that persisted-data inconsistency before calling
/// the classifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObservedTransformSegment {
    pub highest_outcome: TransformOutcomeKind,
    pub has_issue: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformSegmentClassificationInput {
    pub segment: TransformSegmentV3,
    /// Whether execution reached this logical segment.
    pub reached: bool,
    /// Whether the selected downstream/upstream wire pair requires Transform.
    pub transform_required: bool,
    /// Whether a terminal-at-Transform condition requires an Issue fact.
    pub issue_evidence_required: bool,
    /// Validated summary evidence, if present.
    pub observed: Option<ObservedTransformSegment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformSegmentClassification {
    pub segment: TransformSegmentV3,
    pub status: TransformSegmentStatus,
    /// `None` is reserved for a segment that was not reached.
    pub outcome: Option<TransformDiagnosticOutcome>,
}

pub const fn classify_transform_segment(
    input: TransformSegmentClassificationInput,
) -> TransformSegmentClassification {
    let (status, outcome) = if input.issue_evidence_required
        && !matches!(input.observed, Some(observed) if observed.has_issue)
    {
        (
            TransformSegmentStatus::EvidenceIncomplete,
            Some(TransformDiagnosticOutcome::EvidenceIncomplete),
        )
    } else if let Some(observed) = input.observed {
        (
            TransformSegmentStatus::Observed,
            Some(match observed.highest_outcome {
                TransformOutcomeKind::Passthrough => TransformDiagnosticOutcome::Passthrough,
                TransformOutcomeKind::Lossless => TransformDiagnosticOutcome::Lossless,
                TransformOutcomeKind::ControlledLossMinor => {
                    TransformDiagnosticOutcome::ControlledLossMinor
                }
                TransformOutcomeKind::ControlledLossMajor => {
                    TransformDiagnosticOutcome::ControlledLossMajor
                }
                TransformOutcomeKind::ExplicitReject => TransformDiagnosticOutcome::ExplicitReject,
                TransformOutcomeKind::FatalError => TransformDiagnosticOutcome::FatalError,
                TransformOutcomeKind::ObservationDegraded => {
                    TransformDiagnosticOutcome::ObservationDegraded
                }
            }),
        )
    } else if !input.reached {
        (TransformSegmentStatus::NotReached, None)
    } else if !input.transform_required {
        (
            TransformSegmentStatus::NotRequired,
            Some(TransformDiagnosticOutcome::NotRequired),
        )
    } else {
        (
            TransformSegmentStatus::EvidenceIncomplete,
            Some(TransformDiagnosticOutcome::EvidenceIncomplete),
        )
    };

    TransformSegmentClassification {
        segment: input.segment,
        status,
        outcome,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformRequestClassificationInput {
    pub segments: [TransformSegmentClassification; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformRequestClassification {
    /// `None` means every segment was `NOT_REACHED`.
    pub outcome: Option<TransformDiagnosticOutcome>,
    pub classified_segment_count: u8,
}

pub fn classify_transform_request(
    input: TransformRequestClassificationInput,
) -> TransformRequestClassification {
    let mut request_outcome = None;
    let mut classified_segment_count = 0_u8;
    for segment in input.segments {
        if let Some(outcome) = segment.outcome {
            classified_segment_count = classified_segment_count.saturating_add(1);
            if request_outcome.is_none_or(|current| outcome.is_more_severe_than(current)) {
                request_outcome = Some(outcome);
            }
        }
    }
    TransformRequestClassification {
        outcome: request_outcome,
        classified_segment_count,
    }
}

/// Stable cross-layer fixtures used to keep Rust and SQL classification in parity.
#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    use crate::{
        enums::{ActualResponseMode, DownstreamProtocol, ExecutionStage, UpstreamProtocol},
        request_evidence::{TransformOutcomeKind, TransformSegmentV3},
    };

    use super::{TransformDiagnosticOutcome, TransformSegmentStatus};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TransformParityEvidence {
        pub highest_outcome: Option<TransformOutcomeKind>,
        pub has_issue: bool,
    }

    impl TransformParityEvidence {
        pub const NONE: Self = Self {
            highest_outcome: None,
            has_issue: false,
        };

        pub const fn summary(highest_outcome: TransformOutcomeKind) -> Self {
            Self {
                highest_outcome: Some(highest_outcome),
                has_issue: false,
            }
        }

        pub const fn issue(highest_outcome: TransformOutcomeKind) -> Self {
            Self {
                highest_outcome: Some(highest_outcome),
                has_issue: true,
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TransformClassificationParityFixture {
        pub id: &'static str,
        pub downstream_protocol: DownstreamProtocol,
        pub upstream_protocol: Option<UpstreamProtocol>,
        pub actual_response_mode: ActualResponseMode,
        pub upstream_http_status: Option<i32>,
        pub terminal_stage: ExecutionStage,
        pub request: TransformParityEvidence,
        pub non_stream_response: TransformParityEvidence,
        pub stream_response: TransformParityEvidence,
        pub expected_request_status: TransformSegmentStatus,
        pub expected_response_segment: Option<TransformSegmentV3>,
        pub expected_response_status: TransformSegmentStatus,
        pub expected_request_outcome: Option<TransformDiagnosticOutcome>,
    }

    pub const TRANSFORM_CLASSIFICATION_PARITY_FIXTURES: [TransformClassificationParityFixture; 15] = [
        TransformClassificationParityFixture {
            id: "not_reached_before_upstream",
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: None,
            actual_response_mode: ActualResponseMode::NotFormed,
            upstream_http_status: None,
            terminal_stage: ExecutionStage::Parse,
            request: TransformParityEvidence::NONE,
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::NotReached,
            expected_response_segment: None,
            expected_response_status: TransformSegmentStatus::NotReached,
            expected_request_outcome: None,
        },
        TransformClassificationParityFixture {
            id: "same_wire_non_stream_sparse",
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: Some(UpstreamProtocol::Openai),
            actual_response_mode: ActualResponseMode::NonStreaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
            request: TransformParityEvidence::NONE,
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::NotRequired,
            expected_response_segment: Some(TransformSegmentV3::NonStreamResponse),
            expected_response_status: TransformSegmentStatus::NotRequired,
            expected_request_outcome: Some(TransformDiagnosticOutcome::NotRequired),
        },
        TransformClassificationParityFixture {
            id: "same_wire_stream_sparse",
            downstream_protocol: DownstreamProtocol::Anthropic,
            upstream_protocol: Some(UpstreamProtocol::Anthropic),
            actual_response_mode: ActualResponseMode::Streaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
            request: TransformParityEvidence::NONE,
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::NotRequired,
            expected_response_segment: Some(TransformSegmentV3::StreamResponse),
            expected_response_status: TransformSegmentStatus::NotRequired,
            expected_request_outcome: Some(TransformDiagnosticOutcome::NotRequired),
        },
        TransformClassificationParityFixture {
            id: "cross_wire_non_stream_lossless",
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: Some(UpstreamProtocol::Anthropic),
            actual_response_mode: ActualResponseMode::NonStreaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
            request: TransformParityEvidence::summary(TransformOutcomeKind::Lossless),
            non_stream_response: TransformParityEvidence::summary(TransformOutcomeKind::Lossless),
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: Some(TransformSegmentV3::NonStreamResponse),
            expected_response_status: TransformSegmentStatus::Observed,
            expected_request_outcome: Some(TransformDiagnosticOutcome::Lossless),
        },
        TransformClassificationParityFixture {
            id: "cross_wire_stream_minor",
            downstream_protocol: DownstreamProtocol::Responses,
            upstream_protocol: Some(UpstreamProtocol::Gemini),
            actual_response_mode: ActualResponseMode::Streaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
            request: TransformParityEvidence::summary(TransformOutcomeKind::Lossless),
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::issue(
                TransformOutcomeKind::ControlledLossMinor,
            ),
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: Some(TransformSegmentV3::StreamResponse),
            expected_response_status: TransformSegmentStatus::Observed,
            expected_request_outcome: Some(TransformDiagnosticOutcome::ControlledLossMinor),
        },
        TransformClassificationParityFixture {
            id: "cross_wire_missing_evidence",
            downstream_protocol: DownstreamProtocol::Gemini,
            upstream_protocol: Some(UpstreamProtocol::Openai),
            actual_response_mode: ActualResponseMode::NonStreaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
            request: TransformParityEvidence::NONE,
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::EvidenceIncomplete,
            expected_response_segment: Some(TransformSegmentV3::NonStreamResponse),
            expected_response_status: TransformSegmentStatus::EvidenceIncomplete,
            expected_request_outcome: Some(TransformDiagnosticOutcome::EvidenceIncomplete),
        },
        TransformClassificationParityFixture {
            id: "request_terminal_summary_gap",
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: Some(UpstreamProtocol::Openai),
            actual_response_mode: ActualResponseMode::NotFormed,
            upstream_http_status: None,
            terminal_stage: ExecutionStage::Transform,
            request: TransformParityEvidence::summary(TransformOutcomeKind::Lossless),
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::EvidenceIncomplete,
            expected_response_segment: None,
            expected_response_status: TransformSegmentStatus::NotReached,
            expected_request_outcome: Some(TransformDiagnosticOutcome::EvidenceIncomplete),
        },
        TransformClassificationParityFixture {
            id: "request_terminal_issue_reject",
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: Some(UpstreamProtocol::Anthropic),
            actual_response_mode: ActualResponseMode::NotFormed,
            upstream_http_status: None,
            terminal_stage: ExecutionStage::Transform,
            request: TransformParityEvidence::issue(TransformOutcomeKind::ExplicitReject),
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: None,
            expected_response_status: TransformSegmentStatus::NotReached,
            expected_request_outcome: Some(TransformDiagnosticOutcome::ExplicitReject),
        },
        TransformClassificationParityFixture {
            id: "response_terminal_summary_gap",
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: Some(UpstreamProtocol::Openai),
            actual_response_mode: ActualResponseMode::NonStreaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::Transform,
            request: TransformParityEvidence::summary(TransformOutcomeKind::Lossless),
            non_stream_response: TransformParityEvidence::summary(TransformOutcomeKind::Lossless),
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: Some(TransformSegmentV3::NonStreamResponse),
            expected_response_status: TransformSegmentStatus::EvidenceIncomplete,
            expected_request_outcome: Some(TransformDiagnosticOutcome::EvidenceIncomplete),
        },
        TransformClassificationParityFixture {
            id: "response_terminal_issue_fatal",
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: Some(UpstreamProtocol::Anthropic),
            actual_response_mode: ActualResponseMode::Streaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::Transform,
            request: TransformParityEvidence::summary(TransformOutcomeKind::Lossless),
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::issue(TransformOutcomeKind::FatalError),
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: Some(TransformSegmentV3::StreamResponse),
            expected_response_status: TransformSegmentStatus::Observed,
            expected_request_outcome: Some(TransformDiagnosticOutcome::FatalError),
        },
        TransformClassificationParityFixture {
            id: "non_success_response_not_reached",
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: Some(UpstreamProtocol::Anthropic),
            actual_response_mode: ActualResponseMode::NonStreaming,
            upstream_http_status: Some(503),
            terminal_stage: ExecutionStage::UpstreamResponse,
            request: TransformParityEvidence::summary(TransformOutcomeKind::Lossless),
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: Some(TransformSegmentV3::NonStreamResponse),
            expected_response_status: TransformSegmentStatus::NotReached,
            expected_request_outcome: Some(TransformDiagnosticOutcome::Lossless),
        },
        TransformClassificationParityFixture {
            id: "not_formed_inferred_stream",
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: Some(UpstreamProtocol::Anthropic),
            actual_response_mode: ActualResponseMode::NotFormed,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
            request: TransformParityEvidence::summary(TransformOutcomeKind::Lossless),
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::issue(
                TransformOutcomeKind::ObservationDegraded,
            ),
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: Some(TransformSegmentV3::StreamResponse),
            expected_response_status: TransformSegmentStatus::Observed,
            expected_request_outcome: Some(TransformDiagnosticOutcome::ObservationDegraded),
        },
        TransformClassificationParityFixture {
            id: "mixed_major_over_incomplete",
            downstream_protocol: DownstreamProtocol::Gemini,
            upstream_protocol: Some(UpstreamProtocol::Responses),
            actual_response_mode: ActualResponseMode::NonStreaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
            request: TransformParityEvidence::issue(TransformOutcomeKind::ControlledLossMajor),
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: Some(TransformSegmentV3::NonStreamResponse),
            expected_response_status: TransformSegmentStatus::EvidenceIncomplete,
            expected_request_outcome: Some(TransformDiagnosticOutcome::ControlledLossMajor),
        },
        TransformClassificationParityFixture {
            id: "mixed_incomplete_over_minor",
            downstream_protocol: DownstreamProtocol::Anthropic,
            upstream_protocol: Some(UpstreamProtocol::Gemini),
            actual_response_mode: ActualResponseMode::Streaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
            request: TransformParityEvidence::issue(TransformOutcomeKind::ControlledLossMinor),
            non_stream_response: TransformParityEvidence::NONE,
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: Some(TransformSegmentV3::StreamResponse),
            expected_response_status: TransformSegmentStatus::EvidenceIncomplete,
            expected_request_outcome: Some(TransformDiagnosticOutcome::EvidenceIncomplete),
        },
        TransformClassificationParityFixture {
            id: "cross_wire_passthrough",
            downstream_protocol: DownstreamProtocol::Gemini,
            upstream_protocol: Some(UpstreamProtocol::Openai),
            actual_response_mode: ActualResponseMode::NonStreaming,
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
            request: TransformParityEvidence::summary(TransformOutcomeKind::Passthrough),
            non_stream_response: TransformParityEvidence::summary(
                TransformOutcomeKind::Passthrough,
            ),
            stream_response: TransformParityEvidence::NONE,
            expected_request_status: TransformSegmentStatus::Observed,
            expected_response_segment: Some(TransformSegmentV3::NonStreamResponse),
            expected_response_status: TransformSegmentStatus::Observed,
            expected_request_outcome: Some(TransformDiagnosticOutcome::Passthrough),
        },
    ];
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    const fn no_evidence(
        segment: TransformSegmentV3,
        reached: bool,
        transform_required: bool,
    ) -> TransformSegmentClassificationInput {
        TransformSegmentClassificationInput {
            segment,
            reached,
            transform_required,
            issue_evidence_required: false,
            observed: None,
        }
    }

    fn observed(
        segment: TransformSegmentV3,
        highest_outcome: TransformOutcomeKind,
        has_issue: bool,
    ) -> TransformSegmentClassificationInput {
        TransformSegmentClassificationInput {
            segment,
            reached: true,
            transform_required: true,
            issue_evidence_required: false,
            observed: Some(ObservedTransformSegment {
                highest_outcome,
                has_issue,
            }),
        }
    }

    #[test]
    fn transform_diagnostics_closed_enums_are_exhaustive_and_strict() {
        assert_eq!(TransformDiagnosticOutcome::ALL.len(), 9);
        assert_eq!(TransformDiagnosticOutcome::ATTENTION.len(), 6);
        assert_eq!(TransformDiagnosticOutcome::NORMAL.len(), 3);
        assert!(
            TransformDiagnosticOutcome::ALL
                .iter()
                .all(|outcome| outcome.is_attention()
                    == TransformDiagnosticOutcome::ATTENTION.contains(outcome))
        );
        assert!(
            TransformDiagnosticOutcome::NORMAL
                .iter()
                .all(|outcome| !outcome.is_attention())
        );
        assert_eq!(TransformSegmentStatus::ALL.len(), 4);
        assert_eq!(TransformSegmentV3::ALL.len(), 3);
        assert_eq!(TransformIssueOutcome::ALL.len(), 5);

        for outcome in TransformDiagnosticOutcome::ALL {
            let json = serde_json::to_string(&outcome).expect("read outcome should serialize");
            assert_eq!(json, format!("\"{}\"", outcome.as_str()));
            assert_eq!(
                serde_json::from_str::<TransformDiagnosticOutcome>(&json)
                    .expect("serialized read outcome should parse"),
                outcome
            );
            assert_eq!(
                TransformDiagnosticOutcome::from_str(outcome.as_str())
                    .expect("canonical read outcome should parse"),
                outcome
            );
        }
        for status in TransformSegmentStatus::ALL {
            assert_eq!(
                serde_json::to_string(&status).expect("status should serialize"),
                format!("\"{}\"", status.as_str())
            );
        }
        for invalid in ["lossless", "Lossless", "UNKNOWN", "NOT_REACHED"] {
            assert!(TransformDiagnosticOutcome::from_str(invalid).is_err());
        }
        for invalid_issue in ["PASSTHROUGH", "LOSSLESS", "EVIDENCE_INCOMPLETE"] {
            assert!(TransformIssueOutcome::from_str(invalid_issue).is_err());
        }
    }

    #[test]
    fn transform_diagnostics_priority_is_explicit_and_matches_the_frozen_order() {
        for pair in TransformDiagnosticOutcome::ALL.windows(2) {
            assert!(pair[0].is_more_severe_than(pair[1]));
        }
        let persisted_read_priority =
            TransformOutcomeKind::SUMMARY_PRIORITY.map(TransformDiagnosticOutcome::from);
        assert_eq!(
            persisted_read_priority,
            [
                TransformDiagnosticOutcome::FatalError,
                TransformDiagnosticOutcome::ExplicitReject,
                TransformDiagnosticOutcome::ControlledLossMajor,
                TransformDiagnosticOutcome::ObservationDegraded,
                TransformDiagnosticOutcome::ControlledLossMinor,
                TransformDiagnosticOutcome::Lossless,
                TransformDiagnosticOutcome::Passthrough,
            ]
        );
        assert!(
            TransformDiagnosticOutcome::EvidenceIncomplete
                .is_more_severe_than(TransformDiagnosticOutcome::ObservationDegraded)
        );
        assert!(
            TransformDiagnosticOutcome::EvidenceIncomplete
                .is_more_severe_than(TransformDiagnosticOutcome::ControlledLossMinor)
        );
        assert!(
            TransformDiagnosticOutcome::ControlledLossMajor
                .is_more_severe_than(TransformDiagnosticOutcome::EvidenceIncomplete)
        );
    }

    #[test]
    fn transform_diagnostics_segment_truth_table_distinguishes_sparse_and_missing_evidence() {
        for segment in TransformSegmentV3::ALL {
            assert_eq!(
                classify_transform_segment(no_evidence(segment, false, true)),
                TransformSegmentClassification {
                    segment,
                    status: TransformSegmentStatus::NotReached,
                    outcome: None,
                }
            );
            assert_eq!(
                classify_transform_segment(no_evidence(segment, true, false)),
                TransformSegmentClassification {
                    segment,
                    status: TransformSegmentStatus::NotRequired,
                    outcome: Some(TransformDiagnosticOutcome::NotRequired),
                }
            );
            assert_eq!(
                classify_transform_segment(no_evidence(segment, true, true)),
                TransformSegmentClassification {
                    segment,
                    status: TransformSegmentStatus::EvidenceIncomplete,
                    outcome: Some(TransformDiagnosticOutcome::EvidenceIncomplete),
                }
            );

            for persisted in [
                TransformOutcomeKind::Passthrough,
                TransformOutcomeKind::Lossless,
                TransformOutcomeKind::ControlledLossMinor,
                TransformOutcomeKind::ControlledLossMajor,
                TransformOutcomeKind::ExplicitReject,
                TransformOutcomeKind::FatalError,
                TransformOutcomeKind::ObservationDegraded,
            ] {
                let classified = classify_transform_segment(observed(segment, persisted, false));
                assert_eq!(classified.status, TransformSegmentStatus::Observed);
                assert_eq!(classified.outcome, Some(persisted.into()));
            }
        }
    }

    #[test]
    fn transform_terminal_requires_issue_evidence_even_when_a_summary_exists() {
        let mut summary_only = observed(
            TransformSegmentV3::Request,
            TransformOutcomeKind::Lossless,
            false,
        );
        summary_only.issue_evidence_required = true;
        assert_eq!(
            classify_transform_segment(summary_only),
            TransformSegmentClassification {
                segment: TransformSegmentV3::Request,
                status: TransformSegmentStatus::EvidenceIncomplete,
                outcome: Some(TransformDiagnosticOutcome::EvidenceIncomplete),
            }
        );

        let mut with_issue = observed(
            TransformSegmentV3::Request,
            TransformOutcomeKind::ExplicitReject,
            true,
        );
        with_issue.issue_evidence_required = true;
        assert_eq!(
            classify_transform_segment(with_issue).outcome,
            Some(TransformDiagnosticOutcome::ExplicitReject)
        );
    }

    #[test]
    fn transform_request_classifier_uses_frozen_priority_and_ignores_not_reached_segments() {
        let request = classify_transform_segment(observed(
            TransformSegmentV3::Request,
            TransformOutcomeKind::ControlledLossMinor,
            true,
        ));
        let response = classify_transform_segment(observed(
            TransformSegmentV3::NonStreamResponse,
            TransformOutcomeKind::ObservationDegraded,
            true,
        ));
        let missing =
            classify_transform_segment(no_evidence(TransformSegmentV3::StreamResponse, true, true));
        assert_eq!(
            classify_transform_request(TransformRequestClassificationInput {
                segments: [request, response, missing],
            }),
            TransformRequestClassification {
                outcome: Some(TransformDiagnosticOutcome::EvidenceIncomplete),
                classified_segment_count: 3,
            }
        );

        let all_not_reached = TransformRequestClassificationInput {
            segments: TransformSegmentV3::ALL
                .map(|segment| classify_transform_segment(no_evidence(segment, false, true))),
        };
        assert_eq!(
            classify_transform_request(all_not_reached),
            TransformRequestClassification {
                outcome: None,
                classified_segment_count: 0,
            }
        );
    }

    #[test]
    fn persisted_transform_enum_serialization_is_unchanged_and_deserialization_is_strict() {
        let outcomes = [
            (TransformOutcomeKind::Passthrough, "PASSTHROUGH"),
            (TransformOutcomeKind::Lossless, "LOSSLESS"),
            (
                TransformOutcomeKind::ControlledLossMinor,
                "CONTROLLED_LOSS_MINOR",
            ),
            (
                TransformOutcomeKind::ControlledLossMajor,
                "CONTROLLED_LOSS_MAJOR",
            ),
            (TransformOutcomeKind::ExplicitReject, "EXPLICIT_REJECT"),
            (TransformOutcomeKind::FatalError, "FATAL_ERROR"),
            (
                TransformOutcomeKind::ObservationDegraded,
                "OBSERVATION_DEGRADED",
            ),
        ];
        for (outcome, canonical) in outcomes {
            let json = format!("\"{canonical}\"");
            assert_eq!(
                serde_json::to_string(&outcome).expect("persisted outcome should serialize"),
                json
            );
            assert_eq!(
                serde_json::from_str::<TransformOutcomeKind>(&json)
                    .expect("canonical persisted outcome should parse"),
                outcome
            );
        }

        for segment in TransformSegmentV3::ALL {
            let json = format!("\"{}\"", segment.as_str());
            assert_eq!(
                serde_json::to_string(&segment).expect("segment should serialize"),
                json
            );
            assert_eq!(
                serde_json::from_str::<TransformSegmentV3>(&json)
                    .expect("canonical segment should parse"),
                segment
            );
            assert_eq!(
                TransformSegmentV3::from_str(segment.as_str())
                    .expect("canonical segment string should parse"),
                segment
            );
        }

        assert!(serde_json::from_str::<TransformOutcomeKind>("\"lossless\"").is_err());
        assert!(serde_json::from_str::<TransformSegmentV3>("\"request\"").is_err());
    }
}
