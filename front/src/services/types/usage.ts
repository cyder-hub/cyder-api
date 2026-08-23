export interface KnownUsageAggregate {
  known_sum: number;
  known_count: number;
}

export type UsageBillability = "BILLABLE" | "NOT_BILLABLE";
export type UsageCompleteness = "COMPLETE" | "PARTIAL";
export type UsageFinality = "FINAL" | "NON_FINAL";
export type UsageEvidenceSource =
  | "PROVIDER_REPORTED"
  | "DERIVED_EXACT"
  | "UNAVAILABLE";

export interface UsageEvidence {
  quantity: number | null;
  source: UsageEvidenceSource;
}

export interface RequestUsageFact {
  schema_version: 1;
  billability: UsageBillability;
  completeness: UsageCompleteness;
  finality: UsageFinality;
  meters: {
    token_uncached_input: UsageEvidence | null;
    token_cache_write: UsageEvidence | null;
    token_cache_read: UsageEvidence | null;
    token_output: UsageEvidence | null;
    request_count: UsageEvidence;
    image_input_count: UsageEvidence | null;
    image_output_count: UsageEvidence | null;
  };
  details: {
    reasoning_output_tokens: UsageEvidence | null;
    image_input_tokens: UsageEvidence | null;
    image_output_tokens: UsageEvidence | null;
  };
  derived: {
    total_input_tokens: number | null;
    total_tokens: number | null;
    known_token_lower_bound: number;
    token_usage_gap: boolean;
  };
}

export interface UsageAggregate {
  token_uncached_input: KnownUsageAggregate;
  token_cache_write: KnownUsageAggregate;
  token_cache_read: KnownUsageAggregate;
  token_output: KnownUsageAggregate;
  request_count: KnownUsageAggregate;
  image_input_count: KnownUsageAggregate;
  image_output_count: KnownUsageAggregate;
  reasoning_output_tokens: KnownUsageAggregate;
  image_input_tokens: KnownUsageAggregate;
  image_output_tokens: KnownUsageAggregate;
  usage_fact_count: number;
  usage_complete_count: number;
  usage_partial_count: number;
  usage_non_final_count: number;
  token_usage_gap_count: number;
  known_input_token_lower_bound: number;
  known_token_lower_bound: number;
}

const emptyKnownUsage = (): KnownUsageAggregate => ({
  known_sum: 0,
  known_count: 0,
});

export function buildEmptyUsageAggregate(): UsageAggregate {
  return {
    token_uncached_input: emptyKnownUsage(),
    token_cache_write: emptyKnownUsage(),
    token_cache_read: emptyKnownUsage(),
    token_output: emptyKnownUsage(),
    request_count: emptyKnownUsage(),
    image_input_count: emptyKnownUsage(),
    image_output_count: emptyKnownUsage(),
    reasoning_output_tokens: emptyKnownUsage(),
    image_input_tokens: emptyKnownUsage(),
    image_output_tokens: emptyKnownUsage(),
    usage_fact_count: 0,
    usage_complete_count: 0,
    usage_partial_count: 0,
    usage_non_final_count: 0,
    token_usage_gap_count: 0,
    known_input_token_lower_bound: 0,
    known_token_lower_bound: 0,
  };
}

export function hasKnownTokenSample(usage: UsageAggregate): boolean {
  return (
    usage.token_uncached_input.known_count +
      usage.token_cache_write.known_count +
      usage.token_cache_read.known_count +
      usage.token_output.known_count >
    0
  );
}
