import type { SelfStatisticsFilters, SelfStatisticsGrouping, SelfStatisticsPage, SelfStatisticsTokenValue } from "./selfStatistics";
import type { OperationsOutputRate } from "./operationsStatistics";

export const SELF_STATISTICS_TIME_PRESETS = ["LAST_HOUR", "LAST_TWENTY_FOUR_HOURS", "TODAY", "YESTERDAY", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS", "THIS_MONTH", "LAST_MONTH"] as const;
export type SelfStatisticsTimePreset = typeof SELF_STATISTICS_TIME_PRESETS[number];
export type SelfStatisticsTimeSelection = { kind: "PRESET"; preset: SelfStatisticsTimePreset } | { kind: "CUSTOM"; start_date: string; end_date: string };
export type SelfStatisticsModelOrder = "REQUESTS" | "TOTAL_TOKENS" | "WALLET_DEBIT";
export interface SelfStatisticsRange { start_ms: number; end_ms: number }
export type SelfStatisticsGranularity = "MINUTE" | "FIVE_MINUTE" | "HOUR" | "DAY";
export interface SelfStatisticsResolvedTime {
  time: SelfStatisticsTimeSelection; timezone: string; as_of_ms: number;
  current: SelfStatisticsRange; previous: SelfStatisticsRange | null;
  previous_unavailable: "BEFORE_EPOCH" | "EMPTY_CALENDAR_PERIOD" | null;
  granularity: SelfStatisticsGranularity;
  adjustments: { ambiguous_offset_resolved: boolean; nonexistent_time_shifted: boolean; end_clamped_to_period: boolean; length_differs: boolean };
}
export interface SelfStatisticsReadInput { time: SelfStatisticsTimeSelection; as_of_ms: number; filters?: SelfStatisticsFilters }
export interface SelfStatisticsModelsInput extends SelfStatisticsReadInput { grouping?: SelfStatisticsGrouping; order?: SelfStatisticsModelOrder; page?: SelfStatisticsPage }
export interface SelfStatisticsWallet {
  currency: "USD" | "CNY";
  known_debit_picos: string; known_debit: string; complete_debit_picos: string | null;
  state: "NO_REQUESTS" | "UNKNOWN" | "PARTIAL" | "KNOWN";
  known_requests: string; unknown_requests: string; partial_requests: string;
}
export interface SelfStatisticsCacheRatio { read_tokens: string; total_input_tokens: string; valid_samples: string }
export interface SelfStatisticsTotalTokenValue extends SelfStatisticsTokenValue { partial_samples: string }
export interface SelfStatisticsMetadata { timezone: string; as_of_ms: number; range: SelfStatisticsRange; query_complete: boolean }
export interface SelfStatisticsCoreSummary { request_count: string; success_count: string; total_tokens: SelfStatisticsTotalTokenValue; wallet: SelfStatisticsWallet }
export interface SelfStatisticsToday extends SelfStatisticsMetadata { summary: SelfStatisticsCoreSummary; input_tokens: SelfStatisticsTokenValue; output_tokens: SelfStatisticsTokenValue }
export interface SelfStatisticsLifetime extends SelfStatisticsMetadata { request_count: string; total_tokens: SelfStatisticsTotalTokenValue; input_tokens: SelfStatisticsTokenValue; output_tokens: SelfStatisticsTokenValue; cache_ratio: SelfStatisticsCacheRatio; wallet: SelfStatisticsWallet }
export interface SelfStatisticsCounts { total: string; success: string; error: string; cancelled: string }
export interface SelfStatisticsRatio { numerator: string; denominator: string }
export interface SelfStatisticsTrendPoint extends SelfStatisticsRange {
  local_start: string; utc_offset_seconds: number; partial_start: boolean; partial_end: boolean;
  requests: SelfStatisticsCounts; input_tokens: SelfStatisticsTokenValue; output_tokens: SelfStatisticsTokenValue; wallet: SelfStatisticsWallet;
}
export interface SelfStatisticsCurrent extends SelfStatisticsMetadata {
  granularity: SelfStatisticsGranularity; filters: SelfStatisticsFilters; summary: SelfStatisticsCoreSummary; requests: SelfStatisticsCounts;
  tokens: { input: SelfStatisticsTokenValue; output: SelfStatisticsTokenValue; uncached_input: SelfStatisticsTokenValue; cache_read_input: SelfStatisticsTokenValue; cache_write_input: SelfStatisticsTokenValue; cache_ratio: SelfStatisticsCacheRatio };
  performance: { average_ttft_ms: SelfStatisticsRatio | null; average_duration_ms: SelfStatisticsRatio | null; ttft_samples: string; duration_samples: string; generation_output_rate: OperationsOutputRate; end_to_end_output_rate: OperationsOutputRate };
  trend: SelfStatisticsTrendPoint[];
}
export interface SelfStatisticsPrevious extends SelfStatisticsMetadata { filters: SelfStatisticsFilters; summary: SelfStatisticsCoreSummary }
export type SelfStatisticsModelRow = ({ kind: "PHYSICAL" | "LOGICAL"; id: string } | { kind: "PHYSICAL_DIRECT" | "UNKNOWN" }) & { name: string | null; requests: SelfStatisticsCounts; total_tokens: SelfStatisticsTotalTokenValue; wallet: SelfStatisticsWallet };
export interface SelfStatisticsModels extends SelfStatisticsMetadata {
  filters: SelfStatisticsFilters; grouping: SelfStatisticsGrouping; order: SelfStatisticsModelOrder;
  models: SelfStatisticsPage & { items: SelfStatisticsModelRow[]; total: number };
}
