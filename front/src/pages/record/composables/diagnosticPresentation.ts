import type {
  DiagnosticEventKind,
  RequestDiagnosticEvent,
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

export const diagnosticKindIsProblem = (kind: DiagnosticEventKind) => {
  switch (kind) {
    case "SOURCE_SELECTION_FAILED":
    case "ACL_DENIED":
    case "GOVERNANCE_REJECTED":
    case "GOVERNANCE_FAILED":
    case "PROVIDER_KEY_SELECTION_FAILED":
    case "PATCH_CONFLICT":
    case "COLLECTION_TRUNCATED":
      return true;
    case "SOURCE_SELECTED":
    case "ACL_ALLOWED":
    case "GOVERNANCE_ADMITTED":
    case "PROVIDER_KEY_SELECTED":
    case "PATCH_EVALUATED":
    case "PATCH_LAYER":
    case "PATCH_RULE_APPLIED":
    case "PATCH_RULE_OVERRIDDEN":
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
        field("currency", event.detail.currency, { mono: true }),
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
        enumField("origin", event.detail.origin),
        enumField("status", event.detail.status),
        field("ruleCount", event.detail.rule_count),
        field("enabled", event.detail.enabled),
        field("tombstone", event.detail.tombstone),
      ];
    case "PATCH_RULE_APPLIED":
      return [
        idField("variantId", event.detail.variant_id),
        idField("ruleId", event.detail.rule_id),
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
        idField("ruleId", event.detail.rule_id),
        enumField("origin", event.detail.origin),
        enumField("placement", event.detail.placement),
        field("target", event.detail.target, { mono: true }),
        field("targetTruncated", event.detail.target_truncated),
        field("targetOriginalBytes", event.detail.target_original_bytes, { mono: true }),
        enumField("action", event.detail.action),
        idField("effectiveRuleId", event.detail.effective_rule_id),
      ];
    case "PATCH_CONFLICT":
      return [
        idField("lowerVariantId", event.detail.lower_variant_id),
        idField("lowerRuleId", event.detail.lower_rule_id),
        enumField("lowerOrigin", event.detail.lower_origin),
        idField("higherVariantId", event.detail.higher_variant_id),
        idField("higherRuleId", event.detail.higher_rule_id),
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

export const patchDiagnosticEvents = (events: RequestDiagnosticEvent[]) =>
  events.filter(
    (event) =>
      event.scope === "REQUEST_PATCH" || event.kind === "COLLECTION_TRUNCATED",
  );

export const patchEventsByKind = (
  events: RequestDiagnosticEvent[],
  kinds: readonly DiagnosticEventKind[],
) => events.filter((event) => kinds.includes(event.kind));
