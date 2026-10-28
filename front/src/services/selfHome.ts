import { request } from "./http";
import type { SelfOverview } from "./types/self";
import type { SelfStatisticsToday, SelfStatisticsLifetime } from "./types/selfStatistics";

export function getSelfToday(signal?: AbortSignal, parent?: string): Promise<SelfStatisticsToday> {
  return request.get("/api/me/statistics/today", { signal, _cyderPerformanceParent: parent });
}
export function getSelfLifetime(signal?: AbortSignal, parent?: string): Promise<SelfStatisticsLifetime> {
  return request.get("/api/me/statistics/lifetime", { signal, _cyderPerformanceParent: parent });
}

export function getSelfOverview(signal?: AbortSignal,parent?:string): Promise<SelfOverview> {
  return request.get("/api/me/overview", { signal, _cyderPerformanceParent:parent });
}
