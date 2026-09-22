import { request } from "./http";
import type {
  ModelDiagnosticSettings,
  ModelDiagnosticPlan,
  ModelDiagnosticPlanRequest,
  ExecuteModelDiagnosticResponse,
  UpdateModelDiagnosticSettingsPayload,
} from "./types";

const SETTINGS_URL = "/ai/manager/api/model-diagnostics/settings";

export function getModelDiagnosticSettings(
  signal?: AbortSignal,
): Promise<ModelDiagnosticSettings> {
  return request.get(SETTINGS_URL, { signal });
}

export function planModelDiagnostics(
  providerId: number,
  payload: ModelDiagnosticPlanRequest,
  signal?: AbortSignal,
): Promise<ModelDiagnosticPlan> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/diagnostics/plan`,
    payload,
    { signal },
  );
}

export function executeModelDiagnostic(
  providerId: number,
  executionCredential: string,
  signal?: AbortSignal,
): Promise<ExecuteModelDiagnosticResponse> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/diagnostics/execute`,
    { execution_credential: executionCredential },
    { signal },
  );
}

export function updateModelDiagnosticSettings(
  payload: UpdateModelDiagnosticSettingsPayload,
  signal?: AbortSignal,
): Promise<ModelDiagnosticSettings> {
  return request.put(SETTINGS_URL, payload, { signal });
}
