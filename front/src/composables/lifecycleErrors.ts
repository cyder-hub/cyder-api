import type {
  LifecycleApplyOperation,
  LifecycleRootKind,
  ManagerRuntimeSyncResource,
  LogicalPublicNameImpactRootKind,
  LogicalPublicNameConflictOwner,
} from "../services/types";

export interface LifecycleStateConflict {
  operation: LifecycleApplyOperation | null;
  root: {
    type: LifecycleRootKind | LogicalPublicNameImpactRootKind;
    id: number;
  };
}

export interface LifecycleClientError {
  status: number | null;
  code: number | null;
  message: string;
  stateConflict: LifecycleStateConflict | null;
  committedRuntimeFailure: ManagerRuntimeSyncResource | null;
  publicNameConflict: {
    publicName: string;
    owners: LogicalPublicNameConflictOwner[];
  } | null;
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

function publicNameRootKind(
  value: unknown,
): LogicalPublicNameImpactRootKind | null {
  return value === "LOGICAL_MODEL" ||
    value === "MODEL" ||
    value === "PROVIDER" ||
    value === "PATCH_VARIANT" ||
    value === "SOURCE"
    ? value
    : null;
}

function parseStateConflict(
  status: number | null,
  code: number | null,
  data: Record<string, unknown> | undefined,
): LifecycleStateConflict | null {
  if (status !== 409 || data?.reason !== "STATE_CHANGED" || !isRecord(data.root)) {
    return null;
  }
  const isLifecycle =
    code === 1213 && data.symbol === "LIFECYCLE_STATE_CONFLICT";
  const isPublicName =
    code === 1214 && data.symbol === "PUBLIC_NAME_STATE_CONFLICT";
  if (!isLifecycle && !isPublicName) return null;

  const operation = isLifecycle ? lifecycleOperation(data.operation) : null;
  const type = isLifecycle
    ? lifecycleRootKind(data.root.type)
    : publicNameRootKind(data.root.type);
  const id = numberValue(data.root.id);
  return (operation || isPublicName) && type && id !== null
    ? { operation, root: { type, id } }
    : null;
}

function parseCommittedRuntimeFailure(
  status: number | null,
  code: number | null,
  data: Record<string, unknown> | undefined,
): ManagerRuntimeSyncResource | null {
  if (
    status !== 503 ||
    code !== 1202 ||
    data?.committed !== true ||
    !isRecord(data.resource) ||
    typeof data.resource.type !== "string"
  ) {
    return null;
  }
  if (
    data.resource.type === "LIFECYCLE" &&
    isRecord(data.resource.receipt) &&
    Array.isArray(data.resource.failures) &&
    data.resource.failures.length > 0
  ) {
    return data.resource as unknown as ManagerRuntimeSyncResource;
  }
  if (
    data.resource.type === "LOGICAL_MODEL" &&
    numberValue(data.resource.id) !== null &&
    numberValue(data.resource.revision) !== null
  ) {
    return data.resource as unknown as ManagerRuntimeSyncResource;
  }
  if (
    (data.resource.type === "MODEL" ||
      data.resource.type === "PROVIDER" ||
      data.resource.type === "REQUEST_PATCH") &&
    isRecord(data.resource.receipt)
  ) {
    return data.resource as unknown as ManagerRuntimeSyncResource;
  }
  return null;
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
  const publicNameConflict =
    status === 409 &&
    code === 1210 &&
    data?.symbol === "LOGICAL_PUBLIC_NAME_CONFLICT" &&
    typeof data.public_name === "string" &&
    Array.isArray(data.owners)
      ? {
          publicName: data.public_name,
          owners: data.owners.filter(
            (owner): owner is LogicalPublicNameConflictOwner =>
              isRecord(owner) &&
              numberValue(owner.logical_model_id) !== null &&
              typeof owner.base_name === "string",
          ),
        }
      : null;

  return {
    status,
    code,
    message,
    stateConflict: parseStateConflict(status, code, data),
    committedRuntimeFailure: parseCommittedRuntimeFailure(status, code, data),
    publicNameConflict,
  };
}
