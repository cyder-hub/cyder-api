import { request } from "./http";
import type {
  FxCurrentRates,
  FxRateFact,
  FxRateFactPage,
  FxRateStatus,
  FxRefreshResult,
  ManualFxRatePayload,
  ManualFxRateResult,
} from "./types";

export function getCurrentFxRates(signal?: AbortSignal): Promise<FxCurrentRates> {
  return request.get("/ai/manager/api/fx-rates/current", { signal });
}

export function getFxRateStatus(): Promise<FxRateStatus> {
  return request.get("/ai/manager/api/fx-rates/status");
}

export function getFxRateFacts(
  cursor: { observedAt: number; id: number } | null = null,
  limit = 50,
): Promise<FxRateFactPage> {
  return request.get("/ai/manager/api/fx-rates/facts", {
    params: {
      ...(cursor
        ? { cursor_observed_at: cursor.observedAt, cursor_id: cursor.id }
        : {}),
      limit,
    },
  });
}

export function getFxRateFact(id: number): Promise<FxRateFact> {
  return request.get(`/ai/manager/api/fx-rates/facts/${id}`);
}

export function recordManualFxRate(
  payload: ManualFxRatePayload,
): Promise<ManualFxRateResult> {
  return request.post("/ai/manager/api/fx-rates/manual", payload);
}

export function configureAutomaticFxSource(
  expectedRevision: number,
  enabled: boolean,
): Promise<FxRefreshResult> {
  return request.put("/ai/manager/api/fx-rates/automatic-source", {
    expected_revision: expectedRevision,
    enabled,
  });
}

export function refreshFxRates(): Promise<FxRefreshResult> {
  return request.post("/ai/manager/api/fx-rates/refresh");
}
