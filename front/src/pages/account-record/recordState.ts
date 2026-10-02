export interface SelfRecordFilters {
  model_id?: number | string;
  api_key_id?: number | string;
  logical_model_id?: number | string;
  status?: "SUCCESS" | "ERROR" | "CANCELLED";
  request_source?: "STANDARD" | "ADMIN_DIAGNOSTIC";
  operation?: "CONVERSATION" | "IMAGE_GENERATION" | "IMAGE_EDIT" | "EMBEDDING" | "RERANK" | "COUNT_TOKENS";
  downstream_protocol?: "OPENAI" | "RESPONSES" | "ANTHROPIC" | "GEMINI";
  received_at_from?: number;
  received_at_to?: number;
}

export const RECORD_OPERATIONS = ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS"] as const;
export const RECORD_PROTOCOLS = ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"] as const;
export const RECORD_STATUSES = ["SUCCESS", "ERROR", "CANCELLED"] as const;

/** datetime-local is local wall time. The server receives UTC milliseconds. */
export function recordTimeBounds(from: string, to: string): Pick<SelfRecordFilters, "received_at_from" | "received_at_to"> | null {
  const start = from ? new Date(from).getTime() : undefined;
  const end = to ? new Date(to).getTime() : undefined;
  if ((start !== undefined && (!Number.isFinite(start) || start < 0))
    || (end !== undefined && (!Number.isFinite(end) || end < 0))
    || (start !== undefined && end !== undefined && end <= start)) return null;
  return { received_at_from: start, received_at_to: end };
}

export function recordOptionLabel(option: { kind: "PHYSICAL" | "LOGICAL"; name: string; provider_name: string | null }): string {
  return option.kind === "PHYSICAL" ? `${option.provider_name ?? "?"} / ${option.name}` : option.name;
}

export function recordConsumptionText(value: { state: string; currency: string | null; amount: string | null }): string {
  if ((value.state === "DEBITED" || value.state === "ZERO") && value.currency !== null && value.amount !== null) {
    return `${value.currency} ${value.amount}`;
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
