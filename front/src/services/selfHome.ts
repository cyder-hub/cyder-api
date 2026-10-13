import { request } from "./http";
import type { SelfHomeStatistics, SelfOverview } from "./types/self";

export function getSelfOverview(signal?: AbortSignal,parent?:string): Promise<SelfOverview> {
  return request.get("/api/me/overview", { signal, _cyderPerformanceParent:parent });
}

export function getSelfHomeStatistics(signal?: AbortSignal,parent?:string): Promise<SelfHomeStatistics> {
  return request.get("/api/me/statistics/home", { signal, _cyderPerformanceParent:parent });
}
