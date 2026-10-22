import type { StatisticsPage } from "../../../services/types/statistics";
import { formatRatioPercent } from "../../../utils/exactAmounts.ts";
import { moneyDisplayState, moneyTrendSeries, requestTrendSeries, tokenValueState, selectedMoney, quantityChartValue } from "../../../utils/statisticsPresentation.ts";

export function buildHomeMetrics(page: StatisticsPage) {
  const totals = page.current.totals, usage = totals.usage, money = selectedMoney(totals, page.metric);
  const state = (quantity: typeof usage.input_tokens) => tokenValueState(quantity.known_sum, [quantity]);
  const available = page.view === "REQUEST" || page.include_usage_details;
  const stateIfAvailable = (quantity: typeof usage.input_tokens) => available ? state(quantity) : { known: null, partial: false };
  const input = stateIfAvailable(usage.input_tokens), output = stateIfAvailable(usage.output_tokens), total = stateIfAvailable(usage.known_token_lower_bound);
  return {
    todayRequests: totals.requests.total, lifetimeRequests: page.lifetime.request_count, averageTtft: totals.quality.ttft,
    todayKnownInput: input.known, todayKnownOutput: output.known, todayKnownTotal: total.known,
    todayInputPartial: input.partial, todayOutputPartial: output.partial,
    lifetimeInput: page.lifetime.input_sum, lifetimeOutput: page.lifetime.output_sum,
    todayCacheHit: available && BigInt(usage.cache_ratio.valid_samples) > 0n ? formatRatioPercent(usage.cache_ratio.read_tokens, usage.cache_ratio.total_input_tokens) : null,
    lifetimeCacheHit: BigInt(page.lifetime.cache_ratio_valid_count) > 0n ? formatRatioPercent(page.lifetime.cache_ratio_read_sum, page.lifetime.cache_ratio_input_sum) : null,
    knownUsd: BigInt(money.known_usd_components) === 0n && !money.complete ? null : money.known_usd_picos,
    sourceAmounts: Object.entries(money.source_picos).sort(([a],[b]) => a.localeCompare(b)).map(([currency,picos]) => ({currency,picos})),
    moneyState: moneyDisplayState(money), tokenPartial: total.partial,
    requestSpark: requestTrendSeries(page.current.trend).total,
    tokenSpark: page.current.trend.map(point => available ? quantityChartValue(point.totals.usage.known_token_lower_bound) : null),
    moneySpark: moneyTrendSeries(page.current.trend, page.metric),
    cacheSpark: page.current.trend.map(({totals:{usage}}) => available && BigInt(usage.cache_ratio.valid_samples) > 0n && BigInt(usage.cache_ratio.total_input_tokens) > 0n ? Number(usage.cache_ratio.read_tokens) / Number(usage.cache_ratio.total_input_tokens) * 100 : null),
  };
}
