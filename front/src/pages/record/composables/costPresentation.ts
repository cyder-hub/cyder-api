import type {
  CostFactStatus,
  RequestEvidenceRuntime,
} from "@/services/types";

const PICOS_PER_UNIT = 1_000_000_000_000n;
const PPM_PER_UNIT = 1_000_000n;

function exactDecimal(value: number, scale: bigint, fractionWidth: number): string | null {
  if (!Number.isSafeInteger(value)) return null;
  const integer = BigInt(value);
  const sign = integer < 0n ? "-" : "";
  const absolute = integer < 0n ? -integer : integer;
  const whole = absolute / scale;
  const rawFraction = (absolute % scale).toString().padStart(fractionWidth, "0");
  const fraction = rawFraction.replace(/0+$/, "");
  return `${sign}${whole}${fraction ? `.${fraction}` : ".00"}`;
}

export function formatPicoAmount(
  amountPicos: number | null | undefined,
  currency?: string | null,
): string | null {
  if (amountPicos == null) return null;
  const decimal = exactDecimal(amountPicos, PICOS_PER_UNIT, 12);
  if (decimal === null) return null;
  return currency ? `${currency} ${decimal}` : decimal;
}

export function formatPpmMultiplier(multiplierPpm: number): string | null {
  const decimal = exactDecimal(multiplierPpm, PPM_PER_UNIT, 6);
  return decimal === null ? null : `×${decimal}`;
}

export function formatCostInteger(value: number | null | undefined): string | null {
  return value != null && Number.isSafeInteger(value) ? String(value) : null;
}

export function formatCostUtc(timestamp: number | null | undefined): string | null {
  if (timestamp == null || !Number.isSafeInteger(timestamp) || timestamp < 0) {
    return null;
  }
  const date = new Date(timestamp);
  return Number.isNaN(date.getTime())
    ? null
    : date.toISOString().replace(/(?:\.000)?Z$/, " UTC");
}

export function costStatusTone(status: CostFactStatus): string {
  switch (status) {
    case "RATED":
      return "border-emerald-200 bg-emerald-50 text-emerald-700";
    case "PARTIALLY_RATED":
      return "border-amber-200 bg-amber-50 text-amber-800";
    case "RATING_FAILED":
      return "border-red-200 bg-red-50 text-red-700";
    case "UNRATED":
      return "border-orange-200 bg-orange-50 text-orange-700";
    case "NOT_BILLABLE":
      return "border-gray-200 bg-gray-100 text-gray-600";
  }
}

export function evidenceRuntimeNeedsAttention(runtime: RequestEvidenceRuntime): boolean {
  return (
    runtime.degraded ||
    !runtime.accepting ||
    runtime.lifecycle !== "OPEN" ||
    runtime.gap_total > 0 ||
    runtime.permanent_failures > 0 ||
    runtime.retry_exhausted > 0 ||
    runtime.worker_panics > 0
  );
}

export interface CostFactClientError {
  status: number | null;
  code: number | null;
  message: string;
  unavailableEvidence: boolean;
}

export function normalizeCostFactError(
  error: unknown,
  fallback = "CostFact operation failed",
): CostFactClientError {
  const response =
    error && typeof error === "object" && "response" in error
      ? (error as {
          response?: { status?: unknown; data?: { code?: unknown; msg?: unknown } };
        }).response
      : undefined;
  const status = typeof response?.status === "number" ? response.status : null;
  const code = typeof response?.data?.code === "number" ? response.data.code : null;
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
    unavailableEvidence: status === 409 && code === 1516,
  };
}

export function validateRerateReason(reason: string): "REQUIRED" | "TOO_LONG" | "CONTROL" | null {
  const normalized = reason.trim();
  if (!normalized) return "REQUIRED";
  if ([...normalized].length > 500) return "TOO_LONG";
  if (/\p{Cc}/u.test(normalized)) return "CONTROL";
  return null;
}

export function isCostRequestAbort(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const candidate = error as { name?: unknown; code?: unknown };
  return (
    candidate.name === "AbortError" ||
    candidate.name === "CanceledError" ||
    candidate.code === "ERR_CANCELED"
  );
}
