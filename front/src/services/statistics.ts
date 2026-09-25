import { request } from "./http";
import type {
  StatisticsContext,
  StatisticsEntityKind,
  StatisticsMoneyMetric,
  StatisticsPage,
  StatisticsResolveRequest,
  StatisticsResolvedRange,
  StatisticsUsageRequest,
} from "./types/statistics";

const BASE = "/ai/manager/api/statistics";

export function getStatisticsContext(
  query: {
    entity_kind?: StatisticsEntityKind;
    search?: string;
    offset?: number;
    limit?: number;
  } = {},
  signal?: AbortSignal,
): Promise<StatisticsContext> {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) {
    if (value !== undefined && value !== "") params.set(key, String(value));
  }
  return request.get(`${BASE}/context${params.size ? `?${params}` : ""}`, { signal });
}

export function resolveStatisticsRange(
  payload: StatisticsResolveRequest,
  signal?: AbortSignal,
): Promise<StatisticsResolvedRange> {
  return request.post(`${BASE}/resolve-range`, payload, { signal });
}

export function getHomeStatistics(
  metric: Extract<StatisticsMoneyMetric, "VALUATION" | "COST">,
  signal?: AbortSignal,
): Promise<StatisticsPage> {
  return request.post(`${BASE}/home`, { metric }, { signal });
}

export function getUsageStatistics(
  payload: StatisticsUsageRequest,
  signal?: AbortSignal,
): Promise<StatisticsPage> {
  return request.post(`${BASE}/usage`, payload, { signal });
}
