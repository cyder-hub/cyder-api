import { hasUnpairedSurrogate } from "../search/literalScanner.ts";
import type { SseLogicalRecord } from "./parser.ts";

export const SSE_FILTER_MAX_UTF8_BYTES = 4 * 1024;
export const SSE_MAX_MATCHED_RECORDS = 1_000;

export type SseFilterErrorCode =
  | "filter-byte-limit"
  | "unpaired-surrogate";

export class SseFilterError extends Error {
  readonly code: SseFilterErrorCode;
  readonly field: "event" | "id" | "data";

  constructor(
    code: SseFilterErrorCode,
    field: "event" | "id" | "data",
  ) {
    super(`invalid SSE ${field} filter: ${code}`);
    this.name = "SseFilterError";
    this.code = code;
    this.field = field;
  }
}

export interface SseRecordFilters {
  dispatch: "all" | "dispatched" | "non-dispatched";
  event: string;
  id: string;
  data: string;
}

const encoder = new TextEncoder();

export function validateSseTextFilter(
  value: string,
  field: "event" | "id" | "data",
): number {
  if (hasUnpairedSurrogate(value)) {
    throw new SseFilterError("unpaired-surrogate", field);
  }
  const bytes = encoder.encode(value).byteLength;
  if (bytes > SSE_FILTER_MAX_UTF8_BYTES) {
    throw new SseFilterError("filter-byte-limit", field);
  }
  return bytes;
}

export function validateSseFilters(filters: SseRecordFilters): void {
  validateSseTextFilter(filters.event, "event");
  validateSseTextFilter(filters.id, "id");
  validateSseTextFilter(filters.data, "data");
}

export function sseRecordMatches(
  record: SseLogicalRecord,
  filters: SseRecordFilters,
): boolean {
  if (
    (filters.dispatch === "dispatched" && !record.dispatched) ||
    (filters.dispatch === "non-dispatched" && record.dispatched)
  ) {
    return false;
  }
  if (filters.event !== "" && record.event !== filters.event) return false;
  if (filters.id !== "" && record.id !== filters.id) return false;
  if (filters.data !== "" && !record.data.includes(filters.data)) return false;
  return true;
}
