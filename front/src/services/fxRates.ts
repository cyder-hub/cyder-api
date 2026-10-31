import { request } from "./http";
import type {
  FxCurrentRates,
  FxRateFact,
  FxRateFactPage,
  FxRateStatus,
  FxRefreshResult,
  ManualFxRatePayload,
  ManualFxRateResult,
  FxStatePair,
} from "./types";

export function getCurrentFxRates(signal?: AbortSignal, parent?: string): Promise<FxCurrentRates> {
  return request.get("/api/admin/fx-rates/current", { signal, _cyderPerformanceParent: parent });
}

export function getFxRateStatus(): Promise<FxRateStatus> {
  return request.get("/api/admin/fx-rates/status");
}

export function getFxRateFacts(
  cursor: { effectiveAt: number; id: number } | null = null,
  limit = 50,
): Promise<FxRateFactPage> {
  return request.get("/api/admin/fx-rates/facts", {
    params: {
      ...(cursor
        ? { cursor_effective_at: cursor.effectiveAt, cursor_id: cursor.id }
        : {}),
      limit,
    },
  });
}

export function getFxRateFact(id: number): Promise<FxRateFact> {
  return request.get(`/api/admin/fx-rates/facts/${id}`);
}

export function recordManualFxRate(
  payload: ManualFxRatePayload,
): Promise<ManualFxRateResult> {
  return request.post("/api/admin/fx-rates/manual", payload);
}

export function configureAutomaticFxSource(
  expected: FxStatePair,
  enabled: boolean,
): Promise<FxRefreshResult> {
  return request.put("/api/admin/fx-rates/automatic-source", {
    ...expected,
    enabled,
  });
}

export function refreshFxRates(): Promise<FxRefreshResult> {
  return request.post("/api/admin/fx-rates/refresh");
}
