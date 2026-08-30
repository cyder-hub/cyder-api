export interface ApiKeyMutationClientError {
  status: number | null;
  code: number | null;
  message: string;
  committedRuntimeFailure: {
    id: number;
    updatedAt: number;
  } | null;
}

function numberValue(value: unknown): number | null {
  return typeof value === "number" && Number.isSafeInteger(value) ? value : null;
}

export function normalizeApiKeyMutationError(
  error: unknown,
  fallback = "API Key operation failed",
): ApiKeyMutationClientError {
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
  const resource =
    data?.resource && typeof data.resource === "object"
      ? (data.resource as Record<string, unknown>)
      : null;
  const committedId = numberValue(resource?.id);
  const committedUpdatedAt = numberValue(resource?.updated_at);

  return {
    status,
    code,
    message,
    committedRuntimeFailure:
      status === 503 &&
      code === 1202 &&
      data?.committed === true &&
      resource?.type === "API_KEY_ACL" &&
      committedId !== null &&
      committedUpdatedAt !== null
        ? { id: committedId, updatedAt: committedUpdatedAt }
        : null,
  };
}
