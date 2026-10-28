import { request } from "./http";
import type { SelfStatisticsTimeSelection, SelfStatisticsResolvedTime, SelfStatisticsReadInput, SelfStatisticsCurrent, SelfStatisticsPrevious, SelfStatisticsModelsInput, SelfStatisticsModels } from "./types/selfStatistics";
import type { SelfStatisticsContext, SelfStatisticsContextInput } from "./types/selfStatistics";

export function getSelfStatisticsContext(input: SelfStatisticsContextInput, signal?: AbortSignal, parent?: string): Promise<SelfStatisticsContext> {
  return request.get("/api/me/statistics/context", { params: input, signal, _cyderPerformanceParent: parent });
}

export function resolveSelfStatistics(time: SelfStatisticsTimeSelection, signal?: AbortSignal, parent?: string): Promise<SelfStatisticsResolvedTime> {
  return request.post("/api/me/statistics/resolve", { time }, { signal, _cyderPerformanceParent: parent });
}
export function getSelfCurrent(input: SelfStatisticsReadInput, signal?: AbortSignal, parent?: string): Promise<SelfStatisticsCurrent> {
  return request.post("/api/me/statistics/current", input, { signal, _cyderPerformanceParent: parent });
}
export function getSelfPrevious(input: SelfStatisticsReadInput, signal?: AbortSignal, parent?: string): Promise<SelfStatisticsPrevious> {
  return request.post("/api/me/statistics/previous", input, { signal, _cyderPerformanceParent: parent });
}
export function getSelfModelsStatistics(input: SelfStatisticsModelsInput, signal?: AbortSignal, parent?: string): Promise<SelfStatisticsModels> {
  return request.post("/api/me/statistics/models", input, { signal, _cyderPerformanceParent: parent });
}
