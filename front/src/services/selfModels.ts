import { request } from "./http";
import type { SelfModelFilters, SelfModelPage, SelfModelPrices } from "./types/selfModels";

export function listSelfModels(filters: SelfModelFilters, signal?: AbortSignal): Promise<SelfModelPage> {
  return request.get("/api/me/models", { params: filters, signal });
}

export function getSelfModelPrices(modelId: number, signal?: AbortSignal): Promise<SelfModelPrices> {
  return request.get(`/api/me/models/${modelId}/prices`, { signal });
}
