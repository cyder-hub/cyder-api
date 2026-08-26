import { request } from "./http";
import type {
  FxRateFact,
  FxRateFactPage,
  FxRateProvider,
  FxRateStatus,
  FxRefreshResult,
  ManualFxRatePayload,
  ManualFxRateResult,
} from "./types";

export function getFxRateStatus(): Promise<FxRateStatus> {
  return request.get("/ai/manager/api/fx-rates/status");
}

export function getFxRateFacts(
  cursor: { createdAt: number; id: number } | null = null,
  limit = 50,
): Promise<FxRateFactPage> {
  return request.get("/ai/manager/api/fx-rates/facts", {
    params: {
      ...(cursor
        ? { cursor_created_at: cursor.createdAt, cursor_id: cursor.id }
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
  provider: FxRateProvider = "ECB",
): Promise<FxRefreshResult> {
  return request.put("/ai/manager/api/fx-rates/automatic-source", {
    expected_revision: expectedRevision,
    enabled,
    provider,
  });
}

export function refreshFxRates(): Promise<FxRefreshResult> {
  return request.post("/ai/manager/api/fx-rates/refresh");
}
