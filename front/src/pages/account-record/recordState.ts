import type { SelfRecordOption } from "../../services/types/selfRecords";
import { formatIntegerString, formatTps } from "../../utils/exactAmounts.ts";
import { calculateRecordCacheRate, calculateRecordTokensPerSecond, type RecordSpeedInput } from "../record/composables/recordListPresentation.ts";

export function recordDecimalText(value: string | null | undefined): string | null {
  return value == null ? null : value.replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "");
}

export function recordTokenText(value: string | null | undefined, locale?: string): string | null {
  return formatIntegerString(value, locale);
}

export function recordKeyText(record: { key_name: string; key_mask: string }): string {
  return `${record.key_name} ${record.key_mask}`;
}

export function recordDisplayModelName(record: {
  provider_name?: string | null;
  requested_model_name: string | null;
  physical_model_name: string | null;
  logical_model_name: string | null;
}): string {
  if (record.logical_model_name) {
    return record.requested_model_name || record.logical_model_name;
  }
  if (record.provider_name && record.requested_model_name) {
    if (record.physical_model_name && record.requested_model_name.endsWith(`/${record.physical_model_name}`)) {
      return record.physical_model_name;
    }
    const slash = record.requested_model_name.indexOf("/");
    if (slash > 0 && slash < record.requested_model_name.length - 1) {
      return record.requested_model_name.slice(slash + 1);
    }
    return record.requested_model_name;
  }
  return record.requested_model_name ?? record.physical_model_name ?? "/";
}

export function recordSecondsText(value: number | null | undefined): string | null {
  if (value == null || !Number.isSafeInteger(value) || value < 0) return null;
  const milliseconds = BigInt(value);
  const fraction = String(milliseconds % 1000n).padStart(3, "0").replace(/0+$/, "");
  return `${milliseconds / 1000n}${fraction ? `.${fraction}` : ""}`;
}

export function recordSpeedText(record: Omit<RecordSpeedInput, "primary_output_tokens"> & { usage: { primary_output_tokens: string | null } }): string | null {
  const speed = calculateRecordTokensPerSecond({ ...record, primary_output_tokens: record.usage.primary_output_tokens });
  if (!speed) return null;
  const value = formatTps(speed.value);
  return `${speed.approximate ? "≈" : ""}${value}`;
}

export function recordCacheText(usage: { known_cache_read_input_tokens: string | null; known_input_tokens: string | null }): string | null {
  const ratio = calculateRecordCacheRate(usage.known_cache_read_input_tokens, usage.known_input_tokens);
  return ratio === null ? null : `${recordDecimalText((ratio * 100).toFixed(1))}%`;
}

export interface SelfRecordFilters {
  model_id?: number | string;
  api_key_id?: number | string;
  logical_model_id?: number | string;
  status?: "SUCCESS" | "ERROR" | "CANCELLED";
  operation?: "CONVERSATION" | "IMAGE_GENERATION" | "IMAGE_EDIT" | "EMBEDDING" | "RERANK" | "COUNT_TOKENS";
  downstream_protocol?: "OPENAI" | "RESPONSES" | "ANTHROPIC" | "GEMINI";
  received_at_from?: number;
  received_at_to?: number;
}

export const RECORD_OPERATIONS = ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS"] as const;
export const RECORD_PROTOCOLS = ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"] as const;
export const RECORD_STATUSES = ["SUCCESS", "ERROR", "CANCELLED"] as const;

/** Calendar/time values are local wall time; only valid values create UTC bounds. */
export function recordTimeBounds(from: string, to: string): Pick<SelfRecordFilters, "received_at_from" | "received_at_to"> | null {
  const parse = (value: string): number | undefined => {
    if (!value) return undefined;
    const parts = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,3}))?)?$/.exec(value);
    if (!parts) return NaN;
    const date = new Date(value), [year, month, day, hour, minute, second] = parts.slice(1, 7).map(part => Number(part ?? 0));
    if (date.getFullYear() !== year || date.getMonth() + 1 !== month || date.getDate() !== day
      || date.getHours() !== hour || date.getMinutes() !== minute || date.getSeconds() !== second) return NaN;
    return date.getTime();
  };
  const start = parse(from), end = parse(to);
  if ((start !== undefined && (!Number.isFinite(start) || start < 0))
    || (end !== undefined && (!Number.isFinite(end) || end < 0))
    || (start !== undefined && end !== undefined && end <= start)) return null;
  return { received_at_from: start, received_at_to: end };
}

export function recordModelGroups(options: readonly SelfRecordOption[]): Array<{ key: string; name: string | null; models: SelfRecordOption[] }> {
  const groups = new Map<string, { key: string; name: string | null; models: SelfRecordOption[] }>();
  const seen = new Set<string>();
  for (const option of options) {
    if (option.kind !== "PHYSICAL" || seen.has(option.id)) continue;
    seen.add(option.id);
    const key = option.provider_id ?? option.provider_name ?? "UNKNOWN";
    const group = groups.get(key) ?? { key, name: option.provider_name, models: [] };
    group.models.push(option); groups.set(key, group);
  }
  return [...groups.values()];
}

export function recordModelSelection(filters: SelfRecordFilters, option: SelfRecordOption | null): SelfRecordFilters {
  const next = { ...filters };
  delete next.model_id; delete next.logical_model_id;
  if (option) next[option.kind === "PHYSICAL" ? "model_id" : "logical_model_id"] = option.id;
  return next;
}

export function recordDateTimePart(value: string, part: "date" | "hour" | "minute" | "second"): string {
  if (part === "date") return value.slice(0, 10);
  const offset = { hour: 11, minute: 14, second: 17 }[part];
  return value.slice(offset, offset + 2) || "00";
}

export function recordDateTimeChange(value: string, part: "date" | "time" | "hour" | "minute" | "second", next: string): string {
  const date = part === "date" ? next : recordDateTimePart(value, "date");
  if (!date) return "";
  if (part === "time") return `${date}T${next}${/\.\d{1,3}$/.exec(value)?.[0] ?? ""}`;
  const time = (["hour", "minute", "second"] as const).map(unit => unit === part ? next : recordDateTimePart(value, unit)).join(":");
  const fraction = /\.\d{1,3}$/.exec(value)?.[0] ?? "";
  return `${date}T${time}${fraction}`;
}

export function recordOptionLabel(option: { kind: "PHYSICAL" | "LOGICAL"; name: string; provider_name: string | null }): string {
  return option.kind === "PHYSICAL" ? `${option.provider_name ?? "?"} / ${option.name}` : option.name;
}

export function recordConsumptionText(value: { state: string; currency: string | null; amount: string | null }): string {
  if (value.amount !== null) {
    return value.currency === null ? value.amount : `${value.currency} ${value.amount}`;
  }
  return value.state;
}

/** Retained-list deep links accept exact IDs and boundaries, never ownership fields. */
export function recordFiltersFromQuery(query: Record<string, unknown>): SelfRecordFilters {
  const result: SelfRecordFilters = {};
  for (const key of ["model_id", "logical_model_id", "api_key_id"] as const) {
    const value = query[key];
    if (typeof value === "string" && /^[1-9][0-9]{0,18}$/.test(value) && BigInt(value) <= 9223372036854775807n) result[key] = value;
  }
  if (typeof query.operation === "string" && RECORD_OPERATIONS.includes(query.operation as typeof RECORD_OPERATIONS[number])) result.operation = query.operation as SelfRecordFilters["operation"];
  if (typeof query.status === "string" && RECORD_STATUSES.includes(query.status as typeof RECORD_STATUSES[number])) result.status = query.status as SelfRecordFilters["status"];
  if (typeof query.downstream_protocol === "string" && RECORD_PROTOCOLS.includes(query.downstream_protocol as typeof RECORD_PROTOCOLS[number])) result.downstream_protocol = query.downstream_protocol as SelfRecordFilters["downstream_protocol"];
  for (const key of ["received_at_from", "received_at_to"] as const) {
    const value = query[key];
    if (typeof value === "string" && /^(0|[1-9][0-9]{0,15})$/.test(value) && Number.isSafeInteger(Number(value))) result[key] = Number(value);
  }
  if (result.received_at_from !== undefined && result.received_at_to !== undefined && result.received_at_to <= result.received_at_from) {
    delete result.received_at_from; delete result.received_at_to;
  }
  return result;
}

export function recordRequestIdFromQuery(query: Record<string, unknown>): string {
  const value = query.request_id;
  return typeof value === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value) ? value.toLowerCase() : "";
}

export function recordDetailUnavailable(error: unknown): boolean {
  if (!error || typeof error !== "object" || !("response" in error)) return false;
  const response = error.response as { status?: number; data?: { code?: number } } | undefined;
  return response?.status === 404 || response?.data?.code === 1424;
}

export function recordRouteFiltersChanged(query: Record<string, unknown>, previous: Record<string, unknown>): boolean {
  return JSON.stringify(recordFiltersFromQuery(query)) !== JSON.stringify(recordFiltersFromQuery(previous));
}
