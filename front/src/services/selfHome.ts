import { request } from "./http";
import type { SelfHomeStatistics, SelfOverview } from "./types/self";

export function getSelfOverview(signal?: AbortSignal): Promise<SelfOverview> {
  return request.get("/api/me/overview", { signal });
}

export function getSelfHomeStatistics(signal?: AbortSignal): Promise<SelfHomeStatistics> {
  return request.get("/api/me/statistics/home", { signal });
}
