use super::*;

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

pub(super) fn reconstruct_transform_segment(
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

pub(super) fn reconstruct_transform_issue(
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
