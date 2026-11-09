import type {
  ManagerRuntimeSyncResource,
  LogicalPublicNameConflictOwner,
} from "../services/types";

export interface MutationClientError {
  status: number | null;
  code: number | null;
  message: string;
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

function parseCommittedRuntimeFailure(
  status: number | null,
  code: number | null,
  data: Record<string, unknown> | undefined,
): ManagerRuntimeSyncResource | null {
  if (
    status !== 503 || code !== 1202 || data?.committed !== true ||
    !isRecord(data.resource) || typeof data.resource.type !== "string"
  ) return null;
  if (
    data.resource.type === "LOGICAL_MODEL" &&
    numberValue(data.resource.id) !== null &&
    numberValue(data.resource.revision) !== null
  ) return data.resource as unknown as ManagerRuntimeSyncResource;
  if (
    (data.resource.type === "MODEL" || data.resource.type === "PROVIDER" ||
      data.resource.type === "REQUEST_PATCH") && isRecord(data.resource.receipt)
  ) return data.resource as unknown as ManagerRuntimeSyncResource;
  return null;
}

export function normalizeMutationError(
  error: unknown,
  fallback = "Mutation failed",
): MutationClientError {
  const response = isRecord(error) && isRecord(error.response) ? error.response : undefined;
  const data = response && isRecord(response.data) ? response.data : undefined;
  const status = numberValue(response?.status);
  const code = numberValue(data?.code);
  const message = typeof data?.msg === "string" && data.msg.trim()
    ? data.msg
    : error instanceof Error && error.message.trim() ? error.message : fallback;
  const publicNameConflict =
    status === 409 && code === 1210 && data?.symbol === "LOGICAL_PUBLIC_NAME_CONFLICT" &&
    typeof data.public_name === "string" && Array.isArray(data.owners)
      ? {
          publicName: data.public_name,
          owners: data.owners.filter(
            (owner): owner is LogicalPublicNameConflictOwner =>
              isRecord(owner) && numberValue(owner.logical_model_id) !== null &&
              typeof owner.base_name === "string",
          ),
        }
      : null;
  return {
    status, code, message,
    committedRuntimeFailure: parseCommittedRuntimeFailure(status, code, data),
    publicNameConflict,
  };
}
