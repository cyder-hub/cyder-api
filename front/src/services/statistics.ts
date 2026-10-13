import { request } from "./http";
import type {
  StatisticsContext,
  StatisticsPage,
  StatisticsResolveRequest,
  StatisticsResolvedRange,
  StatisticsUsageRequest,
} from "./types/statistics";

const BASE = "/api/admin/statistics";

export function getOperationsStatisticsOptions(
  payload: import("./types/operationsStatistics").OperationsOptionsRequest,
  signal?: AbortSignal,
): Promise<import("./types/operationsStatistics").OperationsOptions> {
  return request.post(`${BASE}/options`, payload, { signal });
}

export function getStatisticsContext(signal?:AbortSignal):Promise<StatisticsContext> {
  return request.get(`${BASE}/context`,{signal});
}

export function resolveStatisticsRange(
  payload: StatisticsResolveRequest,
  signal?: AbortSignal,
): Promise<StatisticsResolvedRange> {
  return request.post(`${BASE}/resolve-range`, payload, { signal });
}

export function getHomeStatistics(
  input: import("./types/operationsStatistics").OperationsHomeRequest,
  signal?: AbortSignal,
  parent?: string,
): Promise<StatisticsPage> {
  return request.post(`${BASE}/home`, input, { signal, _cyderPerformanceParent: parent });
}

export function getUsageStatistics(
  payload: StatisticsUsageRequest,
  signal?: AbortSignal,
  parent?: string,
): Promise<StatisticsPage> {
  return request.post(`${BASE}/usage`, payload, { signal, _cyderPerformanceParent: parent });
}
