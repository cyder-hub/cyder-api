import type { SelfStatisticsFilters, SelfStatisticsGroup, SelfStatisticsTokenValue, SelfStatisticsTotals, SelfStatisticsUsage } from "../../services/types/selfStatistics";
import { formatIntegerString, formatPicoAmountString, formatRatioPercent, picosToChartNumber } from "../../utils/exactAmounts.ts";

export type SelfStatisticsMetric = "REQUESTS" | "SUCCESS" | "FAILED" | "TOKENS" | "WALLET";

export function statisticsTokenTotal(totals: SelfStatisticsTotals): SelfStatisticsTokenValue {
  const values = [totals.tokens.input, totals.tokens.output];
  return { known_sum: values.reduce((sum, value) => sum + BigInt(value.known_sum), 0n).toString(),
    known_samples: values.reduce((sum, value) => sum + value.known_samples, 0),
    unknown_samples: values.reduce((sum, value) => sum + value.unknown_samples, 0) };
}

export function statisticsTokenText(value: SelfStatisticsTokenValue, requests: number, coverage: boolean, unknown: string, locale?: string): string {
  if ((requests > 0 || !coverage) && value.known_samples === 0 && BigInt(value.known_sum) === 0n) return unknown;
  const exact = formatIntegerString(value.known_sum, locale);
  if (exact === null) return unknown;
  return `${!coverage || value.unknown_samples > 0 ? "≥" : ""}${exact}`;
}

export function statisticsWalletText(totals: SelfStatisticsTotals, coverage: boolean, unknown: string): string {
  const wallet = totals.wallet;
  if (!coverage && wallet.known_requests === 0 || wallet.complete_debit_picos === null && wallet.known_requests === 0) return `${wallet.currency} ${unknown}`;
  const exact = formatPicoAmountString(wallet.complete_debit_picos ?? wallet.known_debit_picos, wallet.currency);
  return exact === null ? `${wallet.currency} ${unknown}` : `${!coverage || wallet.complete_debit_picos === null ? "≥" : ""}${exact}`;
}

export function statisticsCacheRatio(totals: SelfStatisticsTotals): string | null {
  if (totals.tokens.cache_ratio.valid_components === 0) return null;
  return formatRatioPercent(totals.tokens.cache_ratio.read_tokens, totals.tokens.cache_ratio.total_input_tokens);
}

/** Number conversion is exclusively for chart coordinates; labels stay exact. */
export function statisticsTrendSeries(page: SelfStatisticsUsage, metric: SelfStatisticsMetric): Array<number | null> {
  return page.trend.map(({ totals }) => {
    if (!page.projection.coverage_complete) return null;
    if (metric === "WALLET") return picosToChartNumber(totals.wallet.complete_debit_picos);
    if (metric === "TOKENS") {
      const value = statisticsTokenTotal(totals);
      if (value.unknown_samples > 0 || totals.requests.total > 0 && value.known_samples === 0) return null;
      const number = Number(value.known_sum); return Number.isFinite(number) ? number : null;
    }
    return totals.requests[metric === "REQUESTS" ? "total" : metric === "SUCCESS" ? "success" : "failed"];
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
