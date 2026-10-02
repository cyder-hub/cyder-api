export const SELF_STATISTICS_PRESETS = ["TODAY", "YESTERDAY", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS", "THIS_MONTH", "LAST_MONTH"] as const;
export type SelfStatisticsPreset = typeof SELF_STATISTICS_PRESETS[number];
export type SelfStatisticsGrouping = "PHYSICAL" | "LOGICAL";
export type SelfStatisticsOperation = "CONVERSATION" | "IMAGE_GENERATION" | "IMAGE_EDIT" | "EMBEDDING" | "RERANK" | "COUNT_TOKENS";
export type SelfStatisticsModel = { kind: SelfStatisticsGrouping; id: string };
export interface SelfStatisticsFilters { model?: SelfStatisticsModel | null; api_key_id?: string | null; operation?: SelfStatisticsOperation | null }
export interface SelfStatisticsPage { limit: number; offset: number }
export interface SelfStatisticsUsageInput {
  preset: SelfStatisticsPreset;
  filters: SelfStatisticsFilters;
  physical_page: SelfStatisticsPage;
  logical_page: SelfStatisticsPage;
}
export interface SelfStatisticsTokenValue { known_sum: string; known_samples: number; unknown_samples: number }
export interface SelfStatisticsTotals {
  requests: { total: number; success: number; failed: number; error: number; cancelled: number };
  tokens: {
    input: SelfStatisticsTokenValue; uncached_input: SelfStatisticsTokenValue;
    cache_write_input: SelfStatisticsTokenValue; cache_read_input: SelfStatisticsTokenValue;
    output: SelfStatisticsTokenValue;
    cache_ratio: { read_tokens: string; total_input_tokens: string; valid_components: number };
  };
  wallet: {
    currency: "USD" | "CNY";
    known_debit_picos: string; known_debit: string; complete_debit_picos: string | null;
    state: "INCOMPLETE" | "NO_REQUESTS" | "UNKNOWN" | "PARTIAL" | "KNOWN";
    known_requests: number; unknown_requests: number; pending_requests: number; partial_requests: number;
  };
}
export type SelfStatisticsGroup = ({ kind: "PHYSICAL" | "LOGICAL"; id: string } | { kind: "PHYSICAL_DIRECT" | "UNKNOWN" }) & { name: string | null; totals: SelfStatisticsTotals };
export interface SelfStatisticsGroupPage extends SelfStatisticsPage { items: SelfStatisticsGroup[]; total: number }
export interface SelfStatisticsUsage {
  preset: SelfStatisticsPreset; timezone: string; as_of_ms: number;
  range: { start_ms: number; end_ms: number };
  granularity: "FIVE_MINUTE" | "HOUR" | "DAY";
  filters: SelfStatisticsFilters;
  projection: { mode: "READY" | "BUILDING" | "LAGGING"; coverage_complete: boolean; pending_count: number; awaiting_usd_count: number; data_updated_at: number | null };
  snapshot_revision: string; totals: SelfStatisticsTotals;
  trend: Array<{ start_ms: number; end_ms: number; local_start: string; utc_offset_seconds: number; partial_start: boolean; partial_end: boolean; totals: SelfStatisticsTotals }>;
  physical: SelfStatisticsGroupPage; logical: SelfStatisticsGroupPage;
}
export type SelfStatisticsOptionKind = "PHYSICAL" | "LOGICAL" | "API_KEY" | "OPERATION";
export type SelfStatisticsOption = ({ kind: "PHYSICAL" | "LOGICAL" | "API_KEY"; id: string } | { kind: "OPERATION"; operation: SelfStatisticsOperation }) & { name: string };
export interface SelfStatisticsContextInput { preset: SelfStatisticsPreset; kind: SelfStatisticsOptionKind; search?: string; limit?: number; offset?: number }
export interface SelfStatisticsContext {
  preset: SelfStatisticsPreset; presets: SelfStatisticsPreset[]; timezone: string; as_of_ms: number;
  range: { start_ms: number; end_ms: number }; kind: SelfStatisticsOptionKind;
  max_points: number; max_group_rows: number;
  options: { items: SelfStatisticsOption[]; total: number; limit: number; offset: number };
}
