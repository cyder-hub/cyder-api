import { request } from "./http";
import type { CostFactView } from "./types";

const requestCostFactBase = (requestId: string) =>
  `/ai/manager/api/request-records/${encodeURIComponent(requestId)}/cost-facts`;

export function getRequestCostFacts(
  requestId: string,
  signal?: AbortSignal,
): Promise<CostFactView> {
  return request.get(requestCostFactBase(requestId), { signal });
}
