import { request } from "./http";
import type { SelfCreditSummary, SelfCreditTransactions } from "./types/selfCredit";

export function getSelfCreditSummary(signal?: AbortSignal): Promise<SelfCreditSummary> {
  return request.get("/api/me/credit-account", { signal });
}
export function getSelfCreditTransactions(cursor?: string | null, signal?: AbortSignal): Promise<SelfCreditTransactions> {
  return request.get("/api/me/credit-account/transactions", { params: { cursor: cursor ?? undefined, limit: 50 }, signal });
}
