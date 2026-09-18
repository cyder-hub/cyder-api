use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError, ContentDigest, ContentDigestError},
    payload::MAX_DIAGNOSTIC_PAYLOAD_BYTES,
    request_evidence::{
        DiagnosticDetailV5, DiagnosticEventV5, DiagnosticValidationError, RequestRecordId,
        TransformAction, TransformFailureOrigin, TransformOutcomeKind, TransformReasonCode,
        TransformSegmentV3,
    },
};

pub const DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3: u32 = 3;
pub const DIAGNOSTIC_TIMELINE_DIGEST_DOMAIN: &str = "request-diagnostic-timeline";
pub const MAX_TRANSFORM_ISSUE_PROJECTIONS_PER_SEGMENT: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformProjectionSegment {
    Request,
    Response,
    StreamResponse,
}

impl TransformProjectionSegment {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "REQUEST",
            Self::Response => "RESPONSE",
            Self::StreamResponse => "STREAM_RESPONSE",
        }
    }
}

impl From<TransformSegmentV3> for TransformProjectionSegment {
    fn from(value: TransformSegmentV3) -> Self {
        match value {
            TransformSegmentV3::Request => Self::Request,
            TransformSegmentV3::NonStreamResponse => Self::Response,
            TransformSegmentV3::StreamResponse => Self::StreamResponse,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformProjectionOutcome {
    Exact,
    Lossy,
    Failed,
}

impl TransformProjectionOutcome {
    pub const ALL: [Self; 3] = [Self::Failed, Self::Lossy, Self::Exact];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "EXACT",
            Self::Lossy => "LOSSY",
            Self::Failed => "FAILED",
        }
    }

    pub const fn severity(self) -> u8 {
        match self {
            Self::Exact => 0,
            Self::Lossy => 1,
            Self::Failed => 2,
        }
    }

    pub const fn is_attention(self) -> bool {
        matches!(self, Self::Lossy | Self::Failed)
    }
}

impl From<TransformOutcomeKind> for TransformProjectionOutcome {
    fn from(value: TransformOutcomeKind) -> Self {
        match value {
            TransformOutcomeKind::Passthrough | TransformOutcomeKind::Lossless => Self::Exact,
            TransformOutcomeKind::ControlledLossMinor
            | TransformOutcomeKind::ControlledLossMajor
            | TransformOutcomeKind::ObservationDegraded => Self::Lossy,
            TransformOutcomeKind::ExplicitReject | TransformOutcomeKind::FatalError => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformSegmentProjection {
    pub segment: TransformProjectionSegment,
    pub highest_outcome: TransformProjectionOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformIssueProjection {
    pub segment: TransformProjectionSegment,
    pub issue_ordinal: u16,
    pub outcome: TransformProjectionOutcome,
    pub action: TransformAction,
    pub reason_code: TransformReasonCode,
    pub failure_origin: Option<TransformFailureOrigin>,
    pub occurrence_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticTransformProjections {
    pub segments: Vec<TransformSegmentProjection>,
    pub issues: Vec<TransformIssueProjection>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticTimelineV3 {
    request_id: RequestRecordId,
    events: Vec<DiagnosticEventV5>,
    canonical_payload: String,
    digest: ContentDigest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiagnosticTimelineWireV2 {
    schema_version: u32,
    request_id: RequestRecordId,
    events: Vec<DiagnosticEventV5>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DiagnosticTimelineError {
    #[error("Diagnostic Timeline schema version is unsupported")]
    UnsupportedSchemaVersion,
    #[error("Diagnostic Timeline payload is not canonical")]
    NonCanonicalPayload,
    #[error("Diagnostic Timeline event contract is invalid")]
    InvalidEvent(#[from] DiagnosticValidationError),
    #[error("Diagnostic Timeline event collection is invalid")]
    InvalidCollection,
    #[error("Diagnostic Timeline canonical JSON is invalid")]
    Canonical(#[from] CanonicalJsonError),
    #[error("Diagnostic Timeline content digest cannot be computed")]
    Digest(#[from] ContentDigestError),
}

impl DiagnosticTimelineV3 {
    pub fn from_final_events(
        request_id: RequestRecordId,
        events: Vec<DiagnosticEventV5>,
    ) -> Result<Self, DiagnosticTimelineError> {
        validate_events(&request_id, &events)?;
        let wire = DiagnosticTimelineWireV2 {
            schema_version: DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3,
            request_id: request_id.clone(),
            events: events.clone(),
        };
        let canonical = timeline_codec().encode(&wire)?;
        let digest = ContentDigest::compute(
            DIAGNOSTIC_TIMELINE_DIGEST_DOMAIN,
            DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3,
            &canonical,
        )?;
        let canonical_payload = String::from_utf8(canonical.into_vec())
            .map_err(|_| DiagnosticTimelineError::NonCanonicalPayload)?;
        Ok(Self {
            request_id,
            events,
            canonical_payload,
            digest,
        })
    }

    pub fn decode(
        payload_schema_version: u32,
        payload: &str,
    ) -> Result<Self, DiagnosticTimelineError> {
        if payload_schema_version != DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3 {
            return Err(DiagnosticTimelineError::UnsupportedSchemaVersion);
        }
        let wire: DiagnosticTimelineWireV2 = timeline_codec().decode(payload.as_bytes())?;
        if wire.schema_version != payload_schema_version {
            return Err(DiagnosticTimelineError::UnsupportedSchemaVersion);
        }
        let canonical = timeline_codec().encode(&wire)?;
        if canonical.as_slice() != payload.as_bytes() {
            return Err(DiagnosticTimelineError::NonCanonicalPayload);
        }
        Self::from_final_events(wire.request_id, wire.events)
    }

    pub const fn schema_version(&self) -> u32 {
        DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3
    }

    pub fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub fn events(&self) -> &[DiagnosticEventV5] {
        &self.events
    }

    pub fn canonical_payload(&self) -> &str {
        &self.canonical_payload
    }

    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }

    pub fn transform_projections(
        &self,
    ) -> Result<DiagnosticTransformProjections, DiagnosticTimelineError> {
        derive_transform_projections(&self.events)
    }
}

fn timeline_codec() -> CanonicalJsonCodec {
    CanonicalJsonCodec::try_new(MAX_DIAGNOSTIC_PAYLOAD_BYTES, 32)
        .expect("Diagnostic Timeline codec limits are valid")
}

fn validate_events(
    request_id: &RequestRecordId,
    events: &[DiagnosticEventV5],
) -> Result<(), DiagnosticTimelineError> {
    RequestRecordId::parse(request_id.as_str())
        .map_err(|_| DiagnosticTimelineError::InvalidCollection)?;
    if events.len() > super::MAX_DIAGNOSTIC_EVENTS_V5 {
        return Err(DiagnosticTimelineError::InvalidCollection);
    }
    for (index, event) in events.iter().enumerate() {
        event.validate_persisted(request_id, index + 1)?;
    }
    validate_collection_budgets(events)?;
    derive_transform_projections(events)?;
    Ok(())
}

fn validate_collection_budgets(
    events: &[DiagnosticEventV5],
) -> Result<(), DiagnosticTimelineError> {
    use super::{DiagnosticScopeV5, contract::*};

    let mut singleton_scopes = BTreeSet::new();
    let mut usage_reasons = BTreeSet::new();
    let mut patch_evaluations = 0;
    let mut patch_layers = 0;
    let mut patch_layer_origins = BTreeSet::new();
    let mut patch_details = 0;
    let mut transform_details = BTreeMap::<TransformSegmentV3, Vec<DiagnosticDetailV5>>::new();
    let mut active_transform_segment = None;
    for (index, event) in events.iter().enumerate() {
        if active_transform_segment.is_some()
            && !matches!(
                event.detail(),
                DiagnosticDetailV5::TransformIssueGrouped(_)
                    | DiagnosticDetailV5::TransformSegmentSummarized(_)
            )
        {
            return Err(DiagnosticTimelineError::InvalidCollection);
        }
        match event.detail() {
            DiagnosticDetailV5::PatchEvaluated(_) => patch_evaluations += 1,
            DiagnosticDetailV5::PatchLayer(detail) => {
                if !patch_layer_origins.insert(detail.origin.as_str()) {
                    return Err(DiagnosticTimelineError::InvalidCollection);
                }
                patch_layers += 1;
            }
            DiagnosticDetailV5::PatchRuleApplied(_)
            | DiagnosticDetailV5::PatchRuleOverridden(_)
            | DiagnosticDetailV5::PatchConflict(_) => patch_details += 1,
            DiagnosticDetailV5::UsageObservationDegraded(detail) => {
                if !usage_reasons.insert(detail.reason) {
                    return Err(DiagnosticTimelineError::InvalidCollection);
                }
            }
            DiagnosticDetailV5::TransformIssueGrouped(detail) => {
                if active_transform_segment.is_some_and(|segment| segment != detail.segment) {
                    return Err(DiagnosticTimelineError::InvalidCollection);
                }
                active_transform_segment = Some(detail.segment);
                transform_details
                    .entry(detail.segment)
                    .or_default()
                    .push(event.detail().clone());
            }
            DiagnosticDetailV5::TransformSegmentSummarized(detail) => {
                if active_transform_segment.is_some_and(|segment| segment != detail.segment) {
                    return Err(DiagnosticTimelineError::InvalidCollection);
                }
                active_transform_segment = None;
                transform_details
                    .entry(detail.segment)
                    .or_default()
                    .push(event.detail().clone());
            }
            DiagnosticDetailV5::CollectionTruncated(detail) => {
                if index + 1 != events.len() || detail.recorded as usize != index {
                    return Err(DiagnosticTimelineError::InvalidCollection);
                }
            }
            _ => {
                if !singleton_scopes.insert(event.scope().as_str()) {
                    return Err(DiagnosticTimelineError::InvalidCollection);
                }
            }
        }
    }
    if active_transform_segment.is_some()
        || patch_evaluations > MAX_PATCH_EVALUATION_EVENTS_V5
        || patch_layers > MAX_PATCH_LAYER_EVENTS_V5
        || patch_details > MAX_PATCH_DETAIL_EVENTS_V5
        || transform_details.values().map(Vec::len).sum::<usize>() > MAX_TRANSFORM_EVENTS_V5
        || events
            .iter()
            .filter(|event| event.scope() != DiagnosticScopeV5::Evidence)
            .count()
            > MAX_RECORDED_DECISION_EVENTS_V5
    {
        return Err(DiagnosticTimelineError::InvalidCollection);
    }
    for (segment, details) in transform_details {
        super::collector::validate_transform_batch(segment, &details)?;
    }
    Ok(())
}

fn derive_transform_projections(
    events: &[DiagnosticEventV5],
) -> Result<DiagnosticTransformProjections, DiagnosticTimelineError> {
    let mut segments = BTreeMap::new();
    let mut issues = Vec::new();
    let mut issue_counts = BTreeMap::<TransformProjectionSegment, usize>::new();
    let mut declared_issue_counts = BTreeMap::<TransformProjectionSegment, usize>::new();
    let mut response_segments = BTreeSet::new();

    for event in events {
        match event.detail() {
            DiagnosticDetailV5::TransformSegmentSummarized(detail) => {
                let segment = TransformProjectionSegment::from(detail.segment);
                if segments
                    .insert(
                        segment,
                        TransformProjectionOutcome::from(detail.highest_outcome),
                    )
                    .is_some()
                {
                    return Err(DiagnosticTimelineError::InvalidCollection);
                }
                if segment != TransformProjectionSegment::Request {
                    response_segments.insert(segment);
                }
                declared_issue_counts.insert(
                    segment,
                    usize::try_from(detail.issue_group_retained_count)
                        .map_err(|_| DiagnosticTimelineError::InvalidCollection)?,
                );
            }
            DiagnosticDetailV5::TransformIssueGrouped(detail) => {
                let segment = TransformProjectionSegment::from(detail.segment);
                let next = issue_counts.entry(segment).or_default();
                *next += 1;
                if *next > MAX_TRANSFORM_ISSUE_PROJECTIONS_PER_SEGMENT {
                    return Err(DiagnosticTimelineError::InvalidCollection);
                }
                issues.push(TransformIssueProjection {
                    segment,
                    issue_ordinal: u16::try_from(*next)
                        .map_err(|_| DiagnosticTimelineError::InvalidCollection)?,
                    outcome: TransformProjectionOutcome::from(detail.outcome),
                    action: detail.action,
                    reason_code: detail.reason_code,
                    failure_origin: detail.failure_origin,
                    occurrence_count: detail.occurrence_count,
                });
            }
            _ => {}
        }
    }

    if response_segments.len() > 1
        || issue_counts.iter().any(|(segment, count)| {
            !segments.contains_key(segment)
                || declared_issue_counts.get(segment).copied() != Some(*count)
        })
        || declared_issue_counts.iter().any(|(segment, count)| {
            issue_counts.get(segment).copied().unwrap_or_default() != *count
        })
    {
        return Err(DiagnosticTimelineError::InvalidCollection);
    }

    Ok(DiagnosticTransformProjections {
        segments: segments
            .into_iter()
            .map(|(segment, highest_outcome)| TransformSegmentProjection {
                segment,
                highest_outcome,
            })
            .collect(),
        issues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request_evidence::{DiagnosticCollectorV5, DiagnosticEventKindV5};

    fn full_timeline() -> DiagnosticTimelineV3 {
        let request_id =
            RequestRecordId::parse("1694d077-cbf4-4b34-b58f-3377233a5f8f").expect("request id");
        let events = DiagnosticCollectorV5::full_contract_for_test(request_id.clone(), "safe.path")
            .into_events();
        DiagnosticTimelineV3::from_final_events(request_id, events).expect("Timeline")
    }

    #[test]
    fn canonical_timeline_round_trips_and_projects_only_final_events() {
        let timeline = full_timeline();
        assert!(timeline.canonical_payload().len() <= MAX_DIAGNOSTIC_PAYLOAD_BYTES);
        let decoded = DiagnosticTimelineV3::decode(
            DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3,
            timeline.canonical_payload(),
        )
        .expect("Timeline decode");
        assert_eq!(decoded.events(), timeline.events());
        assert_eq!(decoded.digest(), timeline.digest());

        let projections = decoded.transform_projections().expect("projections");
        let final_issue_count = decoded
            .events()
            .iter()
            .filter(|event| event.kind() == DiagnosticEventKindV5::TransformIssueGrouped)
            .count();
        assert_eq!(projections.segments.len(), 2);
        assert_eq!(projections.issues.len(), final_issue_count);
        assert_eq!(projections.issues.len(), 64);
        assert!(
            projections
                .issues
                .iter()
                .all(|issue| (1..=32).contains(&issue.issue_ordinal))
        );
    }

    #[test]
    fn decoder_rejects_unknown_schema_unknown_fields_and_derived_summary_tampering() {
        let timeline = full_timeline();
        assert_eq!(
            DiagnosticTimelineV3::decode(1, timeline.canonical_payload()),
            Err(DiagnosticTimelineError::UnsupportedSchemaVersion)
        );

        let mut unknown: serde_json::Value =
            serde_json::from_str(timeline.canonical_payload()).expect("Timeline JSON");
        unknown
            .as_object_mut()
            .expect("Timeline object")
            .insert("unknown".into(), serde_json::json!(true));
        let unknown = timeline_codec()
            .canonicalize(&serde_json::to_vec(&unknown).expect("unknown JSON"))
            .expect("canonical unknown JSON");
        assert!(
            DiagnosticTimelineV3::decode(
                DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3,
                std::str::from_utf8(unknown.as_slice()).expect("UTF-8"),
            )
            .is_err()
        );

        let mut tampered: serde_json::Value =
            serde_json::from_str(timeline.canonical_payload()).expect("Timeline JSON");
        tampered["events"][0]["summary"]["value"] = serde_json::json!("forged summary");
        tampered["events"][0]["summary"]["original_bytes"] = serde_json::json!(14);
        let tampered = timeline_codec()
            .canonicalize(&serde_json::to_vec(&tampered).expect("tampered JSON"))
            .expect("canonical tampered JSON");
        assert!(matches!(
            DiagnosticTimelineV3::decode(
                DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3,
                std::str::from_utf8(tampered.as_slice()).expect("UTF-8"),
            ),
            Err(DiagnosticTimelineError::InvalidEvent(_))
        ));
    }

    #[test]
    fn decoder_enforces_the_payload_byte_budget_before_parsing() {
        let oversized = " ".repeat(MAX_DIAGNOSTIC_PAYLOAD_BYTES + 1);
        assert_eq!(
            DiagnosticTimelineV3::decode(DIAGNOSTIC_TIMELINE_SCHEMA_VERSION_V3, &oversized),
            Err(DiagnosticTimelineError::Canonical(
                CanonicalJsonError::InputTooLarge
            ))
        );
    }
}
