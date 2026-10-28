import { SELF_STATISTICS_TIME_PRESETS } from "../../services/types/selfStatisticsChunks.ts";
import type { SelfStatisticsFilters, SelfStatisticsGrouping, SelfStatisticsModelOrder, SelfStatisticsOperation, SelfStatisticsTimeSelection } from "../../services/types/selfStatistics.ts";

export interface SelfAnalysisQuery {
  time: SelfStatisticsTimeSelection;
  filters: SelfStatisticsFilters;
  grouping: SelfStatisticsGrouping;
  order: SelfStatisticsModelOrder;
  page: number;
}
export type PersonalUrlQuery = Record<string, unknown>;
export const defaultAnalysisQuery = (): SelfAnalysisQuery => ({ time: { kind: "PRESET", preset: "LAST_SEVEN_DAYS" }, filters: {}, grouping: "PHYSICAL", order: "REQUESTS", page: 1 });
const operations: SelfStatisticsOperation[] = ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS"];
const text = (value: unknown) => typeof value === "string" ? value : "";
function id(value: unknown): string | undefined {
  const raw = text(value);
  return /^[1-9]\d{0,18}$/.test(raw) && BigInt(raw) <= 9223372036854775807n ? raw : undefined;
}
function date(value: unknown): string | null {
  const raw = text(value);
  if (!/^\d{4}-\d{2}-\d{2}$/.test(raw) || raw < "1970-01-01") return null;
  const ms = Date.parse(`${raw}T00:00:00Z`);
  return Number.isFinite(ms) && new Date(ms).toISOString().slice(0, 10) === raw ? raw : null;
}
/** Calendar-only validation. The server remains the authority for today's date. */
export function personalCustomDates(start: unknown, end: unknown): SelfStatisticsTimeSelection | null {
  const from = date(start), to = date(end);
  if (!from || !to || to < from || Date.parse(to) - Date.parse(from) > 30 * 86400000) return null;
  return { kind: "CUSTOM", start_date: from, end_date: to };
}
export function parseAnalysisQuery(raw: PersonalUrlQuery): SelfAnalysisQuery {
  const result = defaultAnalysisQuery(), preset = text(raw.preset);
  if (preset === "CUSTOM") result.time = personalCustomDates(raw.from, raw.to) ?? result.time;
  else if (SELF_STATISTICS_TIME_PRESETS.includes(preset as typeof SELF_STATISTICS_TIME_PRESETS[number])) result.time = { kind: "PRESET", preset: preset as typeof SELF_STATISTICS_TIME_PRESETS[number] };
  const modelId = id(raw.model_id), key = id(raw.api_key_id), kind = text(raw.model_kind);
  if (modelId && (kind === "PHYSICAL" || kind === "LOGICAL")) result.filters.model = { kind, id: modelId };
  if (key) result.filters.api_key_id = key;
  if (operations.includes(text(raw.operation) as SelfStatisticsOperation)) result.filters.operation = text(raw.operation) as SelfStatisticsOperation;
  if (raw.group === "LOGICAL") result.grouping = "LOGICAL";
  if (raw.sort === "TOTAL_TOKENS" || raw.sort === "WALLET_DEBIT") result.order = raw.sort;
  const page = text(raw.page);
  if (/^[1-9]\d{0,13}$/.test(page) && Number.isSafeInteger((Number(page) - 1) * 50)) result.page = Number(page);
  return result;
}
/** Encode only public personal controls; anchors, names and results never enter URLs. */
export function encodeAnalysisQuery(query: SelfAnalysisQuery): Record<string, string> {
  const raw: Record<string, string> = {};
  if (query.time.kind === "CUSTOM") Object.assign(raw, { preset: "CUSTOM", from: query.time.start_date, to: query.time.end_date });
  else if (query.time.preset !== "LAST_SEVEN_DAYS") raw.preset = query.time.preset;
  if (query.filters.model) Object.assign(raw, { model_kind: query.filters.model.kind, model_id: query.filters.model.id });
  if (query.filters.api_key_id) raw.api_key_id = query.filters.api_key_id;
  if (query.filters.operation) raw.operation = query.filters.operation;
  if (query.grouping !== "PHYSICAL") raw.group = query.grouping;
  if (query.order !== "REQUESTS") raw.sort = query.order;
  if (query.page !== 1) raw.page = String(query.page);
  return raw;
}
export const analysisBusinessSignature = (query: SelfAnalysisQuery) => JSON.stringify([query.time, query.filters.model ?? null, query.filters.api_key_id ?? null, query.filters.operation ?? null]);
export const analysisModelsSignature = (query: SelfAnalysisQuery) => JSON.stringify([query.grouping, query.order, query.page]);
