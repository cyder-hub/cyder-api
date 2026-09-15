import type { RequestRecordDetail, RequestRecordListItem } from "@/services/types";

export interface RecordTokenSummary {
  input: number | null;
  output: number | null;
  cacheWrite: number | null;
  cacheRead: number | null;
  reasoning: number | null;
  imageInput: number | null;
  imageOutput: number | null;
  total: number | null;
  knownLowerBound: number | null;
  tokenGap: boolean;
  cacheRate: number | null;
}

type RecordWithUsage = Pick<RequestRecordDetail, "usage_fact"> | Pick<RequestRecordListItem, "usage">;

function usageEvidence(record: RecordWithUsage, key: "token_cache_write" | "token_cache_read" | "token_output") {
  if ("usage_fact" in record) return record.usage_fact?.meters[key]?.quantity ?? null;
  if (key === "token_cache_write") return null;
  if (key === "token_cache_read") return record.usage.cache_read_input_tokens;
  return record.usage.output_tokens;
}

export function buildRecordTokenSummary(record: RecordWithUsage | null): RecordTokenSummary {
  if (!record) {
    return {
      input: null,
      output: null,
      cacheWrite: null,
      cacheRead: null,
      reasoning: null,
      imageInput: null,
      imageOutput: null,
      total: null,
      knownLowerBound: null,
      tokenGap: false,
      cacheRate: null,
    };
  }
  if (!("usage_fact" in record)) {
    const input = record.usage.total_input_tokens;
    const cacheRead = record.usage.cache_read_input_tokens;
    return {
      input,
      output: record.usage.output_tokens,
      cacheWrite: null,
      cacheRead,
      reasoning: null,
      imageInput: null,
      imageOutput: null,
      total: record.usage.observed_total_tokens,
      knownLowerBound: record.usage.known_token_lower_bound,
      tokenGap: record.usage.token_usage_gap,
      cacheRate: input != null && cacheRead != null && input >= 0 && cacheRead >= 0 && (input > 0 || cacheRead === 0)
        ? (input === 0 ? 0 : cacheRead / input)
        : null,
    };
  }

  const fact = record.usage_fact;
  const input = fact?.derived.total_input_tokens ?? null;
  const cacheRead = usageEvidence(record, "token_cache_read");
  return {
    input,
    output: usageEvidence(record, "token_output"),
    cacheWrite: usageEvidence(record, "token_cache_write"),
    cacheRead,
    reasoning: fact?.details.reasoning_output_tokens?.quantity ?? null,
    imageInput: fact?.details.image_input_tokens?.quantity ?? null,
    imageOutput: fact?.details.image_output_tokens?.quantity ?? null,
    total: fact?.derived.total_tokens ?? null,
    knownLowerBound: fact?.derived.known_token_lower_bound ?? null,
    tokenGap: fact?.derived.token_usage_gap ?? false,
    cacheRate: input != null && cacheRead != null && input >= 0 && cacheRead >= 0 && (input > 0 || cacheRead === 0)
      ? (input === 0 ? 0 : cacheRead / input)
      : null,
  };
}

export function calculateRecordTps(
  outputTokens: number | null | undefined,
  firstTokenAfterMs: number | null | undefined,
  totalDurationMs: number | null | undefined,
): number | null {
  if (outputTokens == null || outputTokens <= 0 || firstTokenAfterMs == null || totalDurationMs == null) return null;
  const generationMs = totalDurationMs - firstTokenAfterMs;
  if (generationMs <= 0) return null;
  const value = outputTokens / (generationMs / 1_000);
  return Number.isFinite(value) && value > 0 ? value : null;
}
