export interface CostAnalysisStatus {
  schema_version: number;
  projection_mode: string;
  accepting_background_work: boolean;
  generated_at: number;
}
export interface CostAnalysisReconciliationRequest {
  start_time: number;
  end_time: number;
  limit?: number;
}

export interface CostAnalysisReconciliationResult {
  counts: {
    pending: number;
    repaired: number;
    failed: number;
  };
  generated_at: number;
}

export interface CostAnalysisUsdBackfillRun {
  run_id: string;
  status: string;
  scanned_count: number;
  succeeded_count: number;
  skipped_count: number;
  failed_count: number;
  started_at: number;
  finished_at: number;
}

export type DashboardPeriodInterval = "HOUR" | "DAY";

export interface DashboardPeriodOverviewRequest {
  start_time: number;
  end_time: number;
  timezone: string;
  interval: DashboardPeriodInterval;
  provider_id?: number;
  api_key_id?: number;
}

export interface DashboardKnownUsage {
  known_sum: number;
  known_count: number;
  unknown_count: number;
}

export interface DashboardUsageEvidence {
  token_uncached_input: DashboardKnownUsage;
  token_cache_write: DashboardKnownUsage;
  token_cache_read: DashboardKnownUsage;
  token_output: DashboardKnownUsage;
  request_count: DashboardKnownUsage;
  image_input_count: DashboardKnownUsage;
  image_output_count: DashboardKnownUsage;
  reasoning_output_tokens: DashboardKnownUsage;
  image_input_tokens: DashboardKnownUsage;
  image_output_tokens: DashboardKnownUsage;
  usage_fact_count: number;
  usage_complete_count: number;
  usage_partial_count: number;
  usage_non_final_count: number;
}

export interface DashboardPeriodMoney {
  currency_code: string;
  amount_picos: string;
  request_count: number;
}

export interface DashboardPeriodBucket {
  bucket_start_ms: number;
  bucket_end_ms: number;
  local_start: string;
  local_end: string;
  utc_offset_seconds: number;
  partial_start: boolean;
  partial_end: boolean;
}

export interface DashboardPeriodTrendPoint {
  bucket: DashboardPeriodBucket;
  success_count: number;
  error_count: number;
  cancelled_count: number;
  token_uncached_input: number;
  token_cache_write: number;
  token_cache_read: number;
  token_output: number;
  original_costs: DashboardPeriodMoney[];
}

export type DashboardPeriodTopValue =
  | { metric: "COST"; original_costs: DashboardPeriodMoney[] }
  | { metric: "REQUESTS"; request_count: number }
  | { metric: "TOKENS"; token_count: number; request_count: number };

export interface DashboardPeriodTopRow {
  provider_id: number;
  provider_name: string;
  model_id: number;
  model_name: string;
  value: DashboardPeriodTopValue;
}

export interface DashboardPeriodOverviewResponse {
  interval: DashboardPeriodInterval;
  totals: {
    request_count: number;
    original_costs: DashboardPeriodMoney[];
  };
  trend: DashboardPeriodTrendPoint[];
  top: {
    cost: DashboardPeriodTopRow[];
    requests: DashboardPeriodTopRow[];
    tokens: DashboardPeriodTopRow[];
  };
  usage_evidence: DashboardUsageEvidence;
}
