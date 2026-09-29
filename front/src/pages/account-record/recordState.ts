export interface SelfRecordFilters {
  model_id?: number;
  logical_model_id?: number;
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
