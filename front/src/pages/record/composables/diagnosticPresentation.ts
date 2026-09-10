import type {
  BillingDiagnosticReason,
  DiagnosticEventKind,
  RequestDiagnosticEvent,
  RequestDiagnosticTimeline,
  TransformSegment,
  TransformSegmentStatus,
} from "@/services/types";

export interface DiagnosticFieldPresentation {
  label: string;
  value: string | number | boolean | null;
  enumValue?: boolean;
  mono?: boolean;
}

const field = (
  label: string,
  value: DiagnosticFieldPresentation["value"],
  options: Pick<DiagnosticFieldPresentation, "enumValue" | "mono"> = {},
): DiagnosticFieldPresentation => ({ label, value, ...options });

const enumField = (label: string, value: string | null) =>
  field(label, value, { enumValue: true, mono: true });
const idField = (label: string, value: number | null) =>
  field(label, value, { mono: true });

const unreachableEvent = (event: never): never => {
  throw new Error(`Unsupported diagnostic event: ${String(event)}`);
};

export const diagnosticKindIsProblem = (
  kind: DiagnosticEventKind,
  billingReason: BillingDiagnosticReason | null = null,
) => {
  switch (kind) {
    case "SOURCE_SELECTION_FAILED":
    case "ACL_DENIED":
    case "GOVERNANCE_REJECTED":
    case "GOVERNANCE_FAILED":
    case "PROVIDER_KEY_SELECTION_FAILED":
    case "PATCH_CONFLICT":
    case "TRANSFORM_ISSUE_GROUPED":
    case "USAGE_OBSERVATION_DEGRADED":
    case "COLLECTION_TRUNCATED":
      return true;
    case "BILLING_DECISION":
      return billingReason !== "MODEL_FREE";
    case "SOURCE_SELECTED":
    case "ACL_ALLOWED":
    case "GOVERNANCE_ADMITTED":
    case "PROVIDER_KEY_SELECTED":
    case "PATCH_EVALUATED":
    case "PATCH_LAYER":
    case "PATCH_RULE_APPLIED":
    case "PATCH_RULE_OVERRIDDEN":
    case "TRANSFORM_SEGMENT_SUMMARIZED":
      return false;
    default: {
      const unsupported: never = kind;
      throw new Error(`Unsupported diagnostic kind: ${String(unsupported)}`);
    }
  }
};

export const diagnosticFields = (
  event: RequestDiagnosticEvent,
): DiagnosticFieldPresentation[] => {
  switch (event.kind) {
    case "SOURCE_SELECTED":
      return [
        enumField("mode", event.detail.mode),
        enumField("downstreamProtocol", event.detail.downstream_protocol),
        enumField("reason", event.detail.reason),
        idField("sourceId", event.detail.source_id),
        field("totalCount", event.detail.total_count),
        field("eligibleCount", event.detail.eligible_count),
        field("protocolMatchCount", event.detail.protocol_match_count),
      ];
    case "SOURCE_SELECTION_FAILED":
      return [
        enumField("mode", event.detail.mode),
        enumField("downstreamProtocol", event.detail.downstream_protocol),
        enumField("failure", event.detail.failure),
        field("totalCount", event.detail.total_count),
        field("eligibleCount", event.detail.eligible_count),
        field("protocolMatchCount", event.detail.protocol_match_count),
      ];
    case "ACL_ALLOWED":
    case "ACL_DENIED":
      return [
        enumField("origin", event.detail.origin),
        enumField("effect", event.detail.effect),
        idField("ruleId", event.detail.rule_id),
        enumField("ruleScope", event.detail.rule_scope),
      ];
    case "GOVERNANCE_ADMITTED":
      return [];
    case "GOVERNANCE_REJECTED":
      return [
        enumField("dimension", event.detail.dimension),
        field("limit", event.detail.limit, { mono: true }),
        field("observed", event.detail.observed, { mono: true }),
        field("retryAfterMs", event.detail.retry_after_ms, { mono: true }),
      ];
    case "GOVERNANCE_FAILED":
      return [enumField("failure", event.detail.failure)];
    case "PROVIDER_KEY_SELECTED":
      return [
        enumField("strategy", event.detail.strategy),
        field("eligibleCount", event.detail.eligible_count),
        idField("providerKeyId", event.detail.provider_key_id),
      ];
    case "PROVIDER_KEY_SELECTION_FAILED":
      return [
        enumField("strategy", event.detail.strategy),
        field("eligibleCount", event.detail.eligible_count),
        enumField("failure", event.detail.failure),
      ];
    case "PATCH_EVALUATED":
      return [
        idField("sourceId", event.detail.source_id),
        idField("modelId", event.detail.model_id),
        field("suffix", event.detail.suffix, { mono: true }),
        field("suffixTruncated", event.detail.suffix_truncated),
        field("suffixOriginalBytes", event.detail.suffix_original_bytes, { mono: true }),
        field("executable", event.detail.executable),
        field("relevantLayerCount", event.detail.relevant_layer_count),
        field("appliedCount", event.detail.applied_count),
        field("overriddenCount", event.detail.overridden_count),
        field("conflictCount", event.detail.conflict_count),
        enumField("failure", event.detail.failure),
      ];
    case "PATCH_LAYER":
      return [
        idField("variantId", event.detail.variant_id),
        idField("versionId", event.detail.version_id),
        enumField("origin", event.detail.origin),
        enumField("status", event.detail.status),
        field("ruleCount", event.detail.rule_count),
        field("enabled", event.detail.enabled),
        field("tombstone", event.detail.tombstone),
      ];
    case "PATCH_RULE_APPLIED":
      return [
        idField("variantId", event.detail.variant_id),
        idField("versionId", event.detail.version_id),
        field("ruleOrdinal", event.detail.rule_ordinal),
        enumField("origin", event.detail.origin),
        enumField("placement", event.detail.placement),
        field("target", event.detail.target, { mono: true }),
        field("targetTruncated", event.detail.target_truncated),
        field("targetOriginalBytes", event.detail.target_original_bytes, { mono: true }),
        enumField("action", event.detail.action),
        field("applicationOrder", event.detail.application_order, { mono: true }),
      ];
    case "PATCH_RULE_OVERRIDDEN":
      return [
        idField("variantId", event.detail.variant_id),
        idField("versionId", event.detail.version_id),
        field("ruleOrdinal", event.detail.rule_ordinal),
        enumField("origin", event.detail.origin),
        enumField("placement", event.detail.placement),
        field("target", event.detail.target, { mono: true }),
        field("targetTruncated", event.detail.target_truncated),
        field("targetOriginalBytes", event.detail.target_original_bytes, { mono: true }),
        enumField("action", event.detail.action),
        idField("effectiveVariantId", event.detail.effective_variant_id),
        idField("effectiveVersionId", event.detail.effective_version_id),
        field("effectiveRuleOrdinal", event.detail.effective_rule_ordinal),
      ];
    case "PATCH_CONFLICT":
      return [
        idField("lowerVariantId", event.detail.lower_variant_id),
        idField("lowerVersionId", event.detail.lower_version_id),
        field("lowerRuleOrdinal", event.detail.lower_rule_ordinal),
        enumField("lowerOrigin", event.detail.lower_origin),
        idField("higherVariantId", event.detail.higher_variant_id),
        idField("higherVersionId", event.detail.higher_version_id),
        field("higherRuleOrdinal", event.detail.higher_rule_ordinal),
        enumField("higherOrigin", event.detail.higher_origin),
        enumField("placement", event.detail.placement),
        field("lowerTarget", event.detail.lower_target, { mono: true }),
        field("lowerTargetTruncated", event.detail.lower_target_truncated),
        field("lowerTargetOriginalBytes", event.detail.lower_target_original_bytes, {
          mono: true,
        }),
        field("higherTarget", event.detail.higher_target, { mono: true }),
        field("higherTargetTruncated", event.detail.higher_target_truncated),
        field("higherTargetOriginalBytes", event.detail.higher_target_original_bytes, {
          mono: true,
        }),
        enumField("targetRelation", event.detail.target_relation),
      ];
    case "TRANSFORM_SEGMENT_SUMMARIZED":
      return [
        enumField("segment", event.detail.segment),
        field("totalFactCount", event.detail.total_fact_count),
        field("internalRetainedCount", event.detail.internal_retained_count),
        field("internalDroppedCount", event.detail.internal_dropped_count),
        field("issueGroupRetainedCount", event.detail.issue_group_retained_count),
        field("omittedFatalIssueFactCount", event.detail.omitted_fatal_issue_fact_count),
        field("omittedRejectIssueFactCount", event.detail.omitted_reject_issue_fact_count),
        field("omittedMajorLossIssueFactCount", event.detail.omitted_major_loss_issue_fact_count),
        field(
          "omittedObservationDegradedIssueFactCount",
          event.detail.omitted_observation_degraded_issue_fact_count,
        ),
        field("omittedMinorLossIssueFactCount", event.detail.omitted_minor_loss_issue_fact_count),
        field("passthroughCount", event.detail.passthrough_count),
        field("losslessCount", event.detail.lossless_count),
        field("controlledLossMinorCount", event.detail.controlled_loss_minor_count),
        field("controlledLossMajorCount", event.detail.controlled_loss_major_count),
        field("explicitRejectCount", event.detail.explicit_reject_count),
        field("fatalErrorCount", event.detail.fatal_error_count),
        field("observationDegradedCount", event.detail.observation_degraded_count),
        enumField("highestOutcome", event.detail.highest_outcome),
      ];
    case "TRANSFORM_ISSUE_GROUPED":
      return [
        enumField("segment", event.detail.segment),
        enumField("phase", event.detail.phase),
        enumField("semanticUnit", event.detail.semantic_unit),
        enumField("outcome", event.detail.outcome),
        enumField("action", event.detail.action),
        enumField("reasonCode", event.detail.reason_code),
        field("occurrenceCount", event.detail.occurrence_count),
        field("firstInternalSequence", event.detail.first_internal_sequence),
        enumField("failureOrigin", event.detail.failure_origin),
      ];
    case "USAGE_OBSERVATION_DEGRADED":
      return [
        enumField("reason", event.detail.reason),
        field("affectedFields", event.detail.affected_fields.join(", "), {
          mono: true,
        }),
      ];
    case "BILLING_DECISION":
      return [enumField("reason", event.detail.reason)];
    case "COLLECTION_TRUNCATED":
      return [
        field("limit", event.detail.limit),
        field("observed", event.detail.observed),
        field("recorded", event.detail.recorded),
        field("omitted", event.detail.omitted),
        field("omittedApplied", event.detail.omitted_applied),
        field("omittedOverridden", event.detail.omitted_overridden),
        field("omittedConflict", event.detail.omitted_conflict),
      ];
    default:
      return unreachableEvent(event);
  }
};

export const timelineDecisionEvents = (events: RequestDiagnosticEvent[]) => events;

export type TransformDiagnosticEvent = Extract<
  RequestDiagnosticEvent,
  { kind: "TRANSFORM_SEGMENT_SUMMARIZED" | "TRANSFORM_ISSUE_GROUPED" }
>;
export type TransformSummaryEvent = Extract<
  TransformDiagnosticEvent,
  { kind: "TRANSFORM_SEGMENT_SUMMARIZED" }
>;
export type TransformIssueEvent = Extract<
  TransformDiagnosticEvent,
  { kind: "TRANSFORM_ISSUE_GROUPED" }
>;

export interface TransformSegmentView {
  key: string;
  segment: TransformSegment | null;
  status: TransformSegmentStatus;
  summary: TransformSummaryEvent | null;
  issues: TransformIssueEvent[];
}

export const transformDiagnosticEvents = (
  events: RequestDiagnosticEvent[],
): TransformDiagnosticEvent[] =>
  events.filter(
    (event): event is TransformDiagnosticEvent => event.scope === "TRANSFORM",
  );

export const transformEventsForSegment = (
  events: TransformDiagnosticEvent[],
  segment: TransformSegment,
) => events.filter((event) => event.detail.segment === segment);

export const transformSegmentViews = (
  diagnostics: RequestDiagnosticTimeline,
): TransformSegmentView[] => {
  const events = transformDiagnosticEvents(diagnostics.events);
  const context = diagnostics.transform_context;
  return [context.request_segment, context.response_segment].map(
    (segmentContext, index) => {
      const segment = segmentContext.segment;
      const segmentEvents = segment
        ? transformEventsForSegment(events, segment)
        : [];
      return {
        key: segment ?? `response-${index}`,
        segment,
        status: segmentContext.status,
        summary:
          segmentEvents.find(
            (event): event is TransformSummaryEvent =>
              event.kind === "TRANSFORM_SEGMENT_SUMMARIZED",
          ) ?? null,
        issues: segmentEvents.filter(
          (event): event is TransformIssueEvent =>
            event.kind === "TRANSFORM_ISSUE_GROUPED",
        ),
      };
    },
  );
};

export const transformOmittedIssueFactCount = (
  detail: Extract<
    TransformSummaryEvent,
    { kind: "TRANSFORM_SEGMENT_SUMMARIZED" }
  >["detail"],
) =>
  detail.omitted_fatal_issue_fact_count +
  detail.omitted_reject_issue_fact_count +
  detail.omitted_major_loss_issue_fact_count +
  detail.omitted_observation_degraded_issue_fact_count +
  detail.omitted_minor_loss_issue_fact_count;

export const patchDiagnosticEvents = (events: RequestDiagnosticEvent[]) =>
  events.filter(
    (event) =>
      event.scope === "REQUEST_PATCH" || event.kind === "COLLECTION_TRUNCATED",
  );

export const patchEventsByKind = (
  events: RequestDiagnosticEvent[],
  kinds: readonly DiagnosticEventKind[],
) => events.filter((event) => kinds.includes(event.kind));
