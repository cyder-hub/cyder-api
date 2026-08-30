import type {
  LifecycleApplyOperation,
  LifecycleRootKind,
  LifecycleRuntimeSyncResource,
} from "../services/types/lifecycle";

export interface LifecycleStateConflict {
  operation: LifecycleApplyOperation;
  root: {
    type: LifecycleRootKind;
    id: number;
  };
}

export interface LifecycleClientError {
  status: number | null;
  code: number | null;
  message: string;
  stateConflict: LifecycleStateConflict | null;
  committedRuntimeFailure: LifecycleRuntimeSyncResource | null;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function numberValue(value: unknown): number | null {
  return typeof value === "number" && Number.isSafeInteger(value) ? value : null;
}

function lifecycleOperation(value: unknown): LifecycleApplyOperation | null {
  return value === "TARGET_SWITCH" ||
    value === "DELETE_LOGICAL_MODEL" ||
    value === "DELETE_MODEL" ||
    value === "DELETE_PROVIDER"
    ? value
    : null;
}

function lifecycleRootKind(value: unknown): LifecycleRootKind | null {
  return value === "LOGICAL_MODEL" || value === "MODEL" || value === "PROVIDER"
    ? value
    : null;
}

function parseStateConflict(
  status: number | null,
  code: number | null,
  data: Record<string, unknown> | undefined,
): LifecycleStateConflict | null {
  if (
    status !== 409 ||
    code !== 1213 ||
    data?.symbol !== "LIFECYCLE_STATE_CONFLICT" ||
    data.reason !== "STATE_CHANGED" ||
    !isRecord(data.root)
  ) {
    return null;
  }

  const operation = lifecycleOperation(data.operation);
  const type = lifecycleRootKind(data.root.type);
  const id = numberValue(data.root.id);
  return operation && type && id !== null ? { operation, root: { type, id } } : null;
}

function parseCommittedRuntimeFailure(
  status: number | null,
  code: number | null,
  data: Record<string, unknown> | undefined,
): LifecycleRuntimeSyncResource | null {
  if (
    status !== 503 ||
    code !== 1202 ||
    data?.committed !== true ||
    !isRecord(data.resource) ||
    data.resource.type !== "LIFECYCLE" ||
    !isRecord(data.resource.receipt) ||
    !Array.isArray(data.resource.failures) ||
    data.resource.failures.length === 0
  ) {
    return null;
  }
  return data.resource as unknown as LifecycleRuntimeSyncResource;
}

export function normalizeLifecycleError(
  error: unknown,
  fallback = "Lifecycle operation failed",
): LifecycleClientError {
  const response =
    isRecord(error) && isRecord(error.response)
      ? error.response
      : undefined;
  const data = response && isRecord(response.data) ? response.data : undefined;
  const status = numberValue(response?.status);
  const code = numberValue(data?.code);
  const message =
    typeof data?.msg === "string" && data.msg.trim()
      ? data.msg
      : error instanceof Error && error.message.trim()
        ? error.message
        : fallback;

  return {
    status,
    code,
    message,
    stateConflict: parseStateConflict(status, code, data),
    committedRuntimeFailure: parseCommittedRuntimeFailure(status, code, data),
  };
}
