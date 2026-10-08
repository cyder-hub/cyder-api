import type { StatisticsPage } from "../../../services/types/statistics";
import { formatRatioPercent } from "../../../utils/exactAmounts.ts";
import { moneyDisplayState, moneyTrendSeries, requestTrendSeries, tokenValueState, selectedMoney } from "../../../utils/statisticsPresentation.ts";

export function buildHomeMetrics(page: StatisticsPage) {
  const totals=page.current.totals;const money=selectedMoney(totals,page.metric);
  const tokenLeaves = [totals.tokens.uncached_input, totals.tokens.cache_write_input, totals.tokens.cache_read_input, totals.tokens.output];
  const unknownTokenSamples = tokenLeaves.reduce((sum, item) => sum + item.unknown_samples, 0);
  const inputState = tokenValueState(totals.tokens.input_known_lower_bound, tokenLeaves.slice(0, 3));
  const outputState = tokenValueState(totals.tokens.output.known_sum, [totals.tokens.output]);
  const totalState = tokenValueState(totals.tokens.total_known_lower_bound, tokenLeaves);
  const lifetimeInput = (
    BigInt(page.lifetime.uncached_input_sum)
    + BigInt(page.lifetime.cache_write_input_sum)
    + BigInt(page.lifetime.cache_read_input_sum)
  ).toString();
  return {
    todayRequests: totals.requests.total,
    lifetimeRequests: page.lifetime.request_count,
    averageTtft: totals.quality.ttft,
    todayKnownInput: inputState.known,
    todayKnownOutput: outputState.known,
    todayKnownTotal: totalState.known,
    todayInputPartial: inputState.partial,
    todayOutputPartial: outputState.partial,
    lifetimeInput,
    lifetimeOutput: page.lifetime.output_sum,
    todayCacheHit: formatRatioPercent(totals.tokens.cache_ratio.read_tokens, totals.tokens.cache_ratio.total_input_tokens),
    lifetimeCacheHit: formatRatioPercent(page.lifetime.cache_ratio_read_sum, page.lifetime.cache_ratio_input_sum),
    knownUsd: money.known_usd_components === 0 && !money.complete
      ? null : money.known_usd_picos,
    sourceAmounts:Object.entries(money.source_picos).sort(([a],[b])=>a.localeCompare(b)).map(([currency,picos])=>({currency,picos})),
    moneyState: moneyDisplayState(money, page.current.projection),
    tokenPartial: unknownTokenSamples > 0,
    requestSpark: requestTrendSeries(page.current.trend).total,
    tokenSpark: page.current.trend.map(({ totals:{tokens:token} }) => {
      const leaves = [token.uncached_input, token.cache_write_input, token.cache_read_input, token.output];
      if (tokenValueState(token.total_known_lower_bound, leaves).known === null) return null;
      const value = Number(token.total_known_lower_bound);
      return Number.isFinite(value) ? value : null;
    }),
    moneySpark: moneyTrendSeries(page.current.trend,page.metric),
    cacheSpark: page.current.trend.map(({ totals:{tokens:token} }) => {
      const total = Number(token.cache_ratio.total_input_tokens);
      if (!Number.isFinite(total) || total === 0) return null;
      const read = Number(token.cache_ratio.read_tokens);
      return Number.isFinite(read) ? read / total * 100 : null;
    }),
  };
}
