import { request } from "./http";
import type {
  CostFactHistory,
  RerateCostFactPayload,
  RerateCostFactResult,
} from "./types";

const requestCostFactBase = (requestId: string) =>
  `/ai/manager/api/request-records/${encodeURIComponent(requestId)}/cost-facts`;

export function getRequestCostFacts(
  requestId: string,
  signal?: AbortSignal,
): Promise<CostFactHistory> {
  return request.get(requestCostFactBase(requestId), { signal });
}

export function rerateRequestCostFacts(
  requestId: string,
  payload: RerateCostFactPayload,
  signal?: AbortSignal,
): Promise<RerateCostFactResult> {
  return request.post(`${requestCostFactBase(requestId)}/rerate`, payload, {
    signal,
  });
}
