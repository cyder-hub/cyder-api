//! Terminal persistence mapping for the single-row Diagnostic Timeline and
//! its two narrow Transform query projections.
//!
//! Transaction ownership remains with the Evidence writer. This module only
//! maps the already-final Timeline object; it never accepts collector state.

use cyder_domain::enums::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, UpstreamProtocol,
};
use cyder_domain::request_evidence::{
    DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3, DiagnosticDetailV5, DiagnosticEventV5,
    DiagnosticScopeV5, DiagnosticTimelineError, DiagnosticTimelineV3,
};

use crate::db_object_no_default;

db_object_no_default! {
    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic)]
    #[diesel(primary_key(request_record_id))]
    pub struct RequestDiagnosticRow {
        pub(crate) request_record_id: i64,
        pub(crate) payload_schema_version: i32,
        pub(crate) timeline_payload: String,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticRow {
        pub(crate) request_record_id: i64,
        pub(crate) payload_schema_version: i32,
        pub(crate) timeline_payload: String,
    }

    #[derive(Queryable, Selectable, Identifiable, Associations, Debug, Clone)]
    #[diesel(table_name = request_transform_segment_projection)]
    #[diesel(primary_key(request_record_id, segment))]
    #[diesel(belongs_to(RequestDiagnosticRow, foreign_key = request_record_id))]
    pub struct RequestTransformSegmentProjectionRow {
        pub(crate) request_record_id: i64,
        pub(crate) segment: String,
        pub(crate) highest_outcome: String,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_transform_segment_projection)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestTransformSegmentProjectionRow {
        pub(crate) request_record_id: i64,
        pub(crate) segment: String,
        pub(crate) highest_outcome: String,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_transform_issue_projection)]
    #[diesel(primary_key(request_record_id, segment, issue_ordinal))]
    pub struct RequestTransformIssueProjectionRow {
        pub(crate) request_record_id: i64,
        pub(crate) segment: String,
        pub(crate) issue_ordinal: i32,
        pub(crate) outcome: String,
        pub(crate) action: String,
        pub(crate) reason_code: String,
        pub(crate) failure_origin: Option<String>,
        pub(crate) occurrence_count: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_transform_issue_projection)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestTransformIssueProjectionRow {
        pub(crate) request_record_id: i64,
        pub(crate) segment: String,
        pub(crate) issue_ordinal: i32,
        pub(crate) outcome: String,
        pub(crate) action: String,
        pub(crate) reason_code: String,
        pub(crate) failure_origin: Option<String>,
        pub(crate) occurrence_count: i64,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MappedRequestDiagnostic {
    pub(crate) timeline: NewRequestDiagnosticRow,
    pub(crate) segments: Vec<NewRequestTransformSegmentProjectionRow>,
    pub(crate) issues: Vec<NewRequestTransformIssueProjectionRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RequestDiagnosticMappingError {
    #[error("request record ID must be positive")]
    InvalidRequestRecordId,
    #[error("Diagnostic Timeline cannot be mapped")]
    Timeline(#[from] DiagnosticTimelineError),
    #[error("historical Diagnostic Timeline cannot be mapped")]
    HistoricalTimeline(
        #[from] cyder_domain::request_evidence::history::channel_v15::DiagnosticTimelineError,
    ),
    #[error("Diagnostic Timeline projection value exceeds database range")]
    NumericOverflow,
    #[error("Diagnostic Timeline request identity does not match the selected request")]
    RequestIdentityMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestDiagnosticRecordContext {
    pub downstream_protocol: DownstreamProtocol,
    pub actual_response_mode: ActualResponseMode,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub upstream_http_status: Option<i32>,
    pub terminal_stage: ExecutionStage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestDiagnosticTimeline {
    pub request_id: String,
    pub record_context: RequestDiagnosticRecordContext,
    pub events: Vec<ReconstructedRequestDiagnosticEvent>,
    pub has_truncation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconstructedRequestDiagnosticEvent {
    pub sequence: u16,
    pub scope: DiagnosticScopeV5,
    pub stage: ExecutionStage,
    pub event_schema_version: u16,
    pub occurred_after_ms: i64,
    pub summary: String,
    pub summary_truncated: bool,
    pub summary_original_bytes: u64,
    pub detail: DiagnosticDetailV5,
}

impl From<&DiagnosticEventV5> for ReconstructedRequestDiagnosticEvent {
    fn from(event: &DiagnosticEventV5) -> Self {
        Self {
            sequence: event.sequence(),
            scope: event.scope(),
            stage: event.stage(),
            event_schema_version: event.event_schema_version(),
            occurred_after_ms: event.occurred_after_ms(),
            summary: event.summary().value().to_string(),
            summary_truncated: event.summary().truncated(),
            summary_original_bytes: event.summary().original_bytes() as u64,
            detail: event.detail().clone(),
        }
    }
}

impl MappedRequestDiagnostic {
    pub(crate) fn try_from_timeline(
        request_record_id: i64,
        timeline: &DiagnosticTimelineV3,
    ) -> Result<Self, RequestDiagnosticMappingError> {
        if request_record_id <= 0 {
            return Err(RequestDiagnosticMappingError::InvalidRequestRecordId);
        }
        let projections = timeline.transform_projections()?;
        let payload_schema_version = i32::try_from(timeline.schema_version())
            .map_err(|_| RequestDiagnosticMappingError::NumericOverflow)?;
        let segments = projections
            .segments
            .into_iter()
            .map(|segment| NewRequestTransformSegmentProjectionRow {
                request_record_id,
                segment: segment.segment.as_str().to_string(),
                highest_outcome: segment.highest_outcome.as_str().to_string(),
            })
            .collect();
        let issues = projections
            .issues
            .into_iter()
            .map(|issue| {
                Ok(NewRequestTransformIssueProjectionRow {
                    request_record_id,
                    segment: issue.segment.as_str().to_string(),
                    issue_ordinal: i32::from(issue.issue_ordinal),
                    outcome: issue.outcome.as_str().to_string(),
                    action: issue.action.as_str().to_ascii_uppercase(),
                    reason_code: issue.reason_code.as_str().to_ascii_uppercase(),
                    failure_origin: issue
                        .failure_origin
                        .map(|origin| origin.as_str().to_ascii_uppercase()),
                    occurrence_count: i64::try_from(issue.occurrence_count)
                        .map_err(|_| RequestDiagnosticMappingError::NumericOverflow)?,
                })
            })
            .collect::<Result<Vec<_>, RequestDiagnosticMappingError>>()?;
        Ok(Self {
            timeline: NewRequestDiagnosticRow {
                request_record_id,
                payload_schema_version,
                timeline_payload: timeline.canonical_payload().to_string(),
            },
            segments,
            issues,
        })
    }
}

impl RequestDiagnosticRow {
    pub fn decode_timeline(&self) -> Result<DiagnosticTimelineV3, RequestDiagnosticMappingError> {
        let schema_version = u32::try_from(self.payload_schema_version)
            .map_err(|_| RequestDiagnosticMappingError::NumericOverflow)?;
        DiagnosticTimelineV3::decode(schema_version, &self.timeline_payload).map_err(Into::into)
    }

    pub fn requires_supported_decoder(&self) -> Result<(), RequestDiagnosticMappingError> {
        if ![
            2,
            i32::try_from(DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3)
                .expect("Timeline schema version fits i32"),
        ]
        .contains(&self.payload_schema_version)
        {
            return Err(RequestDiagnosticMappingError::Timeline(
                DiagnosticTimelineError::UnsupportedSchemaVersion,
            ));
        }
        Ok(())
    }
}

impl RequestDiagnosticTimeline {
    pub(crate) fn try_from_row(
        selected_request_id: &str,
        record_context: RequestDiagnosticRecordContext,
        row: &RequestDiagnosticRow,
    ) -> Result<Self, RequestDiagnosticMappingError> {
        row.requires_supported_decoder()?;
        if row.payload_schema_version == 2 {
            return Self::try_from_v15_row(selected_request_id, record_context, row);
        }
        let timeline = row.decode_timeline()?;
        if timeline.request_id().as_str() != selected_request_id {
            return Err(RequestDiagnosticMappingError::RequestIdentityMismatch);
        }
        let has_truncation = timeline
            .events()
            .iter()
            .any(|event| matches!(event.detail(), DiagnosticDetailV5::CollectionTruncated(_)));
        Ok(Self {
            request_id: selected_request_id.to_string(),
            record_context,
            events: timeline.events().iter().map(Into::into).collect(),
            has_truncation,
        })
    }

    fn try_from_v15_row(
        selected_request_id: &str,
        record_context: RequestDiagnosticRecordContext,
        row: &RequestDiagnosticRow,
    ) -> Result<Self, RequestDiagnosticMappingError> {
        use cyder_domain::request_evidence::history::channel_v15 as historical;
        let timeline = historical::DiagnosticTimelineV2::decode(2, &row.timeline_payload)?;
        if timeline.request_id().as_str() != selected_request_id {
            return Err(RequestDiagnosticMappingError::RequestIdentityMismatch);
        }
        let has_truncation = timeline.events().iter().any(|event| {
            matches!(
                event.detail(),
                historical::DiagnosticDetailV4::CollectionTruncated(_)
            )
        });
        // This is an operator read projection, not an Event V5 or Timeline V3.
        // The preserved event version stays 4. No current event constructor is
        // called, and this DTO cannot enter the sealed current Writer surface.
        let events = timeline
            .events()
            .iter()
            .map(|event| {
                let mut detail = serde_json::to_value(event.detail())
                    .map_err(|_| RequestDiagnosticMappingError::NumericOverflow)?;
                if matches!(
                    event.detail(),
                    historical::DiagnosticDetailV4::ChannelApiSelected(_)
                ) {
                    detail["detail"]["generation_selection"] = serde_json::Value::Null;
                }
                if matches!(
                    event.detail(),
                    historical::DiagnosticDetailV4::ChannelApiPlanningFailed(_)
                ) {
                    detail["detail"]["generation_planning_failure"] = serde_json::Value::Null;
                }
                Ok(ReconstructedRequestDiagnosticEvent {
                    sequence: event.sequence(),
                    scope: serde_json::from_value(
                        serde_json::to_value(event.scope())
                            .map_err(|_| RequestDiagnosticMappingError::NumericOverflow)?,
                    )
                    .map_err(|_| RequestDiagnosticMappingError::NumericOverflow)?,
                    stage: event.stage(),
                    event_schema_version: event.event_schema_version(),
                    occurred_after_ms: event.occurred_after_ms(),
                    summary: event.summary().value().to_string(),
                    summary_truncated: event.summary().truncated(),
                    summary_original_bytes: event.summary().original_bytes() as u64,
                    detail: serde_json::from_value(detail)
                        .map_err(|_| RequestDiagnosticMappingError::NumericOverflow)?,
                })
            })
            .collect::<Result<Vec<_>, RequestDiagnosticMappingError>>()?;
        Ok(Self {
            request_id: selected_request_id.to_string(),
            record_context,
            events,
            has_truncation,
        })
    }
}

#[cfg(test)]
mod tests;
