export interface LogicalModelClientError {
  status: number | null;
  code: number | null;
  message: string;
  nameConflict: string | null;
  revisionConflict: {
    logicalModelId: number;
    expected: number;
    actual: number;
  } | null;
  committedRuntimeFailure: {
    id: number;
    revision: number;
  } | null;
}

function numberValue(value: unknown): number | null {
  return typeof value === "number" && Number.isSafeInteger(value) ? value : null;
}

export function normalizeLogicalModelError(
  error: unknown,
  fallback = "Logical Model operation failed",
): LogicalModelClientError {
  const response =
    error && typeof error === "object" && "response" in error
      ? (error as {
          response?: {
            status?: unknown;
            data?: Record<string, unknown>;
          };
        }).response
      : undefined;
  const data = response?.data;
  const status = numberValue(response?.status);
  const code = numberValue(data?.code);
  const message =
    typeof data?.msg === "string" && data.msg.trim()
      ? data.msg
      : error instanceof Error && error.message.trim()
        ? error.message
        : fallback;
  const logicalModelId = numberValue(data?.logical_model_id);
  const expected = numberValue(data?.expected_revision);
  const actual = numberValue(data?.actual_revision);
  const resource =
    data?.resource && typeof data.resource === "object"
      ? (data.resource as Record<string, unknown>)
      : null;
  const committedId = numberValue(resource?.id);
  const committedRevision = numberValue(resource?.revision);

  return {
    status,
    code,
    message,
    nameConflict:
      status === 409 && code === 1210 && typeof data?.public_name === "string"
        ? data.public_name
        : null,
    revisionConflict:
      status === 409 &&
      code === 1211 &&
      logicalModelId !== null &&
      expected !== null &&
      actual !== null
        ? { logicalModelId, expected, actual }
        : null,
    committedRuntimeFailure:
      status === 503 &&
      code === 1202 &&
      data?.committed === true &&
      resource?.type === "LOGICAL_MODEL" &&
      committedId !== null &&
      committedRevision !== null
        ? { id: committedId, revision: committedRevision }
        : null,
  };
}
