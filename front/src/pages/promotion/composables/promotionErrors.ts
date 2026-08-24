export interface PromotionClientError {
  status: number | null;
  code: number | null;
  message: string;
  revisionConflict: boolean;
  timelineConflict: boolean;
}

export function normalizePromotionError(
  error: unknown,
  fallback = "Promotion operation failed",
): PromotionClientError {
  const response =
    error && typeof error === "object" && "response" in error
      ? (error as {
          response?: { status?: unknown; data?: { code?: unknown; msg?: unknown } };
        }).response
      : undefined;
  const status = typeof response?.status === "number" ? response.status : null;
  const code =
    typeof response?.data?.code === "number" ? response.data.code : null;
  const responseMessage =
    typeof response?.data?.msg === "string" && response.data.msg.trim()
      ? response.data.msg
      : null;
  const errorMessage =
    error instanceof Error && error.message.trim() ? error.message : null;
  return {
    status,
    code,
    message: responseMessage ?? errorMessage ?? fallback,
    revisionConflict: status === 409 && code === 1512,
    timelineConflict: status === 409 && code === 1513,
  };
}

export function isPromotionAbort(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const candidate = error as { name?: unknown; code?: unknown };
  return (
    candidate.name === "AbortError" ||
    candidate.name === "CanceledError" ||
    candidate.code === "ERR_CANCELED"
  );
}
