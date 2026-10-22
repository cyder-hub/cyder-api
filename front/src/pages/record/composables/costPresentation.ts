import type { RequestEvidenceRuntime, RequestRecordDetail } from "@/services/types";
import { formatPicoAmountString } from "../../../utils/exactAmounts.ts";

export { formatPicoAmountString } from "../../../utils/exactAmounts.ts";

const PICOS_PER_UNIT = 1_000_000_000_000n;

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

export type RecordMoneyMetric = "VALUATION" | "COST" | "WALLET_DEBIT";

export function requestMoney(record: import("@/services/types").RequestRecordListItem, metric: RecordMoneyMetric) {
  const wallet = metric === "WALLET_DEBIT";
  const currency = wallet ? record.wallet_currency_code : record.pricing_currency_code;
  const picos = wallet ? record.wallet_amount_picos : metric === "COST" ? record.cost_amount_picos : record.pricing_amount_picos;
  const usd = wallet ? record.wallet_usd_amount_picos : metric === "COST" ? record.cost_usd_amount_picos : record.pricing_usd_amount_picos;
  const status = wallet ? record.wallet_settlement_status : metric === "COST" ? record.cost_status : record.pricing_status;
  return {
    currency, picos, usdPicos: usd, status,
    amount: currency ? formatPicoAmountString(picos, currency) : null,
    usd: formatPicoAmountString(usd, "USD"),
    complete: wallet ? status === "SETTLED" || status === "NOT_REQUIRED" : status === "RATED" || status === "NOT_BILLABLE",
    participating: wallet ? status !== "NOT_REQUIRED" : status !== "NOT_BILLABLE",
  };
}

export function requestFinancialPresentation(record: RequestRecordDetail) {
  return { valuation: requestMoney(record, "VALUATION"), cost: requestMoney(record, "COST"), wallet: requestMoney(record, "WALLET_DEBIT") };
}

export function requestUsdShares(record: RequestRecordDetail, metric: RecordMoneyMetric) {
  const total = requestMoney(record, metric).usdPicos;
  const tool = metric === "VALUATION" ? record.tool_pricing_usd_amount_picos : metric === "COST" ? record.tool_cost_usd_amount_picos : record.tool_wallet_usd_amount_picos;
  const status = metric === "VALUATION" ? record.primary_pricing_status ?? record.pricing_status : record.primary_cost_status ?? record.cost_status;
  if (record.tool_model_version_id === null) return { primary: total, tool: null };
  const primaryKnown = metric === "WALLET_DEBIT" || status === "RATED" || status === "PARTIALLY_RATED" || status === "NOT_BILLABLE";
  if (!primaryKnown || total === null || tool === null) return { primary: null, tool };
  const primary = BigInt(total) - BigInt(tool);
  return { primary: primary < 0n ? null : primary.toString(), tool };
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
  };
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
