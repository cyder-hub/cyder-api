import type {
  RequestRecordListItem,
  RequestUsageFact,
  UsageEvidence,
} from "@/services/types";

export type UsageEvidenceState =
  | "NOT_APPLICABLE"
  | "UNAVAILABLE"
  | "KNOWN_ZERO"
  | "KNOWN";

export const TOKEN_METER_KEYS = [
  "token_uncached_input",
  "token_cache_write",
  "token_cache_read",
  "token_output",
] as const satisfies ReadonlyArray<keyof RequestUsageFact["meters"]>;

export const ACTIVITY_METER_KEYS = [
  "request_count",
  "image_input_count",
  "image_output_count",
] as const satisfies ReadonlyArray<keyof RequestUsageFact["meters"]>;

export const USAGE_DETAIL_KEYS = [
  "reasoning_output_tokens",
  "image_input_tokens",
  "image_output_tokens",
] as const satisfies ReadonlyArray<keyof RequestUsageFact["details"]>;

export function usageEvidenceState(
  evidence: UsageEvidence | null,
): UsageEvidenceState {
  if (evidence === null) return "NOT_APPLICABLE";
  if (evidence.source === "UNAVAILABLE" || evidence.quantity === null) {
    return "UNAVAILABLE";
  }
  return evidence.quantity === 0 ? "KNOWN_ZERO" : "KNOWN";
}

export function isSafeUsageInteger(value: number | null): value is number {
  return value !== null && Number.isSafeInteger(value) && value >= 0;
}

export type RequestListUsage = RequestRecordListItem["usage"];
export type RequestListUsageDisplayState =
  | "NO_FACT"
  | "OBSERVED_TOTAL"
  | "KNOWN_LOWER_BOUND"
  | "UNSAFE_INTEGER";

export function requestListUsageDisplayState(
  usage: RequestListUsage,
): RequestListUsageDisplayState {
  if (!usage.fact_present) return "NO_FACT";
  if (usage.observed_total_tokens !== null) {
    return isSafeUsageInteger(usage.observed_total_tokens)
      ? "OBSERVED_TOTAL"
      : "UNSAFE_INTEGER";
  }
  return isSafeUsageInteger(usage.known_token_lower_bound)
    ? "KNOWN_LOWER_BOUND"
    : "UNSAFE_INTEGER";
}

export function usageFactNeedsAttention(fact: RequestUsageFact): boolean {
  return (
    fact.completeness === "PARTIAL" ||
    fact.finality === "NON_FINAL" ||
    fact.derived.token_usage_gap
  );
}
