import { request } from "./http";
import type { SelfCreditCycles, SelfCreditSummary, SelfCreditTransactions } from "./types/selfCredit";

export function getSelfCreditSummary(signal?: AbortSignal,parent?:string): Promise<SelfCreditSummary> {
  return request.get("/api/me/credit-account", { signal,_cyderPerformanceParent:parent });
}
export function getSelfCreditTransactions(cursor?: string | null, signal?: AbortSignal,parent?:string): Promise<SelfCreditTransactions> {
  return request.get("/api/me/credit-account/transactions", { params: { cursor: cursor ?? undefined, limit: 50 }, signal,_cyderPerformanceParent:parent });
}

export function getSelfCreditCycles(cursor?: string | null, signal?: AbortSignal, parent?: string): Promise<SelfCreditCycles> {
  return request.get("/api/me/credit-account/cycles", { params: { cursor: cursor ?? undefined, limit: 50 }, signal, _cyderPerformanceParent: parent });
}
