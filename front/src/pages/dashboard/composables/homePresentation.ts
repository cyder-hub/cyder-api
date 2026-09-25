import type { StatisticsPage } from "../../../services/types/statistics";
import { formatRatioPercent } from "../../../utils/exactAmounts.ts";
import { moneyDisplayState, moneyTrendSeries, requestTrendSeries, tokenValueState } from "../../../utils/statisticsPresentation.ts";

export function buildHomeMetrics(page: StatisticsPage) {
  const tokenLeaves = [page.token.uncached_input, page.token.cache_write_input, page.token.cache_read_input, page.token.output];
  const unknownTokenSamples = tokenLeaves.reduce((sum, item) => sum + item.unknown_samples, 0);
  const inputState = tokenValueState(page.token.input_known_lower_bound, tokenLeaves.slice(0, 3));
  const outputState = tokenValueState(page.token.output.known_sum, [page.token.output]);
  const totalState = tokenValueState(page.token.total_known_lower_bound, tokenLeaves);
  const lifetimeInput = (
    BigInt(page.lifetime.uncached_input_sum)
    + BigInt(page.lifetime.cache_write_input_sum)
    + BigInt(page.lifetime.cache_read_input_sum)
  ).toString();
  return {
    todayRequests: page.request.total_count,
    lifetimeRequests: page.lifetime.request_count,
    averageTtft: page.request.ttft_ms,
    todayKnownInput: inputState.known,
    todayKnownOutput: outputState.known,
    todayKnownTotal: totalState.known,
    todayInputPartial: inputState.partial,
    todayOutputPartial: outputState.partial,
    lifetimeInput,
    lifetimeOutput: page.lifetime.output_sum,
    todayCacheHit: formatRatioPercent(page.token.cache_ratio.read_tokens, page.token.cache_ratio.total_input_tokens),
    lifetimeCacheHit: formatRatioPercent(page.lifetime.cache_ratio_read_sum, page.lifetime.cache_ratio_input_sum),
    knownUsd: page.money.totals.usd_known_count === 0 && !page.money.totals.complete
      ? null : page.money.totals.known_usd_picos,
    sourceAmounts: Object.entries(page.money.totals.by_currency)
      .filter(([, value]) => value.source_known_count > 0)
      .sort(([left], [right]) => left.localeCompare(right))
      .map(([currency, value]) => ({ currency, picos: value.source_known_picos })),
    moneyState: moneyDisplayState(page.money.totals, page.projection),
    tokenPartial: unknownTokenSamples > 0,
    requestSpark: requestTrendSeries(page.trend).total,
    tokenSpark: page.trend.map(({ token }) => {
      const leaves = [token.uncached_input, token.cache_write_input, token.cache_read_input, token.output];
      if (tokenValueState(token.total_known_lower_bound, leaves).known === null) return null;
      const value = Number(token.total_known_lower_bound);
      return Number.isFinite(value) ? value : null;
    }),
    moneySpark: moneyTrendSeries(page.trend),
    cacheSpark: page.trend.map(({ token }) => {
      const total = Number(token.cache_ratio.total_input_tokens);
      if (!Number.isFinite(total) || total === 0) return null;
      const read = Number(token.cache_ratio.read_tokens);
      return Number.isFinite(read) ? read / total * 100 : null;
    }),
  };
}
