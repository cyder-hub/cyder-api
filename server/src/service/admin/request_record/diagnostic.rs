use crate::domain::request_evidence::{
    DiagnosticDetailV3, DiagnosticEventKindV3, DiagnosticScopeV3, MAX_DIAGNOSTIC_EVENTS_V3,
    TransformSegmentV3,
};
use serde::{Serialize, Serializer};

use crate::{
    database::request_diagnostic::{
        ReconstructedRequestDiagnosticEvent, RequestDiagnosticRecordContext,
        RequestDiagnosticTimeline,
    },
    schema::enum_def::{ActualResponseMode, DownstreamProtocol, ExecutionStage, UpstreamProtocol},
    transform::protocols_share_wire_format,
};

use super::RequestRecordReadError;

pub(crate) const DIAGNOSTICS_API_SCHEMA_VERSION_V3: u16 = 3;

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
    pub(crate) has_event: bool,
    pub(crate) has_issue: bool,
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
        let mut request_has_summary = false;
        let mut non_stream_has_summary = false;
        let mut stream_has_summary = false;
        for event in events {
            let (segment, is_summary, is_issue) = match &event.detail {
                DiagnosticDetailV3::TransformSegmentSummarized(detail) => {
                    (detail.segment, true, false)
                }
                DiagnosticDetailV3::TransformIssueGrouped(detail) => (detail.segment, false, true),
                _ => continue,
            };
            let (evidence, has_summary) = match segment {
                TransformSegmentV3::Request => (&mut presence.request, &mut request_has_summary),
                TransformSegmentV3::NonStreamResponse => (
                    &mut presence.non_stream_response,
                    &mut non_stream_has_summary,
                ),
                TransformSegmentV3::StreamResponse => {
                    (&mut presence.stream_response, &mut stream_has_summary)
                }
            };
            evidence.has_event = true;
            evidence.has_issue |= is_issue;
            *has_summary |= is_summary;
        }
        if (presence.request.has_issue && !request_has_summary)
            || (presence.non_stream_response.has_issue && !non_stream_has_summary)
            || (presence.stream_response.has_issue && !stream_has_summary)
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
    let (segment, evidence) = match record.actual_response_mode {
        ActualResponseMode::NonStreaming => {
            if presence.stream_response.has_event {
                return Err(inconsistent_diagnostics());
            }
            (
                Some(TransformSegmentV3::NonStreamResponse),
                presence.non_stream_response,
            )
        }
        ActualResponseMode::Streaming => {
            if presence.non_stream_response.has_event {
                return Err(inconsistent_diagnostics());
            }
            (
                Some(TransformSegmentV3::StreamResponse),
                presence.stream_response,
            )
        }
        ActualResponseMode::NotFormed => match (
            presence.non_stream_response.has_event,
            presence.stream_response.has_event,
        ) {
            (false, false) => {
                return Ok(ResponseTransformSegmentContextResponse {
                    segment: None,
                    status: TransformSegmentStatusResponse::NotReached,
                });
            }
            (true, false) => (
                Some(TransformSegmentV3::NonStreamResponse),
                presence.non_stream_response,
            ),
            (false, true) => (
                Some(TransformSegmentV3::StreamResponse),
                presence.stream_response,
            ),
            (true, true) => return Err(inconsistent_diagnostics()),
        },
    };
    Ok(ResponseTransformSegmentContextResponse {
        segment,
        status: response_transform_status(record, evidence),
    })
}

pub(crate) fn request_transform_status(
    record: &RequestDiagnosticRecordContext,
    evidence: TransformSegmentEvidence,
) -> TransformSegmentStatusResponse {
    let request_transform_terminal =
        record.terminal_stage == ExecutionStage::Transform && record.upstream_http_status.is_none();
    if request_transform_terminal && !evidence.has_issue {
        return TransformSegmentStatusResponse::EvidenceIncomplete;
    }
    if evidence.has_event {
        return TransformSegmentStatusResponse::Observed;
    }
    let request_not_reached = record.upstream_protocol.is_none()
        || matches!(
            record.terminal_stage,
            ExecutionStage::Receive
                | ExecutionStage::Authentication
                | ExecutionStage::Parse
                | ExecutionStage::Capability
        );
    if request_not_reached {
        return TransformSegmentStatusResponse::NotReached;
    }
    if record.upstream_protocol.is_some_and(|upstream_protocol| {
        protocols_share_wire_format(record.downstream_protocol, upstream_protocol)
    }) {
        TransformSegmentStatusResponse::NotRequired
    } else {
        TransformSegmentStatusResponse::EvidenceIncomplete
    }
}

pub(crate) fn response_transform_status(
    record: &RequestDiagnosticRecordContext,
    evidence: TransformSegmentEvidence,
) -> TransformSegmentStatusResponse {
    let response_transform_terminal = record.terminal_stage == ExecutionStage::Transform
        && record
            .upstream_http_status
            .is_some_and(|status| (200..300).contains(&status));
    if response_transform_terminal && !evidence.has_issue {
        return TransformSegmentStatusResponse::EvidenceIncomplete;
    }
    if evidence.has_event {
        return TransformSegmentStatusResponse::Observed;
    }
    let response_not_reached = record.terminal_stage == ExecutionStage::Connect
        || !record
            .upstream_http_status
            .is_some_and(|status| (200..300).contains(&status));
    if response_not_reached {
        return TransformSegmentStatusResponse::NotReached;
    }
    if record.upstream_protocol.is_some_and(|upstream_protocol| {
        protocols_share_wire_format(record.downstream_protocol, upstream_protocol)
    }) {
        TransformSegmentStatusResponse::NotRequired
    } else {
        TransformSegmentStatusResponse::EvidenceIncomplete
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
    scope: DiagnosticScopeV3,
    stage: ExecutionStage,
    kind: DiagnosticEventKindV3,
    event_schema_version: u16,
    occurred_after_ms: i64,
    summary: String,
    summary_truncated: bool,
    summary_original_bytes: u64,
    detail: RequestDiagnosticDetailResponse,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RequestDiagnosticDetailResponse(pub(crate) DiagnosticDetailV3);

#[derive(Serialize)]
struct EmptyDiagnosticDetailResponse {}

#[derive(Serialize)]
struct UsageObservationDegradedDetailResponse {
    reason: crate::domain::usage::UsageIssueReason,
    affected_fields: Vec<&'static str>,
}

#[derive(Serialize)]
struct PatchEvaluatedDetailResponse<'a> {
    source_id: i64,
    model_id: Option<i64>,
    suffix: Option<&'a str>,
    suffix_truncated: Option<bool>,
    suffix_original_bytes: Option<usize>,
    executable: bool,
    relevant_layer_count: u32,
    applied_count: u32,
    overridden_count: u32,
    conflict_count: u32,
    failure: Option<crate::domain::request_evidence::PatchEvaluationFailureKindV1>,
}

#[derive(Serialize)]
struct PatchRuleAppliedDetailResponse<'a> {
    variant_id: i64,
    rule_id: i64,
    origin: crate::domain::request_evidence::PatchVariantOriginV1,
    placement: crate::schema::enum_def::RequestPatchPlacement,
    target: &'a str,
    target_truncated: bool,
    target_original_bytes: usize,
    action: crate::schema::enum_def::RequestPatchOperation,
    application_order: u32,
}

#[derive(Serialize)]
struct PatchRuleOverriddenDetailResponse<'a> {
    variant_id: i64,
    rule_id: i64,
    origin: crate::domain::request_evidence::PatchVariantOriginV1,
    placement: crate::schema::enum_def::RequestPatchPlacement,
    target: &'a str,
    target_truncated: bool,
    target_original_bytes: usize,
    action: crate::schema::enum_def::RequestPatchOperation,
    effective_rule_id: i64,
}

#[derive(Serialize)]
struct PatchConflictDetailResponse<'a> {
    lower_variant_id: i64,
    lower_rule_id: i64,
    lower_origin: crate::domain::request_evidence::PatchVariantOriginV1,
    higher_variant_id: i64,
    higher_rule_id: i64,
    higher_origin: crate::domain::request_evidence::PatchVariantOriginV1,
    placement: crate::schema::enum_def::RequestPatchPlacement,
    lower_target: &'a str,
    lower_target_truncated: bool,
    lower_target_original_bytes: usize,
    higher_target: &'a str,
    higher_target_truncated: bool,
    higher_target_original_bytes: usize,
    target_relation: crate::domain::request_evidence::PatchTargetRelationV1,
}

impl Serialize for RequestDiagnosticDetailResponse {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match &self.0 {
            DiagnosticDetailV3::SourceSelected(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::SourceSelectionFailed(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::AclAllowed(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::AclDenied(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::GovernanceAdmitted => {
                EmptyDiagnosticDetailResponse {}.serialize(serializer)
            }
            DiagnosticDetailV3::GovernanceRejected(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::GovernanceFailed(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::ProviderKeySelected(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::ProviderKeySelectionFailed(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::PatchEvaluated(detail) => PatchEvaluatedDetailResponse {
                source_id: detail.source_id,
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
            DiagnosticDetailV3::PatchLayer(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::PatchRuleApplied(detail) => PatchRuleAppliedDetailResponse {
                variant_id: detail.variant_id,
                rule_id: detail.rule_id,
                origin: detail.origin,
                placement: detail.placement,
                target: detail.target.value(),
                target_truncated: detail.target.truncated(),
                target_original_bytes: detail.target.original_bytes(),
                action: detail.action,
                application_order: detail.application_order,
            }
            .serialize(serializer),
            DiagnosticDetailV3::PatchRuleOverridden(detail) => PatchRuleOverriddenDetailResponse {
                variant_id: detail.variant_id,
                rule_id: detail.rule_id,
                origin: detail.origin,
                placement: detail.placement,
                target: detail.target.value(),
                target_truncated: detail.target.truncated(),
                target_original_bytes: detail.target.original_bytes(),
                action: detail.action,
                effective_rule_id: detail.effective_rule_id,
            }
            .serialize(serializer),
            DiagnosticDetailV3::PatchConflict(detail) => PatchConflictDetailResponse {
                lower_variant_id: detail.lower_variant_id,
                lower_rule_id: detail.lower_rule_id,
                lower_origin: detail.lower_origin,
                higher_variant_id: detail.higher_variant_id,
                higher_rule_id: detail.higher_rule_id,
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
            DiagnosticDetailV3::TransformSegmentSummarized(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::TransformIssueGrouped(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::UsageObservationDegraded(detail) => {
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
            DiagnosticDetailV3::BillingDecision(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::CollectionTruncated(detail) => detail.serialize(serializer),
        }
    }
}

impl TryFrom<RequestDiagnosticTimeline> for RequestDiagnosticTimelineView {
    type Error = RequestRecordReadError;

    fn try_from(timeline: RequestDiagnosticTimeline) -> Result<Self, Self::Error> {
        if timeline.events.len() > MAX_DIAGNOSTIC_EVENTS_V3 {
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
            diagnostics_schema_version: DIAGNOSTICS_API_SCHEMA_VERSION_V3,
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
