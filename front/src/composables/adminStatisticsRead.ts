import { createPersonalReadBlock } from "../pages/personalRead.ts";
import type { PersonalReadQueue, PersonalReadScope, PersonalReadStatus, PersonalReadValue } from "../pages/personalRead.ts";

export interface AdminReadIssue {
  reason: "INVALID" | "CREDENTIAL" | "ACCESS" | "BUSY" | "TIMEOUT" | "UNAVAILABLE";
  fields: { field: string; reason: string; allowed_offsets_seconds?: [number, number] }[];
}
export type AdminReadValue<T> = PersonalReadValue<T> & { issue: AdminReadIssue | null };
export function adminReadIssue(error: unknown): AdminReadIssue {
  const value = error as { response?: { status?: number; data?: { code?: number; symbol?: string; fields?: AdminReadIssue["fields"] } } } | null;
  const data = value?.response?.data, status = value?.response?.status;
  const reason = status === 401 ? "CREDENTIAL" : status === 403 ? "ACCESS"
    : data?.code === 1001 || status === 400 ? "INVALID"
    : data?.code === 1002 || status === 429 || status === 503 ? "BUSY"
    : status === 408 || status === 504 ? "TIMEOUT" : "UNAVAILABLE";
  return { reason, fields: Array.isArray(data?.fields) ? data.fields.filter(f => typeof f?.field === "string" && typeof f?.reason === "string") : [] };
}
/** Share the console queue and attempt fence; keep management errors out of personal DTOs. */
export function createAdminReadBlock<T>(scope: PersonalReadScope, changed: () => void, queue: PersonalReadQueue) {
  const block = createPersonalReadBlock<T>(scope, changed, queue);
  const state = Object.assign(block.state, { issue: null as AdminReadIssue | null });
  return {
    state,
    interrupt: block.interrupt,
    reset(status: PersonalReadStatus = "idle", keepData = false) { state.issue = null; block.reset(status, keepData); },
    read(fetch: (signal: AbortSignal) => Promise<T>) {
      const generation = scope.generation();
      return block.read(async signal => {
        try { return await fetch(signal); }
        catch (error) { if (!signal.aborted && generation === scope.generation() && !scope.blocked()) state.issue = adminReadIssue(error); throw error; }
      });
    },
  };
}
