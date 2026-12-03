import type { PricingStatus, RequestEvidenceRuntime, RequestRecordDetail, RequestRecordListItem } from "@/services/types";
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

export function isKeylessDiagnostic(record: RequestRecordListItem) {
  return record.request_source === "ADMIN_DIAGNOSTIC" && record.api_key_id === null;
}

export function requestMoney(record: RequestRecordListItem, metric: RecordMoneyMetric) {
  const key = metric === "VALUATION" ? "pricing" : metric === "COST" ? "cost" : "wallet";
  const amounts = record.totals.money[key];
  const status = key === "wallet" ? record.totals.wallet_settlement_status : key === "cost" ? record.totals.cost_status : record.totals.pricing_status;
  const usdPicos = amounts.reduce((sum,row)=>sum+BigInt(row.usd_amount_picos),0n).toString();
  return {
    amounts, status, usdPicos,
    amount: amounts.length ? amounts.map(row=>formatPicoAmountString(row.amount_picos,row.currency)).join(" · ") : isKeylessDiagnostic(record) ? null : formatPicoAmountString("0","USD"),
    usd: amounts.some(row=>row.currency!=="USD" || row.amount_picos!==row.usd_amount_picos) ? formatPicoAmountString(usdPicos,"USD") : null,
    complete: key === "wallet" ? status === "SETTLED" || status === "NOT_REQUIRED" : status === "RATED" || status === "NOT_BILLABLE",
    participating: amounts.length>0,
  };
}
export function requestFinancialPresentation(record: RequestRecordDetail) {
  return { valuation: requestMoney(record,"VALUATION"), cost: requestMoney(record,"COST"), wallet: requestMoney(record,"WALLET_DEBIT") };
}
interface OwnerMoney {
  amount_picos:string; wallet_amount_picos:string; usd_amount_picos:string;
  pricing_currency_code:"USD"|"CNY"|null; wallet_currency_code:"USD"|"CNY"|null; accounting_flags:number;
}
/** Read the three saved owner amounts directly. No subtraction, repricing or FX conversion. */
export function ownerFinancialPresentation(owner: OwnerMoney, diagnosticStatus?: PricingStatus) {
  const amount=(picos:string,currency:string|null,usd:string)=>({
    amount:formatPicoAmountString(picos,currency??"USD")!,
    usd:(currency??"USD")!=="USD"||picos!==usd?formatPicoAmountString(usd,"USD"):null,
  });
  if (diagnosticStatus !== undefined) {
    const known = owner.pricing_currency_code !== null
      && (diagnosticStatus === "RATED" || diagnosticStatus === "PARTIALLY_RATED");
    const quoted = known ? amount(owner.amount_picos, owner.pricing_currency_code, owner.usd_amount_picos) : null;
    return { valuation: quoted, cost: quoted, wallet: null };
  }
  return {
    valuation:amount(owner.amount_picos,owner.pricing_currency_code,owner.usd_amount_picos),
    cost:amount(owner.accounting_flags&1?owner.amount_picos:"0",owner.accounting_flags&1?owner.pricing_currency_code:null,owner.accounting_flags&1?owner.usd_amount_picos:"0"),
    wallet:amount(owner.wallet_amount_picos,owner.wallet_currency_code,owner.accounting_flags&4?owner.usd_amount_picos:"0"),
  };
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
