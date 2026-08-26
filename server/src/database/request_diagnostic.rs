//! Typed relational rows for the R4.3 per-request Diagnostic Timeline.
//!
//! Transaction ownership remains in `RequestRecordRepository`; this module
//! deliberately defines no independent writer or transaction entry point.

use std::collections::BTreeMap;

use crate::{
    db_object_no_default,
    schema::enum_def::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, RequestPatchOperation,
        RequestPatchPlacement, UpstreamProtocol,
    },
    service::request_evidence::{
        AclDecisionDetailV1, AclDecisionOriginV1, AclEffectV1, AclRuleScopeV1,
        BillingDecisionDetailV1, BillingDiagnosticReasonV1, CollectionTruncatedDetailV1,
        DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3, DiagnosticDetailV3, DiagnosticEventV3,
        DiagnosticScopeV3, DiagnosticTextV1, GovernanceDimensionV1, GovernanceFailedDetailV1,
        GovernanceFailureKindV1, GovernanceRejectedDetailV1, MAX_DIAGNOSTIC_EVENTS_V3,
        MAX_DIAGNOSTIC_SUMMARY_BYTES_V1, PatchConflictDetailV1, PatchEvaluatedDetailV1,
        PatchEvaluationFailureKindV1, PatchLayerDetailV1, PatchLayerStatusV1,
        PatchRuleAppliedDetailV1, PatchRuleOverriddenDetailV1, PatchTargetRelationV1,
        PatchVariantOriginV1, ProviderKeySelectedDetailV1, ProviderKeySelectionFailedDetailV1,
        ProviderKeySelectionFailureV1, ProviderKeySelectionStrategyV1, SourceSelectedDetailV1,
        SourceSelectionFailedDetailV1, SourceSelectionFailureV1, SourceSelectionModeV1,
        SourceSelectionReasonV1, TransformIssueDetailV3, TransformSegmentSummaryDetailV3,
        TransformSegmentV3, UsageObservationDegradedDetailV1,
    },
    service::transform::TransformFailureOrigin,
    usage::{UsageFieldSet, UsageIssueReason},
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_event)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticEventRow {
        pub(crate) event_id: i64,
        pub(crate) request_id: String,
        pub(crate) request_record_id: i64,
        pub(crate) sequence: i32,
        pub(crate) scope: String,
        pub(crate) stage: ExecutionStage,
        pub(crate) kind: String,
        pub(crate) event_schema_version: i32,
        pub(crate) occurred_after_ms: i64,
        pub(crate) summary: String,
        pub(crate) summary_truncated: bool,
        pub(crate) summary_original_bytes: i64,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_source)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticSourceRow {
        pub(crate) event_id: i64,
        pub(crate) selected: bool,
        pub(crate) selection_mode: String,
        pub(crate) downstream_protocol: DownstreamProtocol,
        pub(crate) selection_reason: Option<String>,
        pub(crate) selection_failure: Option<String>,
        pub(crate) source_id: Option<i64>,
        pub(crate) total_count: i64,
        pub(crate) eligible_count: i64,
        pub(crate) protocol_match_count: i64,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_acl)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticAclRow {
        pub(crate) event_id: i64,
        pub(crate) allowed: bool,
        pub(crate) decision_origin: String,
        pub(crate) effect: String,
        pub(crate) rule_id: Option<i64>,
        pub(crate) rule_scope: Option<String>,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_governance)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticGovernanceRow {
        pub(crate) event_id: i64,
        pub(crate) decision: String,
        pub(crate) dimension: Option<String>,
        pub(crate) limit_value: Option<i64>,
        pub(crate) observed_value: Option<i64>,
        pub(crate) retry_after_ms: Option<i64>,
        pub(crate) failure_kind: Option<String>,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_usage)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticUsageRow {
        pub(crate) event_id: i64,
        pub(crate) reason: String,
        pub(crate) affected_fields: i64,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_billing)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticBillingRow {
        pub(crate) event_id: i64,
        pub(crate) reason: String,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_provider_key)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticProviderKeyRow {
        pub(crate) event_id: i64,
        pub(crate) selected: bool,
        pub(crate) strategy: String,
        pub(crate) eligible_count: i64,
        pub(crate) provider_key_id: Option<i64>,
        pub(crate) failure_kind: Option<String>,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_patch_evaluation)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticPatchEvaluationRow {
        pub(crate) event_id: i64,
        pub(crate) source_id: i64,
        pub(crate) model_id: Option<i64>,
        pub(crate) suffix: Option<String>,
        pub(crate) suffix_truncated: Option<bool>,
        pub(crate) suffix_original_bytes: Option<i64>,
        pub(crate) executable: bool,
        pub(crate) relevant_layer_count: i64,
        pub(crate) applied_count: i64,
        pub(crate) overridden_count: i64,
        pub(crate) conflict_count: i64,
        pub(crate) failure_kind: Option<String>,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_patch_layer)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticPatchLayerRow {
        pub(crate) event_id: i64,
        pub(crate) variant_id: i64,
        pub(crate) origin: String,
        pub(crate) status: String,
        pub(crate) rule_count: i64,
        pub(crate) enabled: bool,
        pub(crate) tombstone: bool,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_patch_rule)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticPatchRuleRow {
        pub(crate) event_id: i64,
        pub(crate) disposition: String,
        pub(crate) variant_id: i64,
        pub(crate) rule_id: i64,
        pub(crate) origin: String,
        pub(crate) placement: RequestPatchPlacement,
        pub(crate) target: String,
        pub(crate) target_truncated: bool,
        pub(crate) target_original_bytes: i64,
        pub(crate) action: RequestPatchOperation,
        pub(crate) application_order: Option<i64>,
        pub(crate) effective_rule_id: Option<i64>,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_patch_conflict)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticPatchConflictRow {
        pub(crate) event_id: i64,
        pub(crate) lower_variant_id: i64,
        pub(crate) lower_rule_id: i64,
        pub(crate) lower_origin: String,
        pub(crate) higher_variant_id: i64,
        pub(crate) higher_rule_id: i64,
        pub(crate) higher_origin: String,
        pub(crate) placement: RequestPatchPlacement,
        pub(crate) lower_target: String,
        pub(crate) lower_target_truncated: bool,
        pub(crate) lower_target_original_bytes: i64,
        pub(crate) higher_target: String,
        pub(crate) higher_target_truncated: bool,
        pub(crate) higher_target_original_bytes: i64,
        pub(crate) target_relation: String,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_transform_segment)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticTransformSegmentRow {
        pub(crate) event_id: i64,
        pub(crate) segment: String,
        pub(crate) total_fact_count: i64,
        pub(crate) internal_retained_count: i64,
        pub(crate) internal_dropped_count: i64,
        pub(crate) issue_group_retained_count: i64,
        pub(crate) omitted_fatal_issue_fact_count: i64,
        pub(crate) omitted_reject_issue_fact_count: i64,
        pub(crate) omitted_major_loss_issue_fact_count: i64,
        pub(crate) omitted_observation_degraded_issue_fact_count: i64,
        pub(crate) omitted_minor_loss_issue_fact_count: i64,
        pub(crate) passthrough_count: i64,
        pub(crate) lossless_count: i64,
        pub(crate) controlled_loss_minor_count: i64,
        pub(crate) controlled_loss_major_count: i64,
        pub(crate) explicit_reject_count: i64,
        pub(crate) fatal_error_count: i64,
        pub(crate) observation_degraded_count: i64,
        pub(crate) highest_outcome: String,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_transform_issue)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticTransformIssueRow {
        pub(crate) event_id: i64,
        pub(crate) segment: String,
        pub(crate) phase: String,
        pub(crate) semantic_unit: String,
        pub(crate) outcome: String,
        pub(crate) action: String,
        pub(crate) reason_code: String,
        pub(crate) occurrence_count: i64,
        pub(crate) first_internal_sequence: i64,
        pub(crate) failure_origin: Option<String>,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_truncation)]
    #[diesel(primary_key(event_id))]
    pub struct RequestDiagnosticTruncationRow {
        pub(crate) event_id: i64,
        pub(crate) event_limit: i64,
        pub(crate) observed: i64,
        pub(crate) recorded: i64,
        pub(crate) omitted: i64,
        pub(crate) omitted_applied: i64,
        pub(crate) omitted_overridden: i64,
        pub(crate) omitted_conflict: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_event)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticEventRow {
        pub(crate) request_id: String,
        pub(crate) request_record_id: i64,
        pub(crate) sequence: i32,
        pub(crate) scope: String,
        pub(crate) stage: ExecutionStage,
        pub(crate) kind: String,
        pub(crate) event_schema_version: i32,
        pub(crate) occurred_after_ms: i64,
        pub(crate) summary: String,
        pub(crate) summary_truncated: bool,
        pub(crate) summary_original_bytes: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_source)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticSourceRow {
        pub(crate) event_id: i64,
        pub(crate) selected: bool,
        pub(crate) selection_mode: String,
        pub(crate) downstream_protocol: DownstreamProtocol,
        pub(crate) selection_reason: Option<String>,
        pub(crate) selection_failure: Option<String>,
        pub(crate) source_id: Option<i64>,
        pub(crate) total_count: i64,
        pub(crate) eligible_count: i64,
        pub(crate) protocol_match_count: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_acl)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticAclRow {
        pub(crate) event_id: i64,
        pub(crate) allowed: bool,
        pub(crate) decision_origin: String,
        pub(crate) effect: String,
        pub(crate) rule_id: Option<i64>,
        pub(crate) rule_scope: Option<String>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_governance)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticGovernanceRow {
        pub(crate) event_id: i64,
        pub(crate) decision: String,
        pub(crate) dimension: Option<String>,
        pub(crate) limit_value: Option<i64>,
        pub(crate) observed_value: Option<i64>,
        pub(crate) retry_after_ms: Option<i64>,
        pub(crate) failure_kind: Option<String>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_usage)]
    pub struct NewRequestDiagnosticUsageRow {
        pub(crate) event_id: i64,
        pub(crate) reason: String,
        pub(crate) affected_fields: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_billing)]
    pub struct NewRequestDiagnosticBillingRow {
        pub(crate) event_id: i64,
        pub(crate) reason: String,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_provider_key)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticProviderKeyRow {
        pub(crate) event_id: i64,
        pub(crate) selected: bool,
        pub(crate) strategy: String,
        pub(crate) eligible_count: i64,
        pub(crate) provider_key_id: Option<i64>,
        pub(crate) failure_kind: Option<String>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_patch_evaluation)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticPatchEvaluationRow {
        pub(crate) event_id: i64,
        pub(crate) source_id: i64,
        pub(crate) model_id: Option<i64>,
        pub(crate) suffix: Option<String>,
        pub(crate) suffix_truncated: Option<bool>,
        pub(crate) suffix_original_bytes: Option<i64>,
        pub(crate) executable: bool,
        pub(crate) relevant_layer_count: i64,
        pub(crate) applied_count: i64,
        pub(crate) overridden_count: i64,
        pub(crate) conflict_count: i64,
        pub(crate) failure_kind: Option<String>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_patch_layer)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticPatchLayerRow {
        pub(crate) event_id: i64,
        pub(crate) variant_id: i64,
        pub(crate) origin: String,
        pub(crate) status: String,
        pub(crate) rule_count: i64,
        pub(crate) enabled: bool,
        pub(crate) tombstone: bool,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_patch_rule)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticPatchRuleRow {
        pub(crate) event_id: i64,
        pub(crate) disposition: String,
        pub(crate) variant_id: i64,
        pub(crate) rule_id: i64,
        pub(crate) origin: String,
        pub(crate) placement: RequestPatchPlacement,
        pub(crate) target: String,
        pub(crate) target_truncated: bool,
        pub(crate) target_original_bytes: i64,
        pub(crate) action: RequestPatchOperation,
        pub(crate) application_order: Option<i64>,
        pub(crate) effective_rule_id: Option<i64>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_patch_conflict)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticPatchConflictRow {
        pub(crate) event_id: i64,
        pub(crate) lower_variant_id: i64,
        pub(crate) lower_rule_id: i64,
        pub(crate) lower_origin: String,
        pub(crate) higher_variant_id: i64,
        pub(crate) higher_rule_id: i64,
        pub(crate) higher_origin: String,
        pub(crate) placement: RequestPatchPlacement,
        pub(crate) lower_target: String,
        pub(crate) lower_target_truncated: bool,
        pub(crate) lower_target_original_bytes: i64,
        pub(crate) higher_target: String,
        pub(crate) higher_target_truncated: bool,
        pub(crate) higher_target_original_bytes: i64,
        pub(crate) target_relation: String,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_transform_segment)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticTransformSegmentRow {
        pub(crate) event_id: i64,
        pub(crate) segment: String,
        pub(crate) total_fact_count: i64,
        pub(crate) internal_retained_count: i64,
        pub(crate) internal_dropped_count: i64,
        pub(crate) issue_group_retained_count: i64,
        pub(crate) omitted_fatal_issue_fact_count: i64,
        pub(crate) omitted_reject_issue_fact_count: i64,
        pub(crate) omitted_major_loss_issue_fact_count: i64,
        pub(crate) omitted_observation_degraded_issue_fact_count: i64,
        pub(crate) omitted_minor_loss_issue_fact_count: i64,
        pub(crate) passthrough_count: i64,
        pub(crate) lossless_count: i64,
        pub(crate) controlled_loss_minor_count: i64,
        pub(crate) controlled_loss_major_count: i64,
        pub(crate) explicit_reject_count: i64,
        pub(crate) fatal_error_count: i64,
        pub(crate) observation_degraded_count: i64,
        pub(crate) highest_outcome: String,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_transform_issue)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticTransformIssueRow {
        pub(crate) event_id: i64,
        pub(crate) segment: String,
        pub(crate) phase: String,
        pub(crate) semantic_unit: String,
        pub(crate) outcome: String,
        pub(crate) action: String,
        pub(crate) reason_code: String,
        pub(crate) occurrence_count: i64,
        pub(crate) first_internal_sequence: i64,
        pub(crate) failure_origin: Option<String>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_diagnostic_truncation)]
    #[diesel(treat_none_as_default_value = false)]
    pub struct NewRequestDiagnosticTruncationRow {
        pub(crate) event_id: i64,
        pub(crate) event_limit: i64,
        pub(crate) observed: i64,
        pub(crate) recorded: i64,
        pub(crate) omitted: i64,
        pub(crate) omitted_applied: i64,
        pub(crate) omitted_overridden: i64,
        pub(crate) omitted_conflict: i64,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MappedRequestDiagnosticEvent {
    pub(crate) event: NewRequestDiagnosticEventRow,
    pub(crate) detail: MappedRequestDiagnosticDetail,
}

#[derive(Debug, Clone)]
pub(crate) enum MappedRequestDiagnosticDetail {
    Source(NewRequestDiagnosticSourceRow),
    Acl(NewRequestDiagnosticAclRow),
    Governance(NewRequestDiagnosticGovernanceRow),
    Usage(NewRequestDiagnosticUsageRow),
    Billing(NewRequestDiagnosticBillingRow),
    ProviderKey(NewRequestDiagnosticProviderKeyRow),
    PatchEvaluation(NewRequestDiagnosticPatchEvaluationRow),
    PatchLayer(NewRequestDiagnosticPatchLayerRow),
    PatchRule(NewRequestDiagnosticPatchRuleRow),
    PatchConflict(NewRequestDiagnosticPatchConflictRow),
    TransformSegment(NewRequestDiagnosticTransformSegmentRow),
    TransformIssue(NewRequestDiagnosticTransformIssueRow),
    Truncation(NewRequestDiagnosticTruncationRow),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RequestDiagnosticRowMappingError;

impl MappedRequestDiagnosticEvent {
    pub(crate) fn try_from_domain(
        event: &DiagnosticEventV3,
        request_record_id: i64,
    ) -> Result<Self, RequestDiagnosticRowMappingError> {
        let summary_original_bytes = i64::try_from(event.summary().original_bytes())
            .map_err(|_| RequestDiagnosticRowMappingError)?;
        let event_row = NewRequestDiagnosticEventRow {
            request_id: event.request_id().as_str().to_string(),
            request_record_id,
            sequence: i32::from(event.sequence()),
            scope: event.scope().as_str().to_string(),
            stage: event.stage(),
            kind: event.kind().as_str().to_string(),
            event_schema_version: i32::from(event.event_schema_version()),
            occurred_after_ms: event.occurred_after_ms(),
            summary: event.summary().value().to_string(),
            summary_truncated: event.summary().truncated(),
            summary_original_bytes,
        };
        let detail = map_detail(event.detail())?;
        Ok(Self {
            event: event_row,
            detail,
        })
    }

    pub(crate) fn set_request_record_id(&mut self, request_record_id: i64) {
        self.event.request_record_id = request_record_id;
    }
}

impl MappedRequestDiagnosticDetail {
    pub(crate) fn set_event_id(&mut self, event_id: i64) {
        match self {
            Self::Source(row) => row.event_id = event_id,
            Self::Acl(row) => row.event_id = event_id,
            Self::Governance(row) => row.event_id = event_id,
            Self::Usage(row) => row.event_id = event_id,
            Self::Billing(row) => row.event_id = event_id,
            Self::ProviderKey(row) => row.event_id = event_id,
            Self::PatchEvaluation(row) => row.event_id = event_id,
            Self::PatchLayer(row) => row.event_id = event_id,
            Self::PatchRule(row) => row.event_id = event_id,
            Self::PatchConflict(row) => row.event_id = event_id,
            Self::TransformSegment(row) => row.event_id = event_id,
            Self::TransformIssue(row) => row.event_id = event_id,
            Self::Truncation(row) => row.event_id = event_id,
        }
    }
}

fn map_detail(
    detail: &DiagnosticDetailV3,
) -> Result<MappedRequestDiagnosticDetail, RequestDiagnosticRowMappingError> {
    Ok(match detail {
        DiagnosticDetailV3::SourceSelected(detail) => {
            MappedRequestDiagnosticDetail::Source(NewRequestDiagnosticSourceRow {
                event_id: 0,
                selected: true,
                selection_mode: detail.mode.as_str().to_string(),
                downstream_protocol: detail.downstream_protocol,
                selection_reason: Some(detail.reason.as_str().to_string()),
                selection_failure: None,
                source_id: Some(detail.source_id),
                total_count: i64::from(detail.total_count),
                eligible_count: i64::from(detail.eligible_count),
                protocol_match_count: i64::from(detail.protocol_match_count),
            })
        }
        DiagnosticDetailV3::SourceSelectionFailed(detail) => {
            MappedRequestDiagnosticDetail::Source(NewRequestDiagnosticSourceRow {
                event_id: 0,
                selected: false,
                selection_mode: detail.mode.as_str().to_string(),
                downstream_protocol: detail.downstream_protocol,
                selection_reason: None,
                selection_failure: Some(detail.failure.as_str().to_string()),
                source_id: None,
                total_count: i64::from(detail.total_count),
                eligible_count: i64::from(detail.eligible_count),
                protocol_match_count: i64::from(detail.protocol_match_count),
            })
        }
        DiagnosticDetailV3::AclAllowed(detail) => map_acl(detail, true),
        DiagnosticDetailV3::AclDenied(detail) => map_acl(detail, false),
        DiagnosticDetailV3::GovernanceAdmitted => {
            MappedRequestDiagnosticDetail::Governance(NewRequestDiagnosticGovernanceRow {
                event_id: 0,
                decision: "ADMITTED".to_string(),
                dimension: None,
                limit_value: None,
                observed_value: None,
                retry_after_ms: None,
                failure_kind: None,
            })
        }
        DiagnosticDetailV3::GovernanceRejected(detail) => {
            MappedRequestDiagnosticDetail::Governance(NewRequestDiagnosticGovernanceRow {
                event_id: 0,
                decision: "REJECTED".to_string(),
                dimension: Some(detail.dimension.as_str().to_string()),
                limit_value: Some(detail.limit),
                observed_value: Some(detail.observed),
                retry_after_ms: detail.retry_after_ms,
                failure_kind: None,
            })
        }
        DiagnosticDetailV3::GovernanceFailed(detail) => {
            MappedRequestDiagnosticDetail::Governance(NewRequestDiagnosticGovernanceRow {
                event_id: 0,
                decision: "FAILED".to_string(),
                dimension: None,
                limit_value: None,
                observed_value: None,
                retry_after_ms: None,
                failure_kind: Some(detail.failure.as_str().to_string()),
            })
        }
        DiagnosticDetailV3::ProviderKeySelected(detail) => {
            MappedRequestDiagnosticDetail::ProviderKey(NewRequestDiagnosticProviderKeyRow {
                event_id: 0,
                selected: true,
                strategy: detail.strategy.as_str().to_string(),
                eligible_count: i64::from(detail.eligible_count),
                provider_key_id: Some(detail.provider_key_id),
                failure_kind: None,
            })
        }
        DiagnosticDetailV3::ProviderKeySelectionFailed(detail) => {
            MappedRequestDiagnosticDetail::ProviderKey(NewRequestDiagnosticProviderKeyRow {
                event_id: 0,
                selected: false,
                strategy: detail.strategy.as_str().to_string(),
                eligible_count: i64::from(detail.eligible_count),
                provider_key_id: None,
                failure_kind: Some(detail.failure.as_str().to_string()),
            })
        }
        DiagnosticDetailV3::PatchEvaluated(detail) => {
            let (suffix, suffix_truncated, suffix_original_bytes) = optional_text(&detail.suffix)?;
            MappedRequestDiagnosticDetail::PatchEvaluation(NewRequestDiagnosticPatchEvaluationRow {
                event_id: 0,
                source_id: detail.source_id,
                model_id: detail.model_id,
                suffix,
                suffix_truncated,
                suffix_original_bytes,
                executable: detail.executable,
                relevant_layer_count: i64::from(detail.relevant_layer_count),
                applied_count: i64::from(detail.applied_count),
                overridden_count: i64::from(detail.overridden_count),
                conflict_count: i64::from(detail.conflict_count),
                failure_kind: detail.failure.map(|value| value.as_str().to_string()),
            })
        }
        DiagnosticDetailV3::PatchLayer(detail) => {
            MappedRequestDiagnosticDetail::PatchLayer(NewRequestDiagnosticPatchLayerRow {
                event_id: 0,
                variant_id: detail.variant_id,
                origin: detail.origin.as_str().to_string(),
                status: detail.status.as_str().to_string(),
                rule_count: i64::from(detail.rule_count),
                enabled: detail.enabled,
                tombstone: detail.tombstone,
            })
        }
        DiagnosticDetailV3::PatchRuleApplied(detail) => {
            MappedRequestDiagnosticDetail::PatchRule(NewRequestDiagnosticPatchRuleRow {
                event_id: 0,
                disposition: "APPLIED".to_string(),
                variant_id: detail.variant_id,
                rule_id: detail.rule_id,
                origin: detail.origin.as_str().to_string(),
                placement: detail.placement,
                target: detail.target.value().to_string(),
                target_truncated: detail.target.truncated(),
                target_original_bytes: text_original_bytes(&detail.target)?,
                action: detail.action,
                application_order: Some(i64::from(detail.application_order)),
                effective_rule_id: None,
            })
        }
        DiagnosticDetailV3::PatchRuleOverridden(detail) => {
            MappedRequestDiagnosticDetail::PatchRule(NewRequestDiagnosticPatchRuleRow {
                event_id: 0,
                disposition: "OVERRIDDEN".to_string(),
                variant_id: detail.variant_id,
                rule_id: detail.rule_id,
                origin: detail.origin.as_str().to_string(),
                placement: detail.placement,
                target: detail.target.value().to_string(),
                target_truncated: detail.target.truncated(),
                target_original_bytes: text_original_bytes(&detail.target)?,
                action: detail.action,
                application_order: None,
                effective_rule_id: Some(detail.effective_rule_id),
            })
        }
        DiagnosticDetailV3::PatchConflict(detail) => {
            MappedRequestDiagnosticDetail::PatchConflict(NewRequestDiagnosticPatchConflictRow {
                event_id: 0,
                lower_variant_id: detail.lower_variant_id,
                lower_rule_id: detail.lower_rule_id,
                lower_origin: detail.lower_origin.as_str().to_string(),
                higher_variant_id: detail.higher_variant_id,
                higher_rule_id: detail.higher_rule_id,
                higher_origin: detail.higher_origin.as_str().to_string(),
                placement: detail.placement,
                lower_target: detail.lower_target.value().to_string(),
                lower_target_truncated: detail.lower_target.truncated(),
                lower_target_original_bytes: text_original_bytes(&detail.lower_target)?,
                higher_target: detail.higher_target.value().to_string(),
                higher_target_truncated: detail.higher_target.truncated(),
                higher_target_original_bytes: text_original_bytes(&detail.higher_target)?,
                target_relation: detail.target_relation.as_str().to_string(),
            })
        }
        DiagnosticDetailV3::TransformSegmentSummarized(detail) => {
            MappedRequestDiagnosticDetail::TransformSegment(
                NewRequestDiagnosticTransformSegmentRow {
                    event_id: 0,
                    segment: detail.segment.as_str().to_string(),
                    total_fact_count: count_i64(detail.total_fact_count)?,
                    internal_retained_count: i64::from(detail.internal_retained_count),
                    internal_dropped_count: count_i64(detail.internal_dropped_count)?,
                    issue_group_retained_count: i64::from(detail.issue_group_retained_count),
                    omitted_fatal_issue_fact_count: count_i64(
                        detail.omitted_fatal_issue_fact_count,
                    )?,
                    omitted_reject_issue_fact_count: count_i64(
                        detail.omitted_reject_issue_fact_count,
                    )?,
                    omitted_major_loss_issue_fact_count: count_i64(
                        detail.omitted_major_loss_issue_fact_count,
                    )?,
                    omitted_observation_degraded_issue_fact_count: count_i64(
                        detail.omitted_observation_degraded_issue_fact_count,
                    )?,
                    omitted_minor_loss_issue_fact_count: count_i64(
                        detail.omitted_minor_loss_issue_fact_count,
                    )?,
                    passthrough_count: count_i64(detail.passthrough_count)?,
                    lossless_count: count_i64(detail.lossless_count)?,
                    controlled_loss_minor_count: count_i64(detail.controlled_loss_minor_count)?,
                    controlled_loss_major_count: count_i64(detail.controlled_loss_major_count)?,
                    explicit_reject_count: count_i64(detail.explicit_reject_count)?,
                    fatal_error_count: count_i64(detail.fatal_error_count)?,
                    observation_degraded_count: count_i64(detail.observation_degraded_count)?,
                    highest_outcome: evidence_enum(detail.highest_outcome.as_str()),
                },
            )
        }
        DiagnosticDetailV3::TransformIssueGrouped(detail) => {
            MappedRequestDiagnosticDetail::TransformIssue(NewRequestDiagnosticTransformIssueRow {
                event_id: 0,
                segment: detail.segment.as_str().to_string(),
                phase: evidence_enum(detail.phase.as_str()),
                semantic_unit: evidence_enum(detail.semantic_unit.as_str()),
                outcome: evidence_enum(detail.outcome.as_str()),
                action: evidence_enum(detail.action.as_str()),
                reason_code: evidence_enum(detail.reason_code.as_str()),
                occurrence_count: count_i64(detail.occurrence_count)?,
                first_internal_sequence: count_i64(detail.first_internal_sequence)?,
                failure_origin: detail
                    .failure_origin
                    .map(|origin| evidence_enum(origin.as_str())),
            })
        }
        DiagnosticDetailV3::UsageObservationDegraded(detail) => {
            MappedRequestDiagnosticDetail::Usage(NewRequestDiagnosticUsageRow {
                event_id: 0,
                reason: detail.reason.as_str().to_string(),
                affected_fields: i64::from(detail.affected_fields.bits()),
            })
        }
        DiagnosticDetailV3::BillingDecision(detail) => {
            MappedRequestDiagnosticDetail::Billing(NewRequestDiagnosticBillingRow {
                event_id: 0,
                reason: detail.reason.as_str().to_string(),
            })
        }
        DiagnosticDetailV3::CollectionTruncated(detail) => {
            MappedRequestDiagnosticDetail::Truncation(NewRequestDiagnosticTruncationRow {
                event_id: 0,
                event_limit: i64::from(detail.limit),
                observed: i64::try_from(detail.observed)
                    .map_err(|_| RequestDiagnosticRowMappingError)?,
                recorded: i64::from(detail.recorded),
                omitted: i64::try_from(detail.omitted)
                    .map_err(|_| RequestDiagnosticRowMappingError)?,
                omitted_applied: i64::try_from(detail.omitted_applied)
                    .map_err(|_| RequestDiagnosticRowMappingError)?,
                omitted_overridden: i64::try_from(detail.omitted_overridden)
                    .map_err(|_| RequestDiagnosticRowMappingError)?,
                omitted_conflict: i64::try_from(detail.omitted_conflict)
                    .map_err(|_| RequestDiagnosticRowMappingError)?,
            })
        }
    })
}

fn count_i64(value: u64) -> Result<i64, RequestDiagnosticRowMappingError> {
    i64::try_from(value).map_err(|_| RequestDiagnosticRowMappingError)
}

fn evidence_enum(value: &str) -> String {
    value.to_ascii_uppercase()
}

fn map_acl(detail: &AclDecisionDetailV1, allowed: bool) -> MappedRequestDiagnosticDetail {
    MappedRequestDiagnosticDetail::Acl(NewRequestDiagnosticAclRow {
        event_id: 0,
        allowed,
        decision_origin: detail.origin.as_str().to_string(),
        effect: detail.effect.as_str().to_string(),
        rule_id: detail.rule_id,
        rule_scope: detail.rule_scope.map(|value| value.as_str().to_string()),
    })
}

fn optional_text(
    text: &Option<DiagnosticTextV1>,
) -> Result<(Option<String>, Option<bool>, Option<i64>), RequestDiagnosticRowMappingError> {
    let Some(text) = text else {
        return Ok((None, None, None));
    };
    Ok((
        Some(text.value().to_string()),
        Some(text.truncated()),
        Some(text_original_bytes(text)?),
    ))
}

fn text_original_bytes(text: &DiagnosticTextV1) -> Result<i64, RequestDiagnosticRowMappingError> {
    i64::try_from(text.original_bytes()).map_err(|_| RequestDiagnosticRowMappingError)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestDiagnosticRecordContext {
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) actual_response_mode: ActualResponseMode,
    pub(crate) upstream_protocol: Option<UpstreamProtocol>,
    pub(crate) upstream_http_status: Option<i32>,
    pub(crate) terminal_stage: ExecutionStage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestDiagnosticTimeline {
    pub(crate) request_id: String,
    pub(crate) record_context: RequestDiagnosticRecordContext,
    pub(crate) events: Vec<ReconstructedRequestDiagnosticEvent>,
    pub(crate) has_truncation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReconstructedRequestDiagnosticEvent {
    pub(crate) sequence: u16,
    pub(crate) scope: DiagnosticScopeV3,
    pub(crate) stage: ExecutionStage,
    pub(crate) event_schema_version: u16,
    pub(crate) occurred_after_ms: i64,
    pub(crate) summary: String,
    pub(crate) summary_truncated: bool,
    pub(crate) summary_original_bytes: u64,
    pub(crate) detail: DiagnosticDetailV3,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RequestDiagnosticDetailRows {
    pub(crate) sources: Vec<RequestDiagnosticSourceRow>,
    pub(crate) acls: Vec<RequestDiagnosticAclRow>,
    pub(crate) governance: Vec<RequestDiagnosticGovernanceRow>,
    pub(crate) usage: Vec<RequestDiagnosticUsageRow>,
    pub(crate) billing: Vec<RequestDiagnosticBillingRow>,
    pub(crate) provider_keys: Vec<RequestDiagnosticProviderKeyRow>,
    pub(crate) patch_evaluations: Vec<RequestDiagnosticPatchEvaluationRow>,
    pub(crate) patch_layers: Vec<RequestDiagnosticPatchLayerRow>,
    pub(crate) patch_rules: Vec<RequestDiagnosticPatchRuleRow>,
    pub(crate) patch_conflicts: Vec<RequestDiagnosticPatchConflictRow>,
    pub(crate) transform_segments: Vec<RequestDiagnosticTransformSegmentRow>,
    pub(crate) transform_issues: Vec<RequestDiagnosticTransformIssueRow>,
    pub(crate) truncations: Vec<RequestDiagnosticTruncationRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RequestDiagnosticReconstructionError {
    reason: &'static str,
}

impl RequestDiagnosticReconstructionError {
    pub(crate) const fn reason(self) -> &'static str {
        self.reason
    }
}

fn reconstruction_error(reason: &'static str) -> RequestDiagnosticReconstructionError {
    RequestDiagnosticReconstructionError { reason }
}

struct DetailMaps {
    sources: BTreeMap<i64, RequestDiagnosticSourceRow>,
    acls: BTreeMap<i64, RequestDiagnosticAclRow>,
    governance: BTreeMap<i64, RequestDiagnosticGovernanceRow>,
    usage: BTreeMap<i64, RequestDiagnosticUsageRow>,
    billing: BTreeMap<i64, RequestDiagnosticBillingRow>,
    provider_keys: BTreeMap<i64, RequestDiagnosticProviderKeyRow>,
    patch_evaluations: BTreeMap<i64, RequestDiagnosticPatchEvaluationRow>,
    patch_layers: BTreeMap<i64, RequestDiagnosticPatchLayerRow>,
    patch_rules: BTreeMap<i64, RequestDiagnosticPatchRuleRow>,
    patch_conflicts: BTreeMap<i64, RequestDiagnosticPatchConflictRow>,
    transform_segments: BTreeMap<i64, RequestDiagnosticTransformSegmentRow>,
    transform_issues: BTreeMap<i64, RequestDiagnosticTransformIssueRow>,
    truncations: BTreeMap<i64, RequestDiagnosticTruncationRow>,
}

impl DetailMaps {
    fn try_new(
        rows: RequestDiagnosticDetailRows,
    ) -> Result<Self, RequestDiagnosticReconstructionError> {
        Ok(Self {
            sources: unique_rows(rows.sources, |row| row.event_id)?,
            acls: unique_rows(rows.acls, |row| row.event_id)?,
            governance: unique_rows(rows.governance, |row| row.event_id)?,
            usage: unique_rows(rows.usage, |row| row.event_id)?,
            billing: unique_rows(rows.billing, |row| row.event_id)?,
            provider_keys: unique_rows(rows.provider_keys, |row| row.event_id)?,
            patch_evaluations: unique_rows(rows.patch_evaluations, |row| row.event_id)?,
            patch_layers: unique_rows(rows.patch_layers, |row| row.event_id)?,
            patch_rules: unique_rows(rows.patch_rules, |row| row.event_id)?,
            patch_conflicts: unique_rows(rows.patch_conflicts, |row| row.event_id)?,
            transform_segments: unique_rows(rows.transform_segments, |row| row.event_id)?,
            transform_issues: unique_rows(rows.transform_issues, |row| row.event_id)?,
            truncations: unique_rows(rows.truncations, |row| row.event_id)?,
        })
    }

    fn is_empty(&self) -> bool {
        self.sources.is_empty()
            && self.acls.is_empty()
            && self.governance.is_empty()
            && self.usage.is_empty()
            && self.billing.is_empty()
            && self.provider_keys.is_empty()
            && self.patch_evaluations.is_empty()
            && self.patch_layers.is_empty()
            && self.patch_rules.is_empty()
            && self.patch_conflicts.is_empty()
            && self.transform_segments.is_empty()
            && self.transform_issues.is_empty()
            && self.truncations.is_empty()
    }
}

fn unique_rows<T>(
    rows: Vec<T>,
    event_id: impl Fn(&T) -> i64,
) -> Result<BTreeMap<i64, T>, RequestDiagnosticReconstructionError> {
    let mut result = BTreeMap::new();
    for row in rows {
        if result.insert(event_id(&row), row).is_some() {
            return Err(reconstruction_error("duplicate detail row"));
        }
    }
    Ok(result)
}

pub(crate) fn reconstruct_request_diagnostics(
    request_id: String,
    record_context: RequestDiagnosticRecordContext,
    events: Vec<RequestDiagnosticEventRow>,
    rows: RequestDiagnosticDetailRows,
) -> Result<RequestDiagnosticTimeline, RequestDiagnosticReconstructionError> {
    if events.len() > MAX_DIAGNOSTIC_EVENTS_V3 {
        return Err(reconstruction_error("event count exceeds the sealed limit"));
    }
    let mut details = DetailMaps::try_new(rows)?;
    let mut reconstructed = Vec::with_capacity(events.len());
    let mut has_truncation = false;

    for (index, event) in events.into_iter().enumerate() {
        let expected_sequence = index + 1;
        if event.request_id != request_id
            || event.event_id <= 0
            || event.request_record_id <= 0
            || usize::try_from(event.sequence).ok() != Some(expected_sequence)
            || event.event_schema_version != i32::from(DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3)
            || event.occurred_after_ms < 0
        {
            return Err(reconstruction_error("invalid event identity or ordering"));
        }
        let scope = parse_scope(&event.scope)?;
        validate_summary(
            &event.summary,
            event.summary_truncated,
            event.summary_original_bytes,
        )?;
        let detail = reconstruct_detail(event.event_id, &event.kind, &mut details)?;
        detail
            .validate()
            .map_err(|_| reconstruction_error("invalid typed detail"))?;
        if detail.kind().as_str() != event.kind || detail.scope() != scope {
            return Err(reconstruction_error(
                "event kind or scope does not match detail",
            ));
        }
        let canonical_summary = detail.summary();
        if canonical_summary.value() != event.summary
            || canonical_summary.truncated() != event.summary_truncated
            || i64::try_from(canonical_summary.original_bytes()).ok()
                != Some(event.summary_original_bytes)
        {
            return Err(reconstruction_error(
                "event summary does not match the sealed detail",
            ));
        }
        has_truncation |= matches!(detail, DiagnosticDetailV3::CollectionTruncated(_));
        reconstructed.push(ReconstructedRequestDiagnosticEvent {
            sequence: u16::try_from(event.sequence)
                .map_err(|_| reconstruction_error("invalid event sequence"))?,
            scope,
            stage: event.stage,
            event_schema_version: u16::try_from(event.event_schema_version)
                .map_err(|_| reconstruction_error("invalid event schema version"))?,
            occurred_after_ms: event.occurred_after_ms,
            summary: event.summary,
            summary_truncated: event.summary_truncated,
            summary_original_bytes: u64::try_from(event.summary_original_bytes)
                .map_err(|_| reconstruction_error("invalid summary byte count"))?,
            detail,
        });
    }

    if !details.is_empty() {
        return Err(reconstruction_error("orphan or wrong-family detail row"));
    }
    Ok(RequestDiagnosticTimeline {
        request_id,
        record_context,
        events: reconstructed,
        has_truncation,
    })
}

fn validate_summary(
    value: &str,
    truncated: bool,
    original_bytes: i64,
) -> Result<(), RequestDiagnosticReconstructionError> {
    let original_bytes = usize::try_from(original_bytes)
        .map_err(|_| reconstruction_error("invalid summary byte count"))?;
    let value_bytes = value.len();
    if value_bytes > MAX_DIAGNOSTIC_SUMMARY_BYTES_V1
        || (!truncated && original_bytes != value_bytes)
        || (truncated
            && (original_bytes <= MAX_DIAGNOSTIC_SUMMARY_BYTES_V1
                || value_bytes < MAX_DIAGNOSTIC_SUMMARY_BYTES_V1.saturating_sub(3)))
    {
        return Err(reconstruction_error("invalid summary truncation metadata"));
    }
    Ok(())
}

fn reconstruct_detail(
    event_id: i64,
    kind: &str,
    rows: &mut DetailMaps,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    match kind {
        "SOURCE_SELECTED" | "SOURCE_SELECTION_FAILED" => {
            reconstruct_source(take(&mut rows.sources, event_id)?)
        }
        "ACL_ALLOWED" | "ACL_DENIED" => reconstruct_acl(take(&mut rows.acls, event_id)?),
        "GOVERNANCE_ADMITTED" | "GOVERNANCE_REJECTED" | "GOVERNANCE_FAILED" => {
            reconstruct_governance(take(&mut rows.governance, event_id)?)
        }
        "PROVIDER_KEY_SELECTED" | "PROVIDER_KEY_SELECTION_FAILED" => {
            reconstruct_provider_key(take(&mut rows.provider_keys, event_id)?)
        }
        "PATCH_EVALUATED" => {
            reconstruct_patch_evaluation(take(&mut rows.patch_evaluations, event_id)?)
        }
        "PATCH_LAYER" => reconstruct_patch_layer(take(&mut rows.patch_layers, event_id)?),
        "PATCH_RULE_APPLIED" | "PATCH_RULE_OVERRIDDEN" => {
            reconstruct_patch_rule(take(&mut rows.patch_rules, event_id)?)
        }
        "PATCH_CONFLICT" => reconstruct_patch_conflict(take(&mut rows.patch_conflicts, event_id)?),
        "TRANSFORM_SEGMENT_SUMMARIZED" => {
            reconstruct_transform_segment(take(&mut rows.transform_segments, event_id)?)
        }
        "TRANSFORM_ISSUE_GROUPED" => {
            reconstruct_transform_issue(take(&mut rows.transform_issues, event_id)?)
        }
        "USAGE_OBSERVATION_DEGRADED" => reconstruct_usage(take(&mut rows.usage, event_id)?),
        "BILLING_DECISION" => reconstruct_billing(take(&mut rows.billing, event_id)?),
        "COLLECTION_TRUNCATED" => reconstruct_truncation(take(&mut rows.truncations, event_id)?),
        _ => Err(reconstruction_error("unknown event kind")),
    }
}

fn take<T>(
    rows: &mut BTreeMap<i64, T>,
    event_id: i64,
) -> Result<T, RequestDiagnosticReconstructionError> {
    rows.remove(&event_id)
        .ok_or_else(|| reconstruction_error("missing detail row"))
}

fn reconstruct_source(
    row: RequestDiagnosticSourceRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    let mode = parse_source_mode(&row.selection_mode)?;
    let total_count = u32_value(row.total_count)?;
    let eligible_count = u32_value(row.eligible_count)?;
    let protocol_match_count = u32_value(row.protocol_match_count)?;
    if row.selected {
        if row.selection_failure.is_some() {
            return Err(reconstruction_error("invalid Source success fields"));
        }
        Ok(DiagnosticDetailV3::SourceSelected(SourceSelectedDetailV1 {
            mode,
            downstream_protocol: row.downstream_protocol,
            reason: parse_source_reason(&required(row.selection_reason)?)?,
            source_id: required(row.source_id)?,
            total_count,
            eligible_count,
            protocol_match_count,
        }))
    } else {
        if row.selection_reason.is_some() || row.source_id.is_some() {
            return Err(reconstruction_error("invalid Source failure fields"));
        }
        Ok(DiagnosticDetailV3::SourceSelectionFailed(
            SourceSelectionFailedDetailV1 {
                mode,
                downstream_protocol: row.downstream_protocol,
                failure: parse_source_failure(&required(row.selection_failure)?)?,
                total_count,
                eligible_count,
                protocol_match_count,
            },
        ))
    }
}

fn reconstruct_acl(
    row: RequestDiagnosticAclRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    let detail = AclDecisionDetailV1 {
        origin: parse_acl_origin(&row.decision_origin)?,
        effect: parse_acl_effect(&row.effect)?,
        rule_id: row.rule_id,
        rule_scope: row.rule_scope.as_deref().map(parse_acl_scope).transpose()?,
    };
    Ok(if row.allowed {
        DiagnosticDetailV3::AclAllowed(detail)
    } else {
        DiagnosticDetailV3::AclDenied(detail)
    })
}

fn reconstruct_governance(
    row: RequestDiagnosticGovernanceRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    match row.decision.as_str() {
        "ADMITTED"
            if row.dimension.is_none()
                && row.limit_value.is_none()
                && row.observed_value.is_none()
                && row.retry_after_ms.is_none()
                && row.failure_kind.is_none() =>
        {
            Ok(DiagnosticDetailV3::GovernanceAdmitted)
        }
        "REJECTED" if row.failure_kind.is_none() => Ok(DiagnosticDetailV3::GovernanceRejected(
            GovernanceRejectedDetailV1 {
                dimension: parse_governance_dimension(&required(row.dimension)?)?,
                limit: required(row.limit_value)?,
                observed: required(row.observed_value)?,
                retry_after_ms: row.retry_after_ms,
            },
        )),
        "FAILED"
            if row.dimension.is_none()
                && row.limit_value.is_none()
                && row.observed_value.is_none()
                && row.retry_after_ms.is_none() =>
        {
            Ok(DiagnosticDetailV3::GovernanceFailed(
                GovernanceFailedDetailV1 {
                    failure: parse_governance_failure(&required(row.failure_kind)?)?,
                },
            ))
        }
        _ => Err(reconstruction_error("invalid Governance outcome fields")),
    }
}

fn reconstruct_provider_key(
    row: RequestDiagnosticProviderKeyRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    let strategy = parse_provider_key_strategy(&row.strategy)?;
    let eligible_count = u32_value(row.eligible_count)?;
    if row.selected {
        if row.failure_kind.is_some() {
            return Err(reconstruction_error("invalid Provider Key success fields"));
        }
        Ok(DiagnosticDetailV3::ProviderKeySelected(
            ProviderKeySelectedDetailV1 {
                strategy,
                eligible_count,
                provider_key_id: required(row.provider_key_id)?,
            },
        ))
    } else {
        if row.provider_key_id.is_some() {
            return Err(reconstruction_error("invalid Provider Key failure fields"));
        }
        Ok(DiagnosticDetailV3::ProviderKeySelectionFailed(
            ProviderKeySelectionFailedDetailV1 {
                strategy,
                eligible_count,
                failure: parse_provider_key_failure(&required(row.failure_kind)?)?,
            },
        ))
    }
}

fn reconstruct_patch_evaluation(
    row: RequestDiagnosticPatchEvaluationRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    let suffix =
        optional_diagnostic_text(row.suffix, row.suffix_truncated, row.suffix_original_bytes)?;
    Ok(DiagnosticDetailV3::PatchEvaluated(PatchEvaluatedDetailV1 {
        source_id: row.source_id,
        model_id: row.model_id,
        suffix,
        executable: row.executable,
        relevant_layer_count: u32_value(row.relevant_layer_count)?,
        applied_count: u32_value(row.applied_count)?,
        overridden_count: u32_value(row.overridden_count)?,
        conflict_count: u32_value(row.conflict_count)?,
        failure: row
            .failure_kind
            .as_deref()
            .map(parse_patch_failure)
            .transpose()?,
    }))
}

fn reconstruct_patch_layer(
    row: RequestDiagnosticPatchLayerRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    Ok(DiagnosticDetailV3::PatchLayer(PatchLayerDetailV1 {
        variant_id: row.variant_id,
        origin: parse_patch_origin(&row.origin)?,
        status: parse_patch_layer_status(&row.status)?,
        rule_count: u32_value(row.rule_count)?,
        enabled: row.enabled,
        tombstone: row.tombstone,
    }))
}

fn reconstruct_patch_rule(
    row: RequestDiagnosticPatchRuleRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    let target = diagnostic_text(row.target, row.target_truncated, row.target_original_bytes)?;
    let origin = parse_patch_origin(&row.origin)?;
    match row.disposition.as_str() {
        "APPLIED" if row.effective_rule_id.is_none() => Ok(DiagnosticDetailV3::PatchRuleApplied(
            PatchRuleAppliedDetailV1 {
                variant_id: row.variant_id,
                rule_id: row.rule_id,
                origin,
                placement: row.placement,
                target,
                action: row.action,
                application_order: u32_value(required(row.application_order)?)?,
            },
        )),
        "OVERRIDDEN" if row.application_order.is_none() => Ok(
            DiagnosticDetailV3::PatchRuleOverridden(PatchRuleOverriddenDetailV1 {
                variant_id: row.variant_id,
                rule_id: row.rule_id,
                origin,
                placement: row.placement,
                target,
                action: row.action,
                effective_rule_id: required(row.effective_rule_id)?,
            }),
        ),
        _ => Err(reconstruction_error(
            "invalid Patch rule disposition fields",
        )),
    }
}

fn reconstruct_patch_conflict(
    row: RequestDiagnosticPatchConflictRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    Ok(DiagnosticDetailV3::PatchConflict(PatchConflictDetailV1 {
        lower_variant_id: row.lower_variant_id,
        lower_rule_id: row.lower_rule_id,
        lower_origin: parse_patch_origin(&row.lower_origin)?,
        higher_variant_id: row.higher_variant_id,
        higher_rule_id: row.higher_rule_id,
        higher_origin: parse_patch_origin(&row.higher_origin)?,
        placement: row.placement,
        lower_target: diagnostic_text(
            row.lower_target,
            row.lower_target_truncated,
            row.lower_target_original_bytes,
        )?,
        higher_target: diagnostic_text(
            row.higher_target,
            row.higher_target_truncated,
            row.higher_target_original_bytes,
        )?,
        target_relation: parse_patch_target_relation(&row.target_relation)?,
    }))
}

fn reconstruct_transform_segment(
    row: RequestDiagnosticTransformSegmentRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    Ok(DiagnosticDetailV3::TransformSegmentSummarized(
        TransformSegmentSummaryDetailV3 {
            segment: parse_transform_segment(&row.segment)?,
            total_fact_count: u64_value(row.total_fact_count)?,
            internal_retained_count: u32_value(row.internal_retained_count)?,
            internal_dropped_count: u64_value(row.internal_dropped_count)?,
            issue_group_retained_count: u32_value(row.issue_group_retained_count)?,
            omitted_fatal_issue_fact_count: u64_value(row.omitted_fatal_issue_fact_count)?,
            omitted_reject_issue_fact_count: u64_value(row.omitted_reject_issue_fact_count)?,
            omitted_major_loss_issue_fact_count: u64_value(
                row.omitted_major_loss_issue_fact_count,
            )?,
            omitted_observation_degraded_issue_fact_count: u64_value(
                row.omitted_observation_degraded_issue_fact_count,
            )?,
            omitted_minor_loss_issue_fact_count: u64_value(
                row.omitted_minor_loss_issue_fact_count,
            )?,
            passthrough_count: u64_value(row.passthrough_count)?,
            lossless_count: u64_value(row.lossless_count)?,
            controlled_loss_minor_count: u64_value(row.controlled_loss_minor_count)?,
            controlled_loss_major_count: u64_value(row.controlled_loss_major_count)?,
            explicit_reject_count: u64_value(row.explicit_reject_count)?,
            fatal_error_count: u64_value(row.fatal_error_count)?,
            observation_degraded_count: u64_value(row.observation_degraded_count)?,
            highest_outcome: parse_transform_enum(&row.highest_outcome)?,
        },
    ))
}

fn reconstruct_transform_issue(
    row: RequestDiagnosticTransformIssueRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    Ok(DiagnosticDetailV3::TransformIssueGrouped(
        TransformIssueDetailV3 {
            segment: parse_transform_segment(&row.segment)?,
            phase: parse_transform_enum(&row.phase)?,
            semantic_unit: parse_transform_enum(&row.semantic_unit)?,
            outcome: parse_transform_enum(&row.outcome)?,
            action: parse_transform_enum(&row.action)?,
            reason_code: parse_transform_enum(&row.reason_code)?,
            occurrence_count: u64_value(row.occurrence_count)?,
            first_internal_sequence: u64_value(row.first_internal_sequence)?,
            failure_origin: row
                .failure_origin
                .as_deref()
                .map(parse_transform_enum::<TransformFailureOrigin>)
                .transpose()?,
        },
    ))
}

fn reconstruct_usage(
    row: RequestDiagnosticUsageRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    let affected_fields = u16::try_from(row.affected_fields)
        .ok()
        .and_then(|bits| UsageFieldSet::try_from_bits(bits).ok())
        .ok_or_else(|| reconstruction_error("invalid Usage affected field mask"))?;
    Ok(DiagnosticDetailV3::UsageObservationDegraded(
        UsageObservationDegradedDetailV1 {
            reason: parse_usage_reason(&row.reason)?,
            affected_fields,
        },
    ))
}

fn reconstruct_billing(
    row: RequestDiagnosticBillingRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    Ok(DiagnosticDetailV3::BillingDecision(
        BillingDecisionDetailV1 {
            reason: parse_billing_reason(&row.reason)?,
        },
    ))
}

fn reconstruct_truncation(
    row: RequestDiagnosticTruncationRow,
) -> Result<DiagnosticDetailV3, RequestDiagnosticReconstructionError> {
    Ok(DiagnosticDetailV3::CollectionTruncated(
        CollectionTruncatedDetailV1 {
            limit: u32_value(row.event_limit)?,
            observed: u64_value(row.observed)?,
            recorded: u32_value(row.recorded)?,
            omitted: u64_value(row.omitted)?,
            omitted_applied: u64_value(row.omitted_applied)?,
            omitted_overridden: u64_value(row.omitted_overridden)?,
            omitted_conflict: u64_value(row.omitted_conflict)?,
        },
    ))
}

fn optional_diagnostic_text(
    value: Option<String>,
    truncated: Option<bool>,
    original_bytes: Option<i64>,
) -> Result<Option<DiagnosticTextV1>, RequestDiagnosticReconstructionError> {
    match (value, truncated, original_bytes) {
        (None, None, None) => Ok(None),
        (Some(value), Some(truncated), Some(original_bytes)) => {
            diagnostic_text(value, truncated, original_bytes).map(Some)
        }
        _ => Err(reconstruction_error("incomplete diagnostic text metadata")),
    }
}

fn diagnostic_text(
    value: String,
    truncated: bool,
    original_bytes: i64,
) -> Result<DiagnosticTextV1, RequestDiagnosticReconstructionError> {
    DiagnosticTextV1::try_from_persisted_parts(
        value,
        truncated,
        usize::try_from(original_bytes)
            .map_err(|_| reconstruction_error("invalid diagnostic text byte count"))?,
    )
    .map_err(|_| reconstruction_error("invalid diagnostic text metadata"))
}

fn required<T>(value: Option<T>) -> Result<T, RequestDiagnosticReconstructionError> {
    value.ok_or_else(|| reconstruction_error("required detail field is missing"))
}

fn u32_value(value: i64) -> Result<u32, RequestDiagnosticReconstructionError> {
    u32::try_from(value).map_err(|_| reconstruction_error("detail count is outside u32"))
}

fn u64_value(value: i64) -> Result<u64, RequestDiagnosticReconstructionError> {
    u64::try_from(value).map_err(|_| reconstruction_error("detail count is negative"))
}

fn parse_transform_enum<T: std::str::FromStr>(
    value: &str,
) -> Result<T, RequestDiagnosticReconstructionError> {
    value
        .parse()
        .map_err(|_| reconstruction_error("unknown Transform detail enum value"))
}

macro_rules! parse_enum {
    ($name:ident, $type:ty, { $($value:literal => $variant:path),+ $(,)? }) => {
        fn $name(value: &str) -> Result<$type, RequestDiagnosticReconstructionError> {
            match value {
                $( $value => Ok($variant), )+
                _ => Err(reconstruction_error("unknown typed detail enum value")),
            }
        }
    };
}

parse_enum!(parse_scope, DiagnosticScopeV3, {
    "SOURCE" => DiagnosticScopeV3::Source,
    "API_KEY_ACL" => DiagnosticScopeV3::ApiKeyAcl,
    "API_KEY_GOVERNANCE" => DiagnosticScopeV3::ApiKeyGovernance,
    "PROVIDER_KEY" => DiagnosticScopeV3::ProviderKey,
    "REQUEST_PATCH" => DiagnosticScopeV3::RequestPatch,
    "TRANSFORM" => DiagnosticScopeV3::Transform,
    "USAGE" => DiagnosticScopeV3::Usage,
    "BILLING" => DiagnosticScopeV3::Billing,
    "EVIDENCE" => DiagnosticScopeV3::Evidence,
});
parse_enum!(parse_usage_reason, UsageIssueReason, {
    "EXPECTED_FIELD_MISSING" => UsageIssueReason::ExpectedFieldMissing,
    "MALFORMED_VALUE" => UsageIssueReason::MalformedValue,
    "ARITHMETIC_OVERFLOW" => UsageIssueReason::ArithmeticOverflow,
    "COMPONENT_CONFLICT" => UsageIssueReason::ComponentConflict,
    "SNAPSHOT_REGRESSION" => UsageIssueReason::SnapshotRegression,
    "TERMINAL_USAGE_NOT_OBSERVED" => UsageIssueReason::TerminalUsageNotObserved,
});
parse_enum!(parse_billing_reason, BillingDiagnosticReasonV1, {
    "MODEL_FREE" => BillingDiagnosticReasonV1::ModelFree,
    "RATE_CARD_NOT_READY" => BillingDiagnosticReasonV1::RateCardNotReady,
    "FX_RATE_MISSING" => BillingDiagnosticReasonV1::FxRateMissing,
    "FX_PAIR_MISSING" => BillingDiagnosticReasonV1::FxPairMissing,
    "CREDIT_BALANCE_EXHAUSTED" => BillingDiagnosticReasonV1::CreditBalanceExhausted,
    "CREDIT_STATE_UNAVAILABLE" => BillingDiagnosticReasonV1::CreditStateUnavailable,
    "SETTLEMENT_UNKNOWN" => BillingDiagnosticReasonV1::SettlementUnknown,
});
parse_enum!(parse_transform_segment, TransformSegmentV3, {
    "REQUEST" => TransformSegmentV3::Request,
    "NON_STREAM_RESPONSE" => TransformSegmentV3::NonStreamResponse,
    "STREAM_RESPONSE" => TransformSegmentV3::StreamResponse,
});
parse_enum!(parse_source_mode, SourceSelectionModeV1, {
    "INHERIT_ALL" => SourceSelectionModeV1::InheritAll,
    "EXPLICIT" => SourceSelectionModeV1::Explicit,
});
parse_enum!(parse_source_reason, SourceSelectionReasonV1, {
    "PROTOCOL_MATCH" => SourceSelectionReasonV1::ProtocolMatch,
    "PROVIDER_DEFAULT_TRANSFORM" => SourceSelectionReasonV1::ProviderDefaultTransform,
    "MODEL_DEFAULT_TRANSFORM" => SourceSelectionReasonV1::ModelDefaultTransform,
});
parse_enum!(parse_source_failure, SourceSelectionFailureV1, {
    "INVALID_MODE_BINDING_STATE" => SourceSelectionFailureV1::InvalidModeBindingState,
    "BINDING_PROVIDER_MISMATCH" => SourceSelectionFailureV1::BindingProviderMismatch,
    "BINDING_SOURCE_MISSING" => SourceSelectionFailureV1::BindingSourceMissing,
    "DUPLICATE_SOURCE" => SourceSelectionFailureV1::DuplicateSource,
    "DUPLICATE_DEFAULT" => SourceSelectionFailureV1::DuplicateDefault,
    "EXPLICIT_EMPTY" => SourceSelectionFailureV1::ExplicitEmpty,
    "NO_ENABLED_SOURCE" => SourceSelectionFailureV1::NoEnabledSource,
    "NO_PROTOCOL_MATCH" => SourceSelectionFailureV1::NoProtocolMatch,
    "PROVIDER_DEFAULT_MISSING" => SourceSelectionFailureV1::ProviderDefaultMissing,
    "PROVIDER_DEFAULT_UNAVAILABLE" => SourceSelectionFailureV1::ProviderDefaultUnavailable,
    "MODEL_DEFAULT_MISSING" => SourceSelectionFailureV1::ModelDefaultMissing,
    "MODEL_DEFAULT_UNAVAILABLE" => SourceSelectionFailureV1::ModelDefaultUnavailable,
});
parse_enum!(parse_acl_origin, AclDecisionOriginV1, {
    "RULE" => AclDecisionOriginV1::Rule,
    "DEFAULT" => AclDecisionOriginV1::Default,
});
parse_enum!(parse_acl_effect, AclEffectV1, {
    "ALLOW" => AclEffectV1::Allow,
    "DENY" => AclEffectV1::Deny,
});
parse_enum!(parse_acl_scope, AclRuleScopeV1, {
    "PROVIDER" => AclRuleScopeV1::Provider,
    "MODEL" => AclRuleScopeV1::Model,
});
parse_enum!(parse_governance_dimension, GovernanceDimensionV1, {
    "RPM" => GovernanceDimensionV1::Rpm,
    "CONCURRENCY" => GovernanceDimensionV1::Concurrency,
    "DAILY_REQUESTS" => GovernanceDimensionV1::DailyRequests,
    "DAILY_TOKENS" => GovernanceDimensionV1::DailyTokens,
    "MONTHLY_TOKENS" => GovernanceDimensionV1::MonthlyTokens,
});
parse_enum!(parse_governance_failure, GovernanceFailureKindV1, {
    "RUNTIME_STATE_UNAVAILABLE" => GovernanceFailureKindV1::RuntimeStateUnavailable,
});
parse_enum!(parse_provider_key_strategy, ProviderKeySelectionStrategyV1, {
    "QUEUE" => ProviderKeySelectionStrategyV1::Queue,
    "RANDOM" => ProviderKeySelectionStrategyV1::Random,
});
parse_enum!(parse_provider_key_failure, ProviderKeySelectionFailureV1, {
    "NO_ENABLED_KEY" => ProviderKeySelectionFailureV1::NoEnabledKey,
    "RUNTIME_STATE_UNAVAILABLE" => ProviderKeySelectionFailureV1::RuntimeStateUnavailable,
});
parse_enum!(parse_patch_origin, PatchVariantOriginV1, {
    "SOURCE_BASE" => PatchVariantOriginV1::SourceBase,
    "MODEL_BASE" => PatchVariantOriginV1::ModelBase,
    "SOURCE_SUFFIX" => PatchVariantOriginV1::SourceSuffix,
    "MODEL_SUFFIX" => PatchVariantOriginV1::ModelSuffix,
});
parse_enum!(parse_patch_failure, PatchEvaluationFailureKindV1, {
    "CONFLICT" => PatchEvaluationFailureKindV1::Conflict,
    "INVALID_CONFIGURATION" => PatchEvaluationFailureKindV1::InvalidConfiguration,
});
parse_enum!(parse_patch_layer_status, PatchLayerStatusV1, {
    "EFFECTIVE" => PatchLayerStatusV1::Effective,
    "OVERRIDDEN" => PatchLayerStatusV1::Overridden,
    "CONFLICTED" => PatchLayerStatusV1::Conflicted,
    "MASKED" => PatchLayerStatusV1::Masked,
    "DORMANT" => PatchLayerStatusV1::Dormant,
});
parse_enum!(parse_patch_target_relation, PatchTargetRelationV1, {
    "EQUAL" => PatchTargetRelationV1::Equal,
    "LOWER_ANCESTOR_OF_HIGHER" => PatchTargetRelationV1::LowerAncestorOfHigher,
    "LOWER_DESCENDANT_OF_HIGHER" => PatchTargetRelationV1::LowerDescendantOfHigher,
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::transform::{
        TransformAction, TransformOutcomeKind, TransformPhase, TransformReasonCode,
        TransformSemanticUnit,
    };

    #[test]
    fn transform_segment_all_typed_fields_round_trip_through_relational_row() {
        let detail =
            DiagnosticDetailV3::TransformSegmentSummarized(TransformSegmentSummaryDetailV3 {
                segment: TransformSegmentV3::StreamResponse,
                total_fact_count: 7,
                internal_retained_count: 2,
                internal_dropped_count: 5,
                issue_group_retained_count: 1,
                omitted_fatal_issue_fact_count: 11,
                omitted_reject_issue_fact_count: 12,
                omitted_major_loss_issue_fact_count: 13,
                omitted_observation_degraded_issue_fact_count: 14,
                omitted_minor_loss_issue_fact_count: 15,
                passthrough_count: 1,
                lossless_count: 1,
                controlled_loss_minor_count: 1,
                controlled_loss_major_count: 1,
                explicit_reject_count: 1,
                fatal_error_count: 1,
                observation_degraded_count: 1,
                highest_outcome: TransformOutcomeKind::FatalError,
            });
        let MappedRequestDiagnosticDetail::TransformSegment(row) =
            map_detail(&detail).expect("valid Transform segment should map")
        else {
            panic!("Transform segment mapped to the wrong relational family");
        };
        let persisted = RequestDiagnosticTransformSegmentRow {
            event_id: 41,
            segment: row.segment,
            total_fact_count: row.total_fact_count,
            internal_retained_count: row.internal_retained_count,
            internal_dropped_count: row.internal_dropped_count,
            issue_group_retained_count: row.issue_group_retained_count,
            omitted_fatal_issue_fact_count: row.omitted_fatal_issue_fact_count,
            omitted_reject_issue_fact_count: row.omitted_reject_issue_fact_count,
            omitted_major_loss_issue_fact_count: row.omitted_major_loss_issue_fact_count,
            omitted_observation_degraded_issue_fact_count: row
                .omitted_observation_degraded_issue_fact_count,
            omitted_minor_loss_issue_fact_count: row.omitted_minor_loss_issue_fact_count,
            passthrough_count: row.passthrough_count,
            lossless_count: row.lossless_count,
            controlled_loss_minor_count: row.controlled_loss_minor_count,
            controlled_loss_major_count: row.controlled_loss_major_count,
            explicit_reject_count: row.explicit_reject_count,
            fatal_error_count: row.fatal_error_count,
            observation_degraded_count: row.observation_degraded_count,
            highest_outcome: row.highest_outcome,
        };
        assert_eq!(reconstruct_transform_segment(persisted).unwrap(), detail);
    }

    #[test]
    fn transform_issue_all_typed_fields_round_trip_and_unknown_enum_fails_closed() {
        let detail = DiagnosticDetailV3::TransformIssueGrouped(TransformIssueDetailV3 {
            segment: TransformSegmentV3::Request,
            phase: TransformPhase::RequestDecode,
            semantic_unit: TransformSemanticUnit::ToolDefinitions,
            outcome: TransformOutcomeKind::ExplicitReject,
            action: TransformAction::Reject,
            reason_code: TransformReasonCode::UnsupportedToolDefinitions,
            occurrence_count: 3,
            first_internal_sequence: 9,
            failure_origin: Some(TransformFailureOrigin::DownstreamInput),
        });
        let MappedRequestDiagnosticDetail::TransformIssue(row) =
            map_detail(&detail).expect("valid Transform Issue should map")
        else {
            panic!("Transform Issue mapped to the wrong relational family");
        };
        let persisted = RequestDiagnosticTransformIssueRow {
            event_id: 42,
            segment: row.segment,
            phase: row.phase,
            semantic_unit: row.semantic_unit,
            outcome: row.outcome,
            action: row.action,
            reason_code: row.reason_code,
            occurrence_count: row.occurrence_count,
            first_internal_sequence: row.first_internal_sequence,
            failure_origin: row.failure_origin,
        };
        assert_eq!(
            reconstruct_transform_issue(persisted.clone()).unwrap(),
            detail
        );

        let mut invalid = persisted;
        invalid.phase = "UNKNOWN".to_string();
        assert_eq!(
            reconstruct_transform_issue(invalid).unwrap_err().reason(),
            "unknown Transform detail enum value"
        );
    }
}
