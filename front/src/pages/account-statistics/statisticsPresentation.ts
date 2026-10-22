import type { SelfStatisticsFilters, SelfStatisticsGroup, SelfStatisticsTokenValue, SelfStatisticsTotals, SelfStatisticsUsage } from "../../services/types/selfStatistics";
import { formatIntegerString, formatPicoAmountString, formatRatioPercent, picosToChartNumber } from "../../utils/exactAmounts.ts";

export type SelfStatisticsMetric = "REQUESTS" | "SUCCESS" | "FAILED" | "TOKENS" | "WALLET";

export function statisticsTokenTotal(totals: SelfStatisticsTotals): SelfStatisticsTokenValue {
  return totals.tokens.known_token_lower_bound;
}

export function statisticsTokenText(value: SelfStatisticsTokenValue, requests: string | number, coverage: boolean, unknown: string, locale?: string): string {
  if ((BigInt(requests) > 0n || !coverage) && BigInt(value.known_samples) === 0n && BigInt(value.known_sum) === 0n) return unknown;
  const exact = formatIntegerString(value.known_sum, locale);
  if (exact === null) return unknown;
  return `${!coverage || BigInt(value.unknown_samples) > 0n ? "≥" : ""}${exact}`;
}

export function statisticsWalletText(totals: SelfStatisticsTotals, coverage: boolean, unknown: string): string {
  const wallet = totals.wallet;
  if (!coverage && BigInt(wallet.known_requests) === 0n || wallet.complete_debit_picos === null && BigInt(wallet.known_requests) === 0n) return `${wallet.currency} ${unknown}`;
  const exact = formatPicoAmountString(wallet.complete_debit_picos ?? wallet.known_debit_picos, wallet.currency);
  // Settlement incompleteness is separate from the exact sum of posted debits.
  return exact === null ? `${wallet.currency} ${unknown}` : `${!coverage || BigInt(wallet.unknown_requests) > 0n ? "≥" : ""}${exact}`;
}

export function statisticsCacheRatio(totals: SelfStatisticsTotals): string | null {
  if (BigInt(totals.tokens.cache_ratio.valid_samples) === 0n) return null;
  return formatRatioPercent(totals.tokens.cache_ratio.read_tokens, totals.tokens.cache_ratio.total_input_tokens);
}

/** Number conversion is exclusively for chart coordinates; labels stay exact. */
export function statisticsTrendSeries(page: SelfStatisticsUsage, metric: SelfStatisticsMetric): Array<number | null> {
  return page.trend.map(({ totals }) => {
    if (!page.query_complete) return null;
    if (metric === "WALLET") return BigInt(totals.wallet.unknown_requests) > 0n ? null : picosToChartNumber(totals.wallet.known_debit_picos);
    if (metric === "TOKENS") {
      const value = statisticsTokenTotal(totals);
      if (BigInt(value.unknown_samples) > 0n || BigInt(totals.requests.total) > 0n && BigInt(value.known_samples) === 0n) return null;
      const number = Number(value.known_sum); return Number.isFinite(number) ? number : null;
    }
    return Number(totals.requests[metric === "REQUESTS" ? "total" : metric === "SUCCESS" ? "success" : "failed"]);
  });
}

export function statisticsGroupKey(group: SelfStatisticsGroup): string { return "id" in group ? `${group.kind}:${group.id}` : group.kind; }

/** Exact server boundaries and active filters are carried to the retained list. */
export function statisticsRecordQuery(page: SelfStatisticsUsage, filters: SelfStatisticsFilters): Record<string, string> {
  const query: Record<string, string> = { received_at_from: String(page.range.start_ms), received_at_to: String(page.range.end_ms) };
  if (filters.model) query[filters.model.kind === "PHYSICAL" ? "model_id" : "logical_model_id"] = filters.model.id;
  if (filters.api_key_id) query.api_key_id = filters.api_key_id;
  if (filters.operation) query.operation = filters.operation;
  return query;
}
