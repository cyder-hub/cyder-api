import { request } from "./http";
import type { SelfStatisticsContext, SelfStatisticsContextInput, SelfStatisticsUsage, SelfStatisticsUsageInput } from "./types/selfStatistics";

export function getSelfUsageStatistics(input: SelfStatisticsUsageInput, signal?: AbortSignal,parent?:string): Promise<SelfStatisticsUsage> {
  return request.post("/api/me/statistics/usage", input, { signal, _cyderPerformanceParent:parent });
}
export function getSelfStatisticsContext(input: SelfStatisticsContextInput, signal?: AbortSignal): Promise<SelfStatisticsContext> {
  return request.get("/api/me/statistics/context", { params: input, signal });
}
