use cyder_domain::request_evidence::{
    DiagnosticDetailV5, DiagnosticEventKindV5, DiagnosticScopeV5, MAX_DIAGNOSTIC_EVENTS_V5,
    TransformOutcomeKind, TransformSegmentV3,
};
use cyder_domain::transform_diagnostics::{
    ObservedTransformSegment, TransformSegmentClassification, TransformSegmentClassificationInput,
    TransformSegmentStatus, classify_transform_segment,
};
#[cfg(test)]
use cyder_domain::transform_diagnostics::{
    TransformRequestClassification, TransformRequestClassificationInput,
    classify_transform_request as classify_request_outcome,
};
use serde::{Serialize, Serializer};

use {
    cyder_database::request_diagnostic::{
        ReconstructedRequestDiagnosticEvent, RequestDiagnosticRecordContext,
        RequestDiagnosticTimeline,
    },
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, UpstreamProtocol,
    },
    cyder_transform::protocols_share_wire_format,
};

use super::RequestRecordReadError;

pub(crate) const DIAGNOSTICS_API_SCHEMA_VERSION_V4: u16 = 4;

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestDiagnosticTimelineView {
    diagnostics_schema_version: u16,
    request_id: String,
    event_count: u16,
    has_truncation: bool,
    transform_context: TransformContextResponse,
    events: Vec<RequestDiagnosticEventResponse>,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum TransformSegmentStatusResponse {
    NotReached,
    NotRequired,
    Observed,
    EvidenceIncomplete,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestTransformSegmentContextResponse {
    pub(crate) segment: TransformSegmentV3,
    pub(crate) status: TransformSegmentStatusResponse,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct ResponseTransformSegmentContextResponse {
    pub(crate) segment: Option<TransformSegmentV3>,
    pub(crate) status: TransformSegmentStatusResponse,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct TransformContextResponse {
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) upstream_protocol: Option<UpstreamProtocol>,
    pub(crate) request_segment: RequestTransformSegmentContextResponse,
    pub(crate) response_segment: ResponseTransformSegmentContextResponse,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TransformSegmentEvidence {
    pub(crate) highest_outcome: Option<TransformOutcomeKind>,
    pub(crate) has_issue: bool,
}

impl TransformSegmentEvidence {
    const fn has_event(self) -> bool {
        self.highest_outcome.is_some() || self.has_issue
    }

    const fn observed(self) -> Option<ObservedTransformSegment> {
        match self.highest_outcome {
            Some(highest_outcome) => Some(ObservedTransformSegment {
                highest_outcome,
                has_issue: self.has_issue,
            }),
            None => None,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TransformEventPresence {
    pub(crate) request: TransformSegmentEvidence,
    pub(crate) non_stream_response: TransformSegmentEvidence,
    pub(crate) stream_response: TransformSegmentEvidence,
}

impl TransformEventPresence {
    pub(crate) fn try_from_events(
        events: &[ReconstructedRequestDiagnosticEvent],
    ) -> Result<Self, RequestRecordReadError> {
        let mut presence = Self::default();
        for event in events {
            let (segment, summary_outcome, is_issue) = match &event.detail {
                DiagnosticDetailV5::TransformSegmentSummarized(detail) => {
                    (detail.segment, Some(detail.highest_outcome), false)
                }
                DiagnosticDetailV5::TransformIssueGrouped(detail) => (detail.segment, None, true),
                _ => continue,
            };
            let evidence = match segment {
                TransformSegmentV3::Request => &mut presence.request,
                TransformSegmentV3::NonStreamResponse => &mut presence.non_stream_response,
                TransformSegmentV3::StreamResponse => &mut presence.stream_response,
            };
            evidence.has_issue |= is_issue;
            if let Some(highest_outcome) = summary_outcome {
                evidence.highest_outcome = Some(highest_outcome);
            }
        }
        if (presence.request.has_issue && presence.request.highest_outcome.is_none())
            || (presence.non_stream_response.has_issue
                && presence.non_stream_response.highest_outcome.is_none())
            || (presence.stream_response.has_issue
                && presence.stream_response.highest_outcome.is_none())
        {
            return Err(inconsistent_diagnostics());
        }
        Ok(presence)
    }
}

impl TransformContextResponse {
    pub(crate) fn try_new(
        record: &RequestDiagnosticRecordContext,
        events: &[ReconstructedRequestDiagnosticEvent],
    ) -> Result<Self, RequestRecordReadError> {
        let presence = TransformEventPresence::try_from_events(events)?;
        let request_status = request_transform_status(record, presence.request);
        let response_segment = response_transform_context(record, presence)?;
        Ok(Self {
            downstream_protocol: record.downstream_protocol,
            upstream_protocol: record.upstream_protocol,
            request_segment: RequestTransformSegmentContextResponse {
                segment: TransformSegmentV3::Request,
                status: request_status,
            },
            response_segment,
        })
    }
}

pub(crate) fn response_transform_context(
    record: &RequestDiagnosticRecordContext,
    presence: TransformEventPresence,
) -> Result<ResponseTransformSegmentContextResponse, RequestRecordReadError> {
    let Some((segment, evidence)) = select_response_transform_evidence(record, presence)? else {
        return Ok(ResponseTransformSegmentContextResponse {
            segment: None,
            status: TransformSegmentStatusResponse::NotReached,
        });
    };
    Ok(ResponseTransformSegmentContextResponse {
        segment: Some(segment),
        status: transform_status_response(
            response_transform_classification(record, segment, evidence).status,
        ),
    })
}

fn select_response_transform_evidence(
    record: &RequestDiagnosticRecordContext,
    presence: TransformEventPresence,
) -> Result<Option<(TransformSegmentV3, TransformSegmentEvidence)>, RequestRecordReadError> {
    let selected = match record.actual_response_mode {
        ActualResponseMode::NonStreaming => {
            if presence.stream_response.has_event() {
                return Err(inconsistent_diagnostics());
            }
            Some((
                TransformSegmentV3::NonStreamResponse,
                presence.non_stream_response,
            ))
        }
        ActualResponseMode::Streaming => {
            if presence.non_stream_response.has_event() {
                return Err(inconsistent_diagnostics());
            }
            Some((TransformSegmentV3::StreamResponse, presence.stream_response))
        }
        ActualResponseMode::NotFormed => match (
            presence.non_stream_response.has_event(),
            presence.stream_response.has_event(),
        ) {
            (false, false) => None,
            (true, false) => Some((
                TransformSegmentV3::NonStreamResponse,
                presence.non_stream_response,
            )),
            (false, true) => Some((TransformSegmentV3::StreamResponse, presence.stream_response)),
            (true, true) => return Err(inconsistent_diagnostics()),
        },
    };
    Ok(selected)
}

pub(crate) fn request_transform_status(
    record: &RequestDiagnosticRecordContext,
    evidence: TransformSegmentEvidence,
) -> TransformSegmentStatusResponse {
    transform_status_response(request_transform_classification(record, evidence).status)
}

pub(crate) fn request_transform_classification(
    record: &RequestDiagnosticRecordContext,
    evidence: TransformSegmentEvidence,
) -> TransformSegmentClassification {
    let request_not_reached = record.upstream_protocol.is_none()
        || matches!(
            record.terminal_stage,
            ExecutionStage::Receive
                | ExecutionStage::Authentication
                | ExecutionStage::Parse
                | ExecutionStage::Capability
        );
    let same_wire = record.upstream_protocol.is_some_and(|upstream_protocol| {
        protocols_share_wire_format(record.downstream_protocol, upstream_protocol)
    });
    classify_transform_segment(TransformSegmentClassificationInput {
        segment: TransformSegmentV3::Request,
        reached: !request_not_reached,
        transform_required: !same_wire,
        issue_evidence_required: record.terminal_stage == ExecutionStage::Transform
            && record.upstream_http_status.is_none(),
        observed: evidence.observed(),
    })
}

#[cfg(test)]
pub(crate) fn response_transform_status(
    record: &RequestDiagnosticRecordContext,
    evidence: TransformSegmentEvidence,
) -> TransformSegmentStatusResponse {
    let segment = match record.actual_response_mode {
        ActualResponseMode::Streaming => TransformSegmentV3::StreamResponse,
        ActualResponseMode::NotFormed | ActualResponseMode::NonStreaming => {
            TransformSegmentV3::NonStreamResponse
        }
    };
    transform_status_response(response_transform_classification(record, segment, evidence).status)
}

pub(crate) fn response_transform_classification(
    record: &RequestDiagnosticRecordContext,
    segment: TransformSegmentV3,
    evidence: TransformSegmentEvidence,
) -> TransformSegmentClassification {
    let response_transform_terminal = record.terminal_stage == ExecutionStage::Transform
        && record
            .upstream_http_status
            .is_some_and(|status| (200..300).contains(&status));
    let response_not_reached = record.terminal_stage == ExecutionStage::Connect
        || !record
            .upstream_http_status
            .is_some_and(|status| (200..300).contains(&status));
    let same_wire = record.upstream_protocol.is_some_and(|upstream_protocol| {
        protocols_share_wire_format(record.downstream_protocol, upstream_protocol)
    });
    classify_transform_segment(TransformSegmentClassificationInput {
        segment,
        reached: !response_not_reached,
        transform_required: !same_wire,
        issue_evidence_required: response_transform_terminal,
        observed: evidence.observed(),
    })
}

#[cfg(test)]
pub(crate) fn transform_request_classification(
    record: &RequestDiagnosticRecordContext,
    presence: TransformEventPresence,
) -> Result<TransformRequestClassification, RequestRecordReadError> {
    let request = request_transform_classification(record, presence.request);
    let not_reached = |segment| {
        classify_transform_segment(TransformSegmentClassificationInput {
            segment,
            reached: false,
            transform_required: false,
            issue_evidence_required: false,
            observed: None,
        })
    };
    let mut non_stream_response = not_reached(TransformSegmentV3::NonStreamResponse);
    let mut stream_response = not_reached(TransformSegmentV3::StreamResponse);
    if let Some((segment, evidence)) = select_response_transform_evidence(record, presence)? {
        let classified = response_transform_classification(record, segment, evidence);
        match segment {
            TransformSegmentV3::Request => {
                unreachable!("response selector returned request segment")
            }
            TransformSegmentV3::NonStreamResponse => non_stream_response = classified,
            TransformSegmentV3::StreamResponse => stream_response = classified,
        }
    }
    Ok(classify_request_outcome(
        TransformRequestClassificationInput {
            segments: [request, non_stream_response, stream_response],
        },
    ))
}

const fn transform_status_response(
    status: TransformSegmentStatus,
) -> TransformSegmentStatusResponse {
    match status {
        TransformSegmentStatus::NotReached => TransformSegmentStatusResponse::NotReached,
        TransformSegmentStatus::NotRequired => TransformSegmentStatusResponse::NotRequired,
        TransformSegmentStatus::Observed => TransformSegmentStatusResponse::Observed,
        TransformSegmentStatus::EvidenceIncomplete => {
            TransformSegmentStatusResponse::EvidenceIncomplete
        }
    }
}

fn inconsistent_diagnostics() -> RequestRecordReadError {
    RequestRecordReadError::InvalidPersistedData(Some(
        "Request diagnostics are inconsistent".to_string(),
    ))
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestDiagnosticEventResponse {
    sequence: u16,
    scope: DiagnosticScopeV5,
    stage: ExecutionStage,
    kind: DiagnosticEventKindV5,
    event_schema_version: u16,
    occurred_after_ms: i64,
    summary: String,
    summary_truncated: bool,
    summary_original_bytes: u64,
    detail: RequestDiagnosticDetailResponse,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RequestDiagnosticDetailResponse(pub(crate) DiagnosticDetailV5);

#[derive(Serialize)]
struct EmptyDiagnosticDetailResponse {}

#[derive(Serialize)]
struct UsageObservationDegradedDetailResponse {
    reason: cyder_domain::usage::UsageIssueReason,
    affected_fields: Vec<&'static str>,
}

#[derive(Serialize)]
struct PatchEvaluatedDetailResponse<'a> {
    provider_id: i64,
    request_contract: cyder_domain::channel::ApiRequestContractId,
    applicability: cyder_domain::request_patch::RequestPatchApplicability,
    model_id: Option<i64>,
    suffix: Option<&'a str>,
    suffix_truncated: Option<bool>,
    suffix_original_bytes: Option<usize>,
    executable: bool,
    relevant_layer_count: u32,
    applied_count: u32,
    overridden_count: u32,
    conflict_count: u32,
    failure: Option<cyder_domain::request_evidence::PatchEvaluationFailureKindV2>,
}

#[derive(Serialize)]
struct PatchRuleAppliedDetailResponse<'a> {
    variant_id: i64,
    version_id: i64,
    rule_ordinal: u16,
    origin: cyder_domain::request_evidence::PatchVariantOriginV2,
    placement: cyder_domain::enums::RequestPatchPlacement,
    target: &'a str,
    target_truncated: bool,
    target_original_bytes: usize,
    action: cyder_domain::enums::RequestPatchOperation,
    application_order: u32,
}

#[derive(Serialize)]
struct PatchRuleOverriddenDetailResponse<'a> {
    variant_id: i64,
    version_id: i64,
    rule_ordinal: u16,
    origin: cyder_domain::request_evidence::PatchVariantOriginV2,
    placement: cyder_domain::enums::RequestPatchPlacement,
    target: &'a str,
    target_truncated: bool,
    target_original_bytes: usize,
    action: cyder_domain::enums::RequestPatchOperation,
    effective_variant_id: i64,
    effective_version_id: i64,
    effective_rule_ordinal: u16,
}

#[derive(Serialize)]
struct PatchConflictDetailResponse<'a> {
    lower_variant_id: i64,
    lower_version_id: i64,
    lower_rule_ordinal: u16,
    lower_origin: cyder_domain::request_evidence::PatchVariantOriginV2,
    higher_variant_id: i64,
    higher_version_id: i64,
    higher_rule_ordinal: u16,
    higher_origin: cyder_domain::request_evidence::PatchVariantOriginV2,
    placement: cyder_domain::enums::RequestPatchPlacement,
    lower_target: &'a str,
    lower_target_truncated: bool,
    lower_target_original_bytes: usize,
    higher_target: &'a str,
    higher_target_truncated: bool,
    higher_target_original_bytes: usize,
    target_relation: cyder_domain::request_evidence::PatchTargetRelationV1,
}

impl Serialize for RequestDiagnosticDetailResponse {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match &self.0 {
            DiagnosticDetailV5::ChannelApiSelected(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::ChannelApiPlanningFailed(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::AclAllowed(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::AclDenied(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::GovernanceAdmitted => {
                EmptyDiagnosticDetailResponse {}.serialize(serializer)
            }
            DiagnosticDetailV5::GovernanceRejected(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::GovernanceFailed(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::ProviderKeySelected(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::ProviderKeySelectionFailed(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::PatchEvaluated(detail) => PatchEvaluatedDetailResponse {
                provider_id: detail.provider_id,
                request_contract: detail.request_contract,
                applicability: detail.applicability,
                model_id: detail.model_id,
                suffix: detail.suffix.as_ref().map(|suffix| suffix.value()),
                suffix_truncated: detail.suffix.as_ref().map(|suffix| suffix.truncated()),
                suffix_original_bytes: detail.suffix.as_ref().map(|suffix| suffix.original_bytes()),
                executable: detail.executable,
                relevant_layer_count: detail.relevant_layer_count,
                applied_count: detail.applied_count,
                overridden_count: detail.overridden_count,
                conflict_count: detail.conflict_count,
                failure: detail.failure,
            }
            .serialize(serializer),
            DiagnosticDetailV5::PatchLayer(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::PatchRuleApplied(detail) => PatchRuleAppliedDetailResponse {
                variant_id: detail.variant_id,
                version_id: detail.version_id,
                rule_ordinal: detail.rule_ordinal,
                origin: detail.origin,
                placement: detail.placement,
                target: detail.target.value(),
                target_truncated: detail.target.truncated(),
                target_original_bytes: detail.target.original_bytes(),
                action: detail.action,
                application_order: detail.application_order,
            }
            .serialize(serializer),
            DiagnosticDetailV5::PatchRuleOverridden(detail) => PatchRuleOverriddenDetailResponse {
                variant_id: detail.variant_id,
                version_id: detail.version_id,
                rule_ordinal: detail.rule_ordinal,
                origin: detail.origin,
                placement: detail.placement,
                target: detail.target.value(),
                target_truncated: detail.target.truncated(),
                target_original_bytes: detail.target.original_bytes(),
                action: detail.action,
                effective_variant_id: detail.effective_variant_id,
                effective_version_id: detail.effective_version_id,
                effective_rule_ordinal: detail.effective_rule_ordinal,
            }
            .serialize(serializer),
            DiagnosticDetailV5::PatchConflict(detail) => PatchConflictDetailResponse {
                lower_variant_id: detail.lower_variant_id,
                lower_version_id: detail.lower_version_id,
                lower_rule_ordinal: detail.lower_rule_ordinal,
                lower_origin: detail.lower_origin,
                higher_variant_id: detail.higher_variant_id,
                higher_version_id: detail.higher_version_id,
                higher_rule_ordinal: detail.higher_rule_ordinal,
                higher_origin: detail.higher_origin,
                placement: detail.placement,
                lower_target: detail.lower_target.value(),
                lower_target_truncated: detail.lower_target.truncated(),
                lower_target_original_bytes: detail.lower_target.original_bytes(),
                higher_target: detail.higher_target.value(),
                higher_target_truncated: detail.higher_target.truncated(),
                higher_target_original_bytes: detail.higher_target.original_bytes(),
                target_relation: detail.target_relation,
            }
            .serialize(serializer),
            DiagnosticDetailV5::TransformSegmentSummarized(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::TransformIssueGrouped(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::UsageObservationDegraded(detail) => {
                UsageObservationDegradedDetailResponse {
                    reason: detail.reason,
                    affected_fields: detail
                        .affected_fields
                        .fields()
                        .map(|field| field.as_str())
                        .collect(),
                }
                .serialize(serializer)
            }
            DiagnosticDetailV5::BillingDecision(detail) => detail.serialize(serializer),
            DiagnosticDetailV5::CollectionTruncated(detail) => detail.serialize(serializer),
        }
    }
}

impl TryFrom<RequestDiagnosticTimeline> for RequestDiagnosticTimelineView {
    type Error = RequestRecordReadError;

    fn try_from(timeline: RequestDiagnosticTimeline) -> Result<Self, Self::Error> {
        if timeline.events.len() > MAX_DIAGNOSTIC_EVENTS_V5 {
            return Err(RequestRecordReadError::InvalidPersistedData(Some(
                "Request diagnostics exceed the public event limit".to_string(),
            )));
        }
        let event_count = u16::try_from(timeline.events.len()).map_err(|_| {
            RequestRecordReadError::InvalidPersistedData(Some(
                "Request diagnostics exceed the public event limit".to_string(),
            ))
        })?;
        let transform_context =
            TransformContextResponse::try_new(&timeline.record_context, &timeline.events)?;
        Ok(Self {
            diagnostics_schema_version: DIAGNOSTICS_API_SCHEMA_VERSION_V4,
            request_id: timeline.request_id,
            event_count,
            has_truncation: timeline.has_truncation,
            transform_context,
            events: timeline.events.into_iter().map(Into::into).collect(),
        })
    }
}

impl From<ReconstructedRequestDiagnosticEvent> for RequestDiagnosticEventResponse {
    fn from(event: ReconstructedRequestDiagnosticEvent) -> Self {
        let kind = event.detail.kind();
        Self {
            sequence: event.sequence,
            scope: event.scope,
            stage: event.stage,
            kind,
            event_schema_version: event.event_schema_version,
            occurred_after_ms: event.occurred_after_ms,
            summary: event.summary,
            summary_truncated: event.summary_truncated,
            summary_original_bytes: event.summary_original_bytes,
            detail: RequestDiagnosticDetailResponse(event.detail),
        }
    }
}
