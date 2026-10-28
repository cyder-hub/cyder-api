export * from "./selfStatisticsChunks.ts";
export const SELF_STATISTICS_PRESETS = ["TODAY", "YESTERDAY", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS", "THIS_MONTH", "LAST_MONTH"] as const;
export type SelfStatisticsPreset = typeof SELF_STATISTICS_PRESETS[number];
export type SelfStatisticsGrouping = "PHYSICAL" | "LOGICAL";
export type SelfStatisticsOperation = "CONVERSATION" | "IMAGE_GENERATION" | "IMAGE_EDIT" | "EMBEDDING" | "RERANK" | "COUNT_TOKENS";
export type SelfStatisticsModel = { kind: SelfStatisticsGrouping; id: string };
export interface SelfStatisticsFilters { model?: SelfStatisticsModel | null; api_key_id?: string | null; operation?: SelfStatisticsOperation | null }
export interface SelfStatisticsPage { limit: number; offset: number }
export interface SelfStatisticsTokenValue { known_sum: string; known_samples: string; unknown_samples: string }
export type SelfStatisticsOptionKind = "PHYSICAL" | "LOGICAL" | "API_KEY" | "OPERATION";
export type SelfStatisticsOption = ({ kind: "PHYSICAL" | "LOGICAL" | "API_KEY"; id: string } | { kind: "OPERATION"; operation: SelfStatisticsOperation }) & { name: string };
export interface SelfStatisticsContextInput { preset?: SelfStatisticsPreset; kind: SelfStatisticsOptionKind; search?: string; limit?: number; offset?: number }
export interface SelfStatisticsContext {
  preset: SelfStatisticsPreset; presets: SelfStatisticsPreset[]; timezone: string; as_of_ms: number;
  range: { start_ms: number; end_ms: number }; kind: SelfStatisticsOptionKind;
  max_points: number; max_group_rows: number;
  options: { items: SelfStatisticsOption[]; total: number; limit: number; offset: number };
}
