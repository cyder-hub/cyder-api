import type { RequestRecordListItem, RequestUsageSummary } from "@/services/types";

type ConsumerCredential = Pick<RequestRecordListItem, "api_key_id" | "api_key_credential_id">;

export function hasRecordConsumerKey(record: ConsumerCredential): boolean {
  return record.api_key_id != null && record.api_key_credential_id != null;
}

export function recordOwner(record: ConsumerCredential & Pick<RequestRecordListItem, "request_source" | "user_name" | "diagnostic_actor">) {
  if (record.request_source !== "ADMIN_DIAGNOSTIC") {
    return { label: "recordPage.table.user", name: record.user_name };
  }
  if (hasRecordConsumerKey(record)) {
    return { label: "recordPage.table.recordedConsumer", name: record.user_name };
  }
  return { label: "recordPage.table.diagnosticActor", name: record.diagnostic_actor?.name ?? record.user_name };
}

export type RecordUsageMetricKey =
  | "inputTokens"
  | "outputTokens"
  | "inputImages"
  | "outputImages"
  | "knownTokenLowerBound";

export interface RecordUsageMetric {
  key: RecordUsageMetricKey;
  value: number | string;
}

export type RecordTimingMetricKey = "ttft" | "tps" | "approximateTps" | "total";

export interface RecordTimingMetric {
  key: RecordTimingMetricKey;
  value: number;
  unit: "ms" | "tokensPerSecond";
}

function safeMetric(value: number | null | undefined): number | null {
  return value != null && Number.isSafeInteger(value) && value >= 0 ? value : null;
}

function safeQuantity(value: number | string | null | undefined): number | string | null {
  if (typeof value === "string") return /^(0|[1-9]\d{0,38})$/.test(value) ? value : null;
  return safeMetric(value);
}
function quantityInteger(value: number | string | null | undefined): bigint | null {
  const valid = safeQuantity(value);
  return valid == null ? null : BigInt(valid);
}

export function buildRecordUsageMetrics(
  record: Pick<
    RequestUsageSummary,
    | "known_input_tokens"
    | "known_output_tokens"
    | "known_input_images"
    | "known_output_images"
    | "known_token_lower_bound"
  >,
): RecordUsageMetric[] {
  const values: Array<[RecordUsageMetricKey, number | string | null]> = [
    ["inputTokens", safeQuantity(record.known_input_tokens)],
    ["outputTokens", safeQuantity(record.known_output_tokens)],
    ["inputImages", safeQuantity(record.known_input_images)],
    ["outputImages", safeQuantity(record.known_output_images)],
  ];
  const metrics = values.flatMap(([key, value]) =>
    value == null ? [] : [{ key, value }],
  );
  const lowerBound = safeQuantity(record.known_token_lower_bound);
  if (!metrics.some((item) => item.key === "inputTokens" || item.key === "outputTokens") && lowerBound != null && BigInt(lowerBound) > 0n) {
    metrics.push({ key: "knownTokenLowerBound", value: lowerBound });
  }
  return metrics;
}

export interface RecordSpeedInput {
  primary_output_tokens: string | number | null;
  upstream_request_sent_after_ms: number | null;
  first_token_after_ms: number | null;
  total_duration_ms: number;
  actual_response_mode: "NOT_FORMED" | "NON_STREAMING" | "STREAMING";
}

export function calculateRecordTokensPerSecond(record: RecordSpeedInput): { value: number; approximate: boolean } | null {
  const output = quantityInteger(record.primary_output_tokens);
  const sent = safeMetric(record.upstream_request_sent_after_ms), first = safeMetric(record.first_token_after_ms), end = safeMetric(record.total_duration_ms);
  if (output === null || output <= 0n || sent === null || end === null || sent >= end || record.actual_response_mode === "NOT_FORMED") return null;
  if (record.actual_response_mode === "NON_STREAMING" && record.first_token_after_ms !== null) return null;
  if (record.first_token_after_ms !== null && (first === null || first < sent || first > end)) return null;
  const generation = record.actual_response_mode === "STREAMING" && first !== null && output > 1n && end > first;
  const numerator = generation ? output - 1n : output;
  const denominator = generation ? end - first! : end - sent;
  // Round only the displayed rate, after exact quantity/time arithmetic.
  const value = Number(numerator * 1_000n) / denominator;
  return Number.isFinite(value) && value > 0 ? { value, approximate: !generation } : null;
}

export function calculateRecordCacheRate(
  cachedInputTokens: number | string | null | undefined,
  totalInputTokens: number | string | null | undefined,
): number | null {
  const cached = quantityInteger(cachedInputTokens);
  const total = quantityInteger(totalInputTokens);
  if (cached == null || cached < 0n || total == null || total <= 0n || cached > total) return null;
  return Number(cached * 1_000_000_000n / total) / 1_000_000_000;
}

export function buildRecordTimingMetrics(record: RecordSpeedInput): RecordTimingMetric[] {
  const values: RecordTimingMetric[] = [];
  const firstToken = safeMetric(record.first_token_after_ms), total = safeMetric(record.total_duration_ms);
  if (record.actual_response_mode === "STREAMING" && firstToken !== null) values.push({ key: "ttft", value: firstToken, unit: "ms" });
  const speed = calculateRecordTokensPerSecond(record);
  if (speed !== null) values.push({ key: speed.approximate ? "approximateTps" : "tps", value: speed.value, unit: "tokensPerSecond" });
  if (total !== null) values.push({ key: "total", value: total, unit: "ms" });
  return values;
}
