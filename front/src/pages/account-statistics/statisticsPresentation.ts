import type { SelfStatisticsGroup, SelfStatisticsTokenValue, SelfStatisticsTotals, SelfStatisticsUsage } from "../../services/types/selfStatistics";
import { formatTokenCount, formatAggregatePicoAmount, formatPicoAmountString, formatRatioPercent, picosToChartNumber } from "../../utils/exactAmounts.ts";

export type SelfStatisticsMetric = "REQUESTS" | "SUCCESS" | "FAILED" | "INPUT_TOKENS" | "OUTPUT_TOKENS" | "TOKENS" | "WALLET";

export function statisticsTokenMetric(totals: SelfStatisticsTotals, metric: SelfStatisticsMetric): SelfStatisticsTokenValue | null {
  return metric === "INPUT_TOKENS" ? totals.tokens.input : metric === "OUTPUT_TOKENS" ? totals.tokens.output : metric === "TOKENS" ? statisticsTokenTotal(totals) : null;
}

export function statisticsTokenTotal(totals: SelfStatisticsTotals): SelfStatisticsTokenValue {
  return totals.tokens.known_token_lower_bound;
}

export function statisticsTokenText(value: SelfStatisticsTokenValue, requests: string | number, coverage: boolean, unknown: string, locale?: string): string {
  if ((BigInt(requests) > 0n || !coverage) && BigInt(value.known_samples) === 0n && BigInt(value.known_sum) === 0n) return unknown;
  const exact = formatTokenCount(value.known_sum, locale);
  if (exact === null) return unknown;
  return `${!coverage || BigInt(value.unknown_samples) > 0n ? "≥" : ""}${exact}`;
}

export function statisticsWalletText(totals: SelfStatisticsTotals, coverage: boolean, unknown: string, aggregate = true): string {
  const wallet = totals.wallet;
  if (!coverage && BigInt(wallet.known_requests) === 0n || wallet.complete_debit_picos === null && BigInt(wallet.known_requests) === 0n) return `${wallet.currency} ${unknown}`;
  const exact = (aggregate ? formatAggregatePicoAmount : formatPicoAmountString)(wallet.complete_debit_picos ?? wallet.known_debit_picos, wallet.currency);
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
    const value = statisticsTokenMetric(totals, metric);
    if (value) {
      if (BigInt(value.unknown_samples) > 0n || BigInt(totals.requests.total) > 0n && BigInt(value.known_samples) === 0n) return null;
      const number = Number(value.known_sum); return Number.isFinite(number) ? number : null;
    }
    return Number(totals.requests[metric === "REQUESTS" ? "total" : metric === "SUCCESS" ? "success" : "failed"]);
  });
}

export function statisticsGroupKey(group: SelfStatisticsGroup): string { return "id" in group ? `${group.kind}:${group.id}` : group.kind; }

/** Fixed calendar display in the query timezone, without a timezone suffix. */
export function statisticsTimestamp(value: number, timezone: string): string {
  try {
    const parts = Object.fromEntries(new Intl.DateTimeFormat("en-CA", {
      timeZone: timezone, year: "numeric", month: "2-digit", day: "2-digit",
      hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23",
    }).formatToParts(new Date(value)).map(part => [part.type, part.value]));
    return `${parts.year}-${parts.month}-${parts.day} ${parts.hour}:${parts.minute}:${parts.second}`;
  } catch { return "/"; }
}

export function statisticsTrendTooltip(time: string, rows: Array<{ label: string; value: string; detail?: string }>): string {
  const escape = (text: string) => text.replace(/[&<>"']/g, character => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[character]!);
  return `<div data-self-trend-tooltip><div class="mb-2 whitespace-nowrap text-xs text-gray-500">${escape(time)}</div>${rows.map(row => `<div class="flex items-start justify-between gap-6 py-0.5 text-sm"><span class="text-gray-500">${escape(row.label)}</span><span class="text-right font-medium tabular-nums">${escape(row.value)}${row.detail ? `<span class="block text-xs font-normal text-gray-500">${escape(row.detail)}</span>` : ""}</span></div>`).join("")}</div>`;
}
