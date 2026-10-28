import { personalTokenValue, personalWalletValue } from "../personalStatisticsPresentation.ts";
import { formatRatioPercent, picosToChartNumber } from "../../utils/exactAmounts.ts";
import type { SelfStatisticsCoreSummary, SelfStatisticsCurrent, SelfStatisticsTrendPoint } from "../../services/types/selfStatistics.ts";

export type AnalysisTrendMetric = "REQUESTS" | "SUCCESS" | "ERROR" | "CANCELLED" | "INPUT_TOKENS" | "OUTPUT_TOKENS" | "WALLET";
export const ANALYSIS_TREND_COLORS: Record<AnalysisTrendMetric, string> = {
  REQUESTS: "#2563eb", SUCCESS: "#059669", ERROR: "#dc2626", CANCELLED: "#d97706",
  INPUT_TOKENS: "#2563eb", OUTPUT_TOKENS: "#7c3aed", WALLET: "#0d9488",
};
export function analysisTrendQuantity(point: SelfStatisticsTrendPoint, metric: AnalysisTrendMetric) {
  return metric === "INPUT_TOKENS" ? point.input_tokens : metric === "OUTPUT_TOKENS" ? point.output_tokens : null;
}
export const analysisRequestKey = (metric: AnalysisTrendMetric) => metric === "SUCCESS" ? "success" : metric === "ERROR" ? "error" : metric === "CANCELLED" ? "cancelled" : "total";
/** Chart-only zero fill; saved quantities and summary comparisons retain their coverage. */
export function analysisTrendSeries(page: SelfStatisticsCurrent, metric: AnalysisTrendMetric): number[] {
  return page.trend.map(point => {
    if (!page.query_complete) return 0;
    if (metric === "WALLET") return picosToChartNumber(personalWalletValue(point.wallet, true)) ?? 0;
    const quantity = analysisTrendQuantity(point, metric);
    if (quantity) {
      const value = personalTokenValue(quantity, point.requests.total, true);
      const number = Number(value.value ?? "0"); return Number.isFinite(number) ? number : 0;
    }
    const number = Number(point.requests[analysisRequestKey(metric)]);
    return Number.isFinite(number) ? number : 0;
  });
}
function change(current: bigint, previous: bigint): string {
  if (previous === 0n) return current === 0n ? "+0%" : "+100%";
  const difference = current - previous;
  const percent = formatRatioPercent((difference < 0n ? -difference : difference).toString(), previous.toString(), 2)!
    .replace(/(\.\d*?[1-9])0+%$/, "$1%").replace(/\.0+%$/, "%");
  return percent === "0%" ? "+0%" : `${difference < 0n ? "-" : "+"}${percent}`;
}
export function analysisComparison(current: SelfStatisticsCoreSummary, previous: SelfStatisticsCoreSummary, currentComplete: boolean, previousComplete: boolean) {
  const empty = { requests: null, tokens: null, wallet: null, success: null };
  if (!currentComplete || !previousComplete) return empty;
  const a = personalTokenValue(current.total_tokens, current.request_count, true), b = personalTokenValue(previous.total_tokens, previous.request_count, true);
  const totalA = BigInt(current.request_count), totalB = BigInt(previous.request_count);
  const walletA = BigInt(current.wallet.known_requests) === totalA ? personalWalletValue(current.wallet, true) : null;
  const walletB = BigInt(previous.wallet.known_requests) === totalB ? personalWalletValue(previous.wallet, true) : null;
  return { requests: change(totalA, totalB),
    tokens: a.value !== null && b.value !== null ? change(BigInt(a.value), BigInt(b.value)) : null,
    wallet: current.wallet.currency === previous.wallet.currency && walletA !== null && walletB !== null ? change(BigInt(walletA), BigInt(walletB)) : null,
    success: change(BigInt(current.success_count) * (totalB || 1n), BigInt(previous.success_count) * (totalA || 1n)) };
}
export function analysisUtcOffset(seconds: number): string {
  const value = Math.abs(seconds);
  return `UTC${seconds < 0 ? "−" : "+"}${String(Math.floor(value / 3600)).padStart(2, "0")}:${String(Math.floor(value % 3600 / 60)).padStart(2, "0")}`;
}
