import { request } from "./http";
import type {
  ModelDiagnosticPlan,
  ModelDiagnosticPlanRequest,
  ExecuteModelDiagnosticResponse,
} from "./types";

export function planModelDiagnostics(
  providerId: number,
  payload: ModelDiagnosticPlanRequest,
  signal?: AbortSignal,
): Promise<ModelDiagnosticPlan> {
  return request.post(
    `/api/admin/provider/${providerId}/diagnostics/plan`,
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
    `/api/admin/provider/${providerId}/diagnostics/execute`,
    { execution_credential: executionCredential },
    { signal },
  );
}
