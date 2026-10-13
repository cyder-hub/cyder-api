import type { RequestRecordListItem } from "@/services/types";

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

export type RecordTimingMetricKey = "ttft" | "tps" | "total";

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
    RequestRecordListItem,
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
  const lowerBound = safeMetric(record.known_token_lower_bound);
  if (!metrics.some((item) => item.key === "inputTokens" || item.key === "outputTokens") && lowerBound != null && lowerBound > 0) {
    metrics.push({ key: "knownTokenLowerBound", value: lowerBound });
  }
  return metrics;
}

export function calculateRecordTokensPerSecond(
  outputTokens: number | string | null | undefined,
  firstTokenAfterMs: number | null | undefined,
  totalDurationMs: number | null | undefined,
): number | null {
  const output = quantityInteger(outputTokens);
  const firstToken = safeMetric(firstTokenAfterMs);
  const total = safeMetric(totalDurationMs);
  if (output == null || output <= 0n || firstToken == null || total == null) return null;
  const generationMs = total - firstToken;
  if (generationMs <= 0) return null;
  const value = Number(output) / (generationMs / 1_000);
  return Number.isFinite(value) && value > 0 ? value : null;
}

export function calculateRecordCacheRate(
  cachedInputTokens: number | string | null | undefined,
  totalInputTokens: number | string | null | undefined,
): number | null {
  const cached = quantityInteger(cachedInputTokens);
  const total = quantityInteger(totalInputTokens);
  if (cached == null || cached <= 0n || total == null || total <= 0n || cached > total) return null;
  return Number(cached * 1_000_000_000n / total) / 1_000_000_000;
}

export function buildRecordTimingMetrics(
  record: Pick<
    RequestRecordListItem,
    | "first_token_after_ms"
    | "total_duration_ms"
    | "known_output_tokens"
  >,
): RecordTimingMetric[] {
  const values: RecordTimingMetric[] = [];
  const firstToken = safeMetric(record.first_token_after_ms);
  const total = safeMetric(record.total_duration_ms);
  if (firstToken != null) values.push({ key: "ttft", value: firstToken, unit: "ms" });
  const tps = calculateRecordTokensPerSecond(record.known_output_tokens, firstToken, total);
  if (tps != null) values.push({ key: "tps", value: tps, unit: "tokensPerSecond" });
  if (total != null) values.push({ key: "total", value: total, unit: "ms" });
  return values;
}
