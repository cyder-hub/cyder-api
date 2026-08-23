export interface RateCardClientError {
  status: number | null;
  code: number | null;
  message: string;
  conflict: boolean;
}

interface ErrorResponseShape {
  status?: unknown;
  data?: {
    code?: unknown;
    msg?: unknown;
  };
}

export function normalizeRateCardError(
  error: unknown,
  fallback = "Rate Card operation failed",
): RateCardClientError {
  const response =
    error && typeof error === "object" && "response" in error
      ? (error as { response?: ErrorResponseShape }).response
      : undefined;
  const status =
    typeof response?.status === "number" ? response.status : null;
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
    conflict: status === 409 || code === 1505 || code === 1506,
  };
}

export function isAbortError(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const candidate = error as { name?: unknown; code?: unknown };
  return (
    candidate.name === "AbortError" ||
    candidate.name === "CanceledError" ||
    candidate.code === "ERR_CANCELED"
  );
}
