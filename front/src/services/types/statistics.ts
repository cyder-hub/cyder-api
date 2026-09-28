export type StatisticsPreset =
  | "TODAY"
  | "YESTERDAY"
  | "THIS_WEEK"
  | "LAST_SEVEN_DAYS"
  | "LAST_THIRTY_DAYS"
  | "THIS_MONTH"
  | "LAST_MONTH";

export type StatisticsGranularity = "FIVE_MINUTE" | "HOUR" | "DAY" | "MONTH";
export type StatisticsMoneyMetric = "VALUATION" | "COST" | "WALLET_DEBIT";
export type StatisticsEntityKind = "PROVIDER" | "MODEL" | "USER";
export type StatisticsWalletFilter = "ALL" | "DEBIT" | "NO_DEBIT";
export type StatisticsCostFilter = "ALL" | "INCLUDED" | "EXCLUDED" | "UNCLASSIFIED";

export interface StatisticsRange {
  start_ms: number;
  end_ms: number;
}

export interface StatisticsFilters {
  provider_id?: number | null;
  model_id?: number | null;
  user_id?: number | null;
  protocol?: DownstreamProtocol | null;
  operation?: RequestOperation | null;
  wallet?: StatisticsWalletFilter;
  cost?: StatisticsCostFilter;
}

export interface StatisticsEntityOption {
  id: number;
  name: string;
  deleted: boolean;
  provider_id?: number;
}

export interface StatisticsContext {
  timezone: string;
  server_time_ms: number;
  max_range_days: number;
  max_points: number;
  presets: StatisticsPreset[];
  granularities: StatisticsGranularity[];
  entity_kind: StatisticsEntityKind;
  options: { items: StatisticsEntityOption[]; next_offset: number | null };
}

export type StatisticsResolveRequest =
  | { kind: "PRESET"; preset: StatisticsPreset }
  | {
      kind: "CUSTOM";
      start_local: string;
      end_local: string;
      start_offset_seconds?: number | null;
      end_offset_seconds?: number | null;
    };

export interface StatisticsResolvedRange {
  timezone: string;
  snapshot_ms: number;
  range: StatisticsRange;
  granularity: StatisticsGranularity;
  point_count: number;
}

export interface StatisticsRangeFieldError {
  field: string;
  reason: string;
  allowed_offsets_seconds?: [number, number];
}

export interface StatisticsRequestTotals {
  total_count: number;
  success_count: number;
  error_count: number;
  cancelled_count: number;
  failure_count: number;
  duration_ms: { sum: string; count: number };
  ttft_ms: { sum: string; count: number };
}

export interface StatisticsKnownQuantity {
  known_sum: string;
  known_samples: number;
  unknown_samples: number;
}

export interface StatisticsTokenTotals {
  uncached_input: StatisticsKnownQuantity;
  cache_write_input: StatisticsKnownQuantity;
  cache_read_input: StatisticsKnownQuantity;
  output: StatisticsKnownQuantity;
  input_known_lower_bound: string;
  total_known_lower_bound: string;
  cache_ratio: {
    read_tokens: string;
    total_input_tokens: string;
    valid_components: number;
  };
}

export interface StatisticsMoneyCurrency {
  source_known_picos: string;
  usd_known_picos: string;
  source_known_count: number;
  usd_known_count: number;
  unknown_amount_count: number;
  missing_fx_count: number;
  unclassified_count: number;
  pending_projection_count: number;
}

export interface StatisticsMoneySummary {
  by_currency: Record<string, StatisticsMoneyCurrency>;
  known_usd_picos: string;
  usd_value_picos: string | null;
  usd_known_count: number;
  unknown_amount_count: number;
  missing_fx_count: number;
  unclassified_count: number;
  pending_projection_count: number;
  complete: boolean;
}

export interface StatisticsBucket {
  start_ms: number;
  end_ms: number;
  local_start: string;
  utc_offset_seconds: number;
  partial_start: boolean;
  partial_end: boolean;
}

export interface StatisticsRankIdentity {
  stable_id: number;
  provider_id: number | null;
  provider_name: string | null;
  name: string;
  deleted: boolean;
}

export interface StatisticsRequestRank extends StatisticsRankIdentity {
  request: StatisticsRequestTotals;
}

export interface StatisticsTokenRank extends StatisticsRankIdentity {
  token: StatisticsTokenTotals;
}

export interface StatisticsMoneyRank extends StatisticsRankIdentity {
  coverage: {
    known_usd_picos: string;
    usd_known_count: number;
    unknown_amount_count: number;
    missing_fx_count: number;
    unclassified_count: number;
    pending_projection_count: number;
  };
  money: StatisticsMoneySummary;
}

export interface StatisticsPage {
  page: "HOME" | "USAGE";
  timezone: string;
  snapshot_ms: number;
  range: StatisticsRange;
  granularity: StatisticsGranularity;
  snapshot_revision: string;
  projection: {
    mode: "BUILDING" | "LAGGING" | "READY";
    rebuild_status: string;
    schema_epoch: number;
    pending_count: number;
    awaiting_usd_count: number;
    cursor_received_at: number | null;
    cursor_request_record_id: number | null;
    upper_received_at: number | null;
    upper_request_record_id: number | null;
    last_success_at: number | null;
    data_updated_at: number | null;
  };
  resources: { providers: number; models: number; users: number; enabled_users: number };
  lifetime: {
    request_count: number;
    success_count: number;
    error_count: number;
    cancelled_count: number;
    uncached_input_sum: string;
    cache_write_input_sum: string;
    cache_read_input_sum: string;
    output_sum: string;
    cache_ratio_read_sum: string;
    cache_ratio_input_sum: string;
    cache_ratio_valid_count: number;
  };
  request: StatisticsRequestTotals;
  token: StatisticsTokenTotals;
  money: { metric: StatisticsMoneyMetric; totals: StatisticsMoneySummary };
  trend: {
    bucket: StatisticsBucket;
    request: StatisticsRequestTotals;
    token: StatisticsTokenTotals;
    money: StatisticsMoneySummary;
  }[];
  ranks: {
    request: {
      combination_count: StatisticsRequestRank[];
      combination_ttft: StatisticsRequestRank[];
      user_count: StatisticsRequestRank[];
    };
    token: { combination: StatisticsTokenRank[]; user: StatisticsTokenRank[] };
    money: { combination: StatisticsMoneyRank[]; user: StatisticsMoneyRank[] };
  };
}

export interface StatisticsUsageRequest {
  range: StatisticsRange;
  filters?: StatisticsFilters;
  metric?: StatisticsMoneyMetric;
}
import type { DownstreamProtocol, RequestOperation } from "./records";
