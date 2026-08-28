use super::*;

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

pub(super) fn map_detail(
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
