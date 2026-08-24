import type {
  CostAnalysisQueryResponse,
  CostAnalysisStatus,
  CostAnalysisUsageDetail,
} from "../../../services/types/costAnalysis.ts";
import type { UsageMeter } from "../../../services/types/rateCards.ts";

export type CostExplorerProjectionState =
  | "READY"
  | "DEGRADED"
  | "REBUILDING"
  | "REBUILD_FAILED";
export type CostExplorerCurrencyState =
  | "EMPTY"
  | "ONLY_UNKNOWN"
  | "SINGLE"
  | "MIXED";
export type CostExplorerKnownCostState =
  | "UNAVAILABLE"
  | "COMPLETE"
  | "LOWER_BOUND";
export type CostExplorerReportedState =
  | "UNAVAILABLE"
  | "MATCHED"
  | "MISMATCH";

export interface CostExplorerViewModel {
  projection: CostExplorerProjectionState;
  analysis_visible: boolean;
  empty: boolean;
  currency_state: CostExplorerCurrencyState;
  selected_currency: string | null;
  known_cost_state: CostExplorerKnownCostState;
  has_partially_rated_known: boolean;
  has_rating_failed_known: boolean;
  reported_state: CostExplorerReportedState;
  usage_meter_count: number;
  usage_detail_count: number;
}

export const COST_ANALYSIS_USAGE_METERS: readonly UsageMeter[] = [
  "token.uncached_input",
  "token.cache_write",
  "token.cache_read",
  "token.output",
  "request.count",
  "image.input_count",
  "image.output_count",
] as const;

export const COST_ANALYSIS_USAGE_DETAILS: readonly CostAnalysisUsageDetail[] = [
  "reasoning_output_tokens",
  "image_input_tokens",
  "image_output_tokens",
] as const;

export function buildCostExplorerViewModel(
  status: CostAnalysisStatus,
  query: CostAnalysisQueryResponse | null,
): CostExplorerViewModel {
  const projection: CostExplorerProjectionState =
    status.mode === "REBUILDING"
      ? "REBUILDING"
      : status.mode === "REBUILD_FAILED"
        ? "REBUILD_FAILED"
        : status.health === "DEGRADED"
          ? "DEGRADED"
          : "READY";
  const analysisVisible = status.mode === "READY" && query !== null;
  const totalRequests = query?.request_coverage.total_request_count ?? 0;
  const currencyCount = query?.by_currency.length ?? 0;
  const unassigned = query?.request_coverage.unassigned_currency_request_count ?? 0;
  const currencyState: CostExplorerCurrencyState =
    totalRequests === 0
      ? "EMPTY"
      : currencyCount === 0 && unassigned > 0
        ? "ONLY_UNKNOWN"
        : currencyCount > 1
          ? "MIXED"
          : "SINGLE";
  const partialKnown =
    query?.money?.contributions.some(
      (item) => item.kind === "PARTIALLY_RATED_KNOWN" && item.request_count > 0,
    ) ?? false;
  const failedKnown =
    query?.money?.contributions.some(
      (item) => item.kind === "RATING_FAILED_KNOWN" && item.request_count > 0,
    ) ?? false;
  const knownCostState: CostExplorerKnownCostState = !query?.money
    ? "UNAVAILABLE"
    : partialKnown || failedKnown
      ? "LOWER_BOUND"
      : "COMPLETE";
  const comparison = query?.reported_comparison;
  const reportedState: CostExplorerReportedState = !comparison
    ? "UNAVAILABLE"
    : comparison.difference_micros === 0
      ? "MATCHED"
      : "MISMATCH";

  return {
    projection,
    analysis_visible: analysisVisible,
    empty: totalRequests === 0,
    currency_state: currencyState,
    selected_currency: query?.money?.currency_code ?? null,
    known_cost_state: knownCostState,
    has_partially_rated_known: partialKnown,
    has_rating_failed_known: failedKnown,
    reported_state: reportedState,
    usage_meter_count: query?.usage_meters.length ?? 0,
    usage_detail_count: query?.usage_details.length ?? 0,
  };
}

function exactDecimal(value: number, fractionalDigits: number): string | null {
  if (!Number.isSafeInteger(value)) return null;
  const negative = value < 0;
  const absolute = BigInt(negative ? -value : value);
  const scale = 10n ** BigInt(fractionalDigits);
  const whole = absolute / scale;
  const remainder = absolute % scale;
  const fraction = remainder
    .toString()
    .padStart(fractionalDigits, "0")
    .replace(/0+$/, "");
  return `${negative ? "-" : ""}${whole}${fraction ? `.${fraction}` : ""}`;
}

export function formatCostMicros(
  amountMicros: number | null | undefined,
  currencyCode: string | null | undefined,
): string | null {
  if (amountMicros === null || amountMicros === undefined || !currencyCode) {
    return null;
  }
  const amount = exactDecimal(amountMicros, 6);
  return amount === null ? null : `${currencyCode} ${amount}`;
}

export function formatCostPicos(
  amountPicos: number | null | undefined,
  currencyCode: string | null | undefined,
): string | null {
  if (amountPicos === null || amountPicos === undefined || !currencyCode) {
    return null;
  }
  const amount = exactDecimal(amountPicos, 12);
  return amount === null ? null : `${currencyCode} ${amount}`;
}

export interface CostAnalysisClientError {
  status: number | null;
  code: number | null;
  message: string;
  scope_too_large: boolean;
  projection_unavailable: boolean;
  export_too_large: boolean;
  rebuild_in_progress: boolean;
  amount_out_of_range: boolean;
}

export function normalizeCostAnalysisError(
  error: unknown,
  fallback = "Cost Analysis operation failed",
): CostAnalysisClientError {
  const response =
    error && typeof error === "object" && "response" in error
      ? (
          error as {
            response?: {
              status?: unknown;
              data?: { code?: unknown; msg?: unknown };
            };
          }
        ).response
      : undefined;
  const ownCode =
    error && typeof error === "object" && "code" in error
      ? (error as { code?: unknown }).code
      : undefined;
  const ownStatus =
    error && typeof error === "object" && "status" in error
      ? (error as { status?: unknown }).status
      : undefined;
  const status =
    typeof response?.status === "number"
      ? response.status
      : typeof ownStatus === "number"
        ? ownStatus
        : null;
  const code =
    typeof response?.data?.code === "number"
      ? response.data.code
      : typeof ownCode === "number"
        ? ownCode
        : null;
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
    scope_too_large: code === 1517,
    projection_unavailable: code === 1518,
    export_too_large: code === 1519,
    rebuild_in_progress: code === 1520,
    amount_out_of_range: code === 1521,
  };
}

export function isCostAnalysisAbort(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const candidate = error as { name?: unknown; code?: unknown };
  return (
    candidate.name === "AbortError" ||
    candidate.name === "CanceledError" ||
    candidate.code === "ERR_CANCELED"
  );
}
