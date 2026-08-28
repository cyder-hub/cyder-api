//! Typed relational rows for the R4.3 per-request Diagnostic Timeline.
//!
//! Transaction ownership remains in `RequestRecordRepository`; this module
//! deliberately defines no independent writer or transaction entry point.

use std::collections::BTreeMap;

use {
    crate::db_object_no_default,
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, RequestPatchOperation,
        RequestPatchPlacement, UpstreamProtocol,
    },
    cyder_domain::request_evidence::{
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
        SourceSelectionReasonV1, TransformFailureOrigin, TransformIssueDetailV3,
        TransformSegmentSummaryDetailV3, TransformSegmentV3, UsageObservationDegradedDetailV1,
    },
    cyder_domain::usage::{UsageFieldSet, UsageIssueReason},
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
        #[diesel(deserialize_as = crate::schema::db_enum::DbExecutionStage)]
        #[diesel(serialize_as = crate::schema::db_enum::DbExecutionStage)]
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
        #[diesel(deserialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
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
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        pub(crate) placement: RequestPatchPlacement,
        pub(crate) target: String,
        pub(crate) target_truncated: bool,
        pub(crate) target_original_bytes: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchOperation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchOperation)]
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
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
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
        #[diesel(deserialize_as = crate::schema::db_enum::DbExecutionStage)]
        #[diesel(serialize_as = crate::schema::db_enum::DbExecutionStage)]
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
        #[diesel(deserialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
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
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        pub(crate) placement: RequestPatchPlacement,
        pub(crate) target: String,
        pub(crate) target_truncated: bool,
        pub(crate) target_original_bytes: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchOperation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchOperation)]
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
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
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

mod mapping;
mod reconstruction;

#[cfg(test)]
use mapping::map_detail;
pub(crate) use mapping::{MappedRequestDiagnosticDetail, MappedRequestDiagnosticEvent};
pub use reconstruction::{
    ReconstructedRequestDiagnosticEvent, RequestDiagnosticRecordContext, RequestDiagnosticTimeline,
};
pub(crate) use reconstruction::{RequestDiagnosticDetailRows, reconstruct_request_diagnostics};
#[cfg(test)]
use reconstruction::{reconstruct_transform_issue, reconstruct_transform_segment};
#[cfg(test)]
mod tests;
