import { request } from "./http";
import type { SelfCreditCycles, SelfCreditSummary, SelfCreditTransactions } from "./types/selfCredit";

export function getSelfCreditSummary(signal?: AbortSignal,parent?:string): Promise<SelfCreditSummary> {
  return request.get("/api/me/credit-account", { signal,_cyderPerformanceParent:parent });
}
export function getSelfCreditTransactions(cursor?: string | null, signal?: AbortSignal,parent?:string): Promise<SelfCreditTransactions> {
  return request.get("/api/me/credit-account/transactions", { params: { cursor: cursor ?? undefined, limit: 50 }, signal,_cyderPerformanceParent:parent });
}

export async function getSelfCreditChanges(cursor?: string | null, signal?: AbortSignal, parent?: string): Promise<SelfCreditTransactions> {
  type Changes = Omit<SelfCreditTransactions, "items"> & { items: Omit<SelfCreditTransactions["items"][number], "cycle" | "request_id">[] };
  const page = await request.get<Changes, Changes>("/api/me/credit-account/changes", { params: { cursor: cursor ?? undefined, limit: 50 }, signal, _cyderPerformanceParent: parent });
  return { ...page, items: page.items.map(item => ({ ...item, request_id: null, cycle: null })) };
}

export function getSelfCreditCycles(cursor?: string | null, signal?: AbortSignal, parent?: string): Promise<SelfCreditCycles> {
  return request.get("/api/me/credit-account/cycles", { params: { cursor: cursor ?? undefined, limit: 50 }, signal, _cyderPerformanceParent: parent });
}
