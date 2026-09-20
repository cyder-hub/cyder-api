import type { RequestRecordListItem } from "@/services/types";

export type RecordUsageMetricKey =
  | "inputTokens"
  | "outputTokens"
  | "inputImages"
  | "outputImages"
  | "knownTokenLowerBound";

export interface RecordUsageMetric {
  key: RecordUsageMetricKey;
  value: number;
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
  const values: Array<[RecordUsageMetricKey, number | null]> = [
    ["inputTokens", safeMetric(record.known_input_tokens)],
    ["outputTokens", safeMetric(record.known_output_tokens)],
    ["inputImages", safeMetric(record.known_input_images)],
    ["outputImages", safeMetric(record.known_output_images)],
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
  outputTokens: number | null | undefined,
  firstTokenAfterMs: number | null | undefined,
  totalDurationMs: number | null | undefined,
): number | null {
  const output = safeMetric(outputTokens);
  const firstToken = safeMetric(firstTokenAfterMs);
  const total = safeMetric(totalDurationMs);
  if (output == null || output <= 0 || firstToken == null || total == null) return null;
  const generationMs = total - firstToken;
  if (generationMs <= 0) return null;
  const value = output / (generationMs / 1_000);
  return Number.isFinite(value) && value > 0 ? value : null;
}

export function calculateRecordCacheRate(
  cachedInputTokens: number | null | undefined,
  totalInputTokens: number | null | undefined,
): number | null {
  const cached = safeMetric(cachedInputTokens);
  const total = safeMetric(totalInputTokens);
  if (cached == null || cached <= 0 || total == null || total <= 0 || cached > total) return null;
  return cached / total;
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
