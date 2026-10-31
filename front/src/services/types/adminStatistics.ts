import type { OperationsFilters, OperationsView } from "./operationsStatistics.ts";
import type { StatisticsBucket, StatisticsKnownQuantity, StatisticsRange } from "./statistics.ts";

export const ADMIN_STATISTICS_DEFINITION = { statistics_epoch: 4, quality_version: 2, histogram_version: 1 } as const;
export const ADMIN_STATISTICS_PRESETS = ["LAST_HOUR", "LAST_TWENTY_FOUR_HOURS", "TODAY", "YESTERDAY", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS", "THIS_MONTH", "LAST_MONTH", "THIS_YEAR", "LAST_YEAR", "LAST_365_DAYS"] as const;
export type AdminPreset = typeof ADMIN_STATISTICS_PRESETS[number];
export type AdminView = OperationsView;
export type AdminFilters = OperationsFilters;
export type AdminGrouping = "PROVIDER" | "PHYSICAL" | "LOGICAL";
export type AdminOrder = "REQUESTS" | "TOTAL_TOKENS" | "PRICING" | "COST" | "WALLET";
export type AdminDirection = "ASC" | "DESC";
export type AdminOptionKind = "PROVIDER" | "PHYSICAL" | "PRIMARY" | "LOGICAL" | "USER" | "KEY";
export type AdminMoneyMetric = "pricing" | "cost" | "wallet";
export type AdminCurrency = "USD" | "CNY";
export interface AdminDefinition { statistics_epoch: number; quality_version: number; histogram_version: number }
export interface AdminCustomTime { kind: "CUSTOM"; start_local: string; end_local: string; start_offset_seconds?: number | null; end_offset_seconds?: number | null }
export type AdminTimeSelection = { kind: "PRESET"; preset: AdminPreset } | AdminCustomTime;
export interface AdminTimeInput { time?: AdminTimeSelection; as_of_ms?: number }
export interface AdminTime {
  selection: AdminTimeSelection; timezone: string; as_of_ms: number;
  current: StatisticsRange; previous: StatisticsRange | null;
  previous_unavailable: "BEFORE_EPOCH" | "EMPTY_CALENDAR_PERIOD" | null;
  granularity: "MINUTE" | "FIVE_MINUTE" | "HOUR" | "DAY" | "MONTH";
  adjustments: { ambiguous_offset_resolved: boolean; nonexistent_time_shifted: boolean; end_clamped_to_period: boolean; length_differs: boolean };
}
export interface AdminTimePlan extends AdminTime { current_buckets: StatisticsBucket[] }
export interface AdminContext {
  definition: AdminDefinition; timezone: string; server_time_ms: number;
  max_range_days: number; max_points: number; presets: AdminPreset[];
  granularities: AdminTime["granularity"][]; model_page_sizes: (20 | 50 | 100)[];
}
export interface AdminReadInput extends AdminTimeInput { view?: AdminView; filters?: AdminFilters; expected_definition?: AdminDefinition }
export interface AdminHomeInput { as_of_ms?: number; expected_definition?: AdminDefinition }
export interface AdminModelsInput extends AdminReadInput { grouping?: AdminGrouping; order?: AdminOrder; direction?: AdminDirection; page?: { limit: 20 | 50 | 100; offset: number } }
export interface AdminOptionsInput extends AdminReadInput { kind: AdminOptionKind; search?: string; page?: { limit: number; offset: number } }
export interface AdminRatio { numerator: string; denominator: string }
export interface AdminAmount { currency: AdminCurrency; amount_picos: string; usd_amount_picos: string }
export interface AdminSummary {
  requests: { total: string; success: string; error: string; cancelled: string };
  success_rate: AdminRatio | null;
  usage: Record<"total" | "input" | "output" | "uncached_input" | "cache_read_input" | "cache_write_input" | "input_images" | "output_images", StatisticsKnownQuantity> & { cache_ratio: { read_tokens: string; total_input_tokens: string; valid_samples: string } };
  money: Record<AdminMoneyMetric, AdminAmount[]>;
}
export interface AdminRate { output_tokens: string; interval_ms: string; valid_samples: string; missing_samples: string; not_applicable_samples: string }
export interface AdminPerformance { total_duration_mean_ms: AdminRatio | null; ttft_mean_ms: AdminRatio | null; generation_output_rate: AdminRate; end_to_end_output_rate: AdminRate }
export interface AdminQuantile { lower_ms: string; upper_ms: string | null; overflow: boolean; sample_count: string; rank: string; unstable: boolean }
export interface AdminTiming { valid_samples: string; missing_samples: string; not_applicable_samples: string; sum_ms: string; min_ms: string | null; max_ms: string | null; mean_ms: AdminRatio | null; p95: AdminQuantile | null; p99: AdminQuantile | null }
export interface AdminQuality { total_duration: AdminTiming; first_response: AdminTiming; ttft: AdminTiming; generation_output_rate: AdminRate; end_to_end_output_rate: AdminRate }
export interface AdminMeta { definition: AdminDefinition; view: AdminView; query_complete: true; time: AdminTime }
export interface AdminTrendPoint { bucket: StatisticsBucket; summary: AdminSummary }
export interface AdminCurrent extends AdminMeta { summary: AdminSummary; performance: AdminPerformance | null; trend: AdminTrendPoint[] }
export interface AdminPrevious extends AdminMeta { summary: AdminSummary }
export interface AdminAnalysis extends AdminMeta { view: "REQUEST"; quality: AdminQuality }
export interface AdminModelRow { group: { kind: AdminGrouping | "PHYSICAL_DIRECT" | "UNKNOWN"; id: string | null }; name: string | null; provider_name: string | null; enabled: boolean | null; deleted: boolean; current: AdminSummary; previous: AdminSummary | null }
export interface AdminModels extends AdminMeta { grouping: AdminGrouping; total: string; page: { limit: number; offset: number }; items: AdminModelRow[] }
export interface AdminOption { id: string; name: string | null }
export interface AdminOptions extends AdminMeta { kind: AdminOptionKind; total: string; page: { limit: number; offset: number }; items: AdminOption[] }
export interface AdminOverview { definition: AdminDefinition; query_complete: true; resources: Record<"providers" | "models" | "logical_models" | "rate_cards" | "user_groups" | "users" | "enabled_users", string> }
export interface AdminHome { definition: AdminDefinition; view: "REQUEST"; as_of_ms: number; range: StatisticsRange | null; scope: "TODAY" | "RETAINED_HISTORY"; query_complete: true; summary: AdminSummary }
