import { ADMIN_STATISTICS_PRESETS } from "../services/types/adminStatistics.ts";
import type { AdminCustomTime, AdminDirection, AdminFilters, AdminGrouping, AdminOrder, AdminTimeSelection, AdminView } from "../services/types/adminStatistics.ts";
import { OPERATIONS_FAILURE_CATEGORIES, OPERATIONS_RESPONSE_MODES, OPERATIONS_TRAFFIC_SOURCES } from "../services/types/operationsStatistics.ts";

export interface AdminStatisticsQuery {
  time: AdminTimeSelection; view: AdminView; filters: AdminFilters;
  grouping: AdminGrouping; order: AdminOrder; direction: AdminDirection;
  page: { limit: 20 | 50 | 100; offset: number };
}
export type AdminUrlQuery = string | URLSearchParams | Record<string, unknown>;
export const defaultAdminQuery = (): AdminStatisticsQuery => ({ time: { kind: "PRESET", preset: "LAST_SEVEN_DAYS" }, view: "REQUEST", filters: {}, grouping: "PROVIDER", order: "REQUESTS", direction: "DESC", page: { limit: 50, offset: 0 } });
const identities = { st_user: "user_id", st_api_key: "api_key_id", st_provider: "provider_id", st_model: "physical_model_id", st_primary: "primary_model_id", st_logical: "logical_model_id" } as const;
const enumerations = {
  st_protocol: ["protocol", ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"]],
  st_operation: ["operation", ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS"]],
  st_status: ["status", ["SUCCESS", "ERROR", "CANCELLED"]],
  st_response_mode: ["response_mode", OPERATIONS_RESPONSE_MODES], st_source: ["source", OPERATIONS_TRAFFIC_SOURCES],
  st_failure: ["failure_category", OPERATIONS_FAILURE_CATEGORIES],
  st_channel_api: ["channel_api", ["responses", "chat_completions", "images_generations", "images_edits", "embeddings", "messages", "generate_content", "count_tokens", "openai_chat", "openai_embeddings", "rerank"]],
} as const;
export function adminIdentity(value: unknown): string | undefined {
  return typeof value === "string" && /^[1-9]\d{0,18}$/.test(value) && BigInt(value) <= 9223372036854775807n ? value : undefined;
}
function offset(value: unknown): number | undefined {
  if (typeof value !== "string" || !/^-?(0|[1-9]\d*)$/.test(value)) return undefined;
  const n = Number(value); return Number.isSafeInteger(n) && Math.abs(n) <= 86400 ? n : undefined;
}
function local(value: unknown): value is string {
  if (typeof value !== "string" || !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d$/.test(value)) return false;
  const ms = Date.parse(`${value}Z`);
  return Number.isFinite(ms) && new Date(ms).toISOString().slice(0, 19) === value;
}
/** Validate syntax and calendar only; the server owns timezone, DST and range bounds. */
export function adminCustomTime(value: AdminCustomTime): AdminCustomTime | null {
  if (!local(value.start_local) || !local(value.end_local)) return null;
  for (const n of [value.start_offset_seconds, value.end_offset_seconds]) if (n != null && (!Number.isInteger(n) || Math.abs(n) > 86400)) return null;
  return { kind: "CUSTOM", start_local: value.start_local, end_local: value.end_local,
    ...(value.start_offset_seconds != null ? { start_offset_seconds: value.start_offset_seconds } : {}),
    ...(value.end_offset_seconds != null ? { end_offset_seconds: value.end_offset_seconds } : {}) };
}
export function parseAdminQuery(raw: AdminUrlQuery): AdminStatisticsQuery {
  const source = typeof raw === "string" ? new URLSearchParams(raw) : raw;
  const get = (key: string): string | undefined => {
    if (source instanceof URLSearchParams) { const values = source.getAll(key); return values.length === 1 ? values[0] : undefined; }
    return typeof source[key] === "string" ? source[key] : undefined;
  };
  const result = defaultAdminQuery(), preset = get("st_preset");
  if (get("st_time") === "CUSTOM") {
    result.time = adminCustomTime({ kind: "CUSTOM", start_local: get("st_start") ?? "", end_local: get("st_end") ?? "", start_offset_seconds: offset(get("st_start_offset")), end_offset_seconds: offset(get("st_end_offset")) }) ?? result.time;
  } else if (get("st_time") !== "ABSOLUTE" && ADMIN_STATISTICS_PRESETS.includes(preset as typeof ADMIN_STATISTICS_PRESETS[number])) result.time = { kind: "PRESET", preset: preset as typeof ADMIN_STATISTICS_PRESETS[number] };
  if (get("st_view") === "COMPONENT") result.view = "COMPONENT";
  for (const [url, key] of Object.entries(identities)) { const id = adminIdentity(get(url)); if (id) result.filters[key] = id; }
  for (const [url, [key, allowed]] of Object.entries(enumerations)) { const value = get(url); if (value && (allowed as readonly string[]).includes(value)) Object.assign(result.filters, { [key]: value }); }
  const grouping = get("st_grouping"), order = get("st_order");
  if (grouping === "PHYSICAL" || grouping === "LOGICAL") result.grouping = grouping;
  if (["TOTAL_TOKENS", "PRICING", "COST", "WALLET"].includes(order ?? "")) result.order = order as AdminOrder;
  if (get("st_direction") === "ASC") result.direction = "ASC";
  const limit = Number(get("st_limit")), start = get("st_offset");
  if (limit === 20 || limit === 50 || limit === 100) result.page.limit = limit;
  if (start && /^(0|[1-9]\d*)$/.test(start) && Number.isSafeInteger(Number(start))) result.page.offset = Number(start);
  return result;
}
/** Anchors, draft text, names, results and retired chart/amount controls never enter URLs. */
export function encodeAdminQuery(query: AdminStatisticsQuery): Record<string, string> {
  const raw: Record<string, string> = {};
  if (query.time.kind === "CUSTOM") {
    Object.assign(raw, { st_time: "CUSTOM", st_start: query.time.start_local, st_end: query.time.end_local });
    if (query.time.start_offset_seconds != null) raw.st_start_offset = String(query.time.start_offset_seconds);
    if (query.time.end_offset_seconds != null) raw.st_end_offset = String(query.time.end_offset_seconds);
  } else if (query.time.preset !== "LAST_SEVEN_DAYS") Object.assign(raw, { st_time: "PRESET", st_preset: query.time.preset });
  if (query.view !== "REQUEST") raw.st_view = query.view;
  for (const [url, key] of Object.entries(identities)) if (query.filters[key]) raw[url] = query.filters[key]!;
  for (const [url, [key]] of Object.entries(enumerations)) if (query.filters[key]) raw[url] = query.filters[key]!;
  if (query.grouping !== "PROVIDER") raw.st_grouping = query.grouping;
  if (query.order !== "REQUESTS") raw.st_order = query.order;
  if (query.direction !== "DESC") raw.st_direction = query.direction;
  if (query.page.limit !== 50) raw.st_limit = String(query.page.limit);
  if (query.page.offset) raw.st_offset = String(query.page.offset);
  return raw;
}
export const adminBusinessSignature = (query: AdminStatisticsQuery) => JSON.stringify([query.time, query.view, query.filters]);
export const adminModelsSignature = (query: AdminStatisticsQuery) => JSON.stringify([query.grouping, query.order, query.direction, query.page]);
