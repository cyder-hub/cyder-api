<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import { Button } from "@/components/ui/button";
import type { StatisticsMoneyMetric, StatisticsPage } from "@/services/types/statistics";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";
import { exactMoneyTooltip, moneyTrendSeries, requestTrendSeries, tokenTrendSeries, tokenValueState } from "@/utils/statisticsPresentation";

type Kind = "request" | "token" | "money";
interface RankRow { id: number; label: string; deleted: boolean; partial: boolean; display: string; value: string }
interface Line { name: string; values: (number | null)[]; exact: (index: number) => string }

const props = defineProps<{ kind: Kind; page: StatisticsPage }>();
const emit = defineEmits<{ metric: [value: StatisticsMoneyMetric] }>();
const { t, locale } = useI18n();
const unavailable = () => t("homeStats.noValidData");
const integer = (value: string | number) => formatIntegerString(String(value), locale.value) ?? unavailable();
const money = (value: string) => formatPicoAmountString(value, "USD") ?? unavailable();
const tokenText = (known: string, quantities: StatisticsPage["token"]["output"][]) => {
  const state = tokenValueState(known, quantities);
  return state.known === null ? unavailable()
    : `${integer(state.known)}${state.partial ? ` · ${t("homeStats.partial")}` : ""}`;
};
const sourceAmounts = computed(() => Object.entries(props.page.money.totals.by_currency)
  .sort(([left], [right]) => left.localeCompare(right))
  .filter(([, value]) => value.source_known_count > 0)
  .map(([currency, value]) => formatPicoAmountString(value.source_known_picos, currency) ?? unavailable()));
const summary = computed(() => {
  const page = props.page;
  if (props.kind === "request") return [
    [t("homeStats.requests"), integer(page.request.total_count)],
    [t("homeStats.success"), integer(page.request.success_count)],
    [t("homeStats.failureIncludesCancelled"), integer(page.request.failure_count)],
  ];
  if (props.kind === "token") return [
    [t("usageStatistics.totalTokens"), tokenText(page.token.total_known_lower_bound, [page.token.uncached_input, page.token.cache_write_input, page.token.cache_read_input, page.token.output])],
    [t("homeStats.totalInput"), tokenText(page.token.input_known_lower_bound, [page.token.uncached_input, page.token.cache_write_input, page.token.cache_read_input])],
    [t("homeStats.output"), tokenText(page.token.output.known_sum, [page.token.output])],
    [t("homeStats.cacheRead"), tokenText(page.token.cache_read_input.known_sum, [page.token.cache_read_input])],
    [t("homeStats.cacheWrite"), tokenText(page.token.cache_write_input.known_sum, [page.token.cache_write_input])],
  ];
  return [
    [t("homeStats.knownUsd"), page.money.totals.usd_known_count === 0 && !page.money.totals.complete ? unavailable() : money(page.money.totals.known_usd_picos)],
    [t("homeStats.coverage"), page.money.totals.complete ? t("homeStats.complete") : t("homeStats.partial")],
  ];
});
const labels = computed(() => props.page.trend.map(({ bucket }) => `${bucket.local_start} (${bucket.utc_offset_seconds >= 0 ? "+" : ""}${bucket.utc_offset_seconds / 3600}h)`));
const lines = computed<Line[]>(() => {
  const trend = props.page.trend;
  if (props.kind === "request") {
    const series = requestTrendSeries(trend);
    return [
      { name: t("homeStats.requests"), values: series.total, exact: (index) => integer(trend[index]?.request.total_count ?? 0) },
      { name: t("homeStats.success"), values: series.success, exact: (index) => integer(trend[index]?.request.success_count ?? 0) },
      { name: t("homeStats.failureIncludesCancelled"), values: series.failure, exact: (index) => integer(trend[index]?.request.failure_count ?? 0) },
    ];
  }
  if (props.kind === "token") {
    const series = tokenTrendSeries(trend);
    const line = (name: string, values: (number | null)[], key: "uncached_input" | "cache_read_input" | "cache_write_input" | "output"): Line => ({
      name, values, exact: (index) => trend[index] ? tokenText(trend[index].token[key].known_sum, [trend[index].token[key]]) : unavailable(),
    });
    return [
      line(t("homeStats.uncachedInput"), series.uncached, "uncached_input"),
      line(t("homeStats.cacheRead"), series.cacheRead, "cache_read_input"),
      line(t("homeStats.cacheWrite"), series.cacheWrite, "cache_write_input"),
      line(t("homeStats.output"), series.output, "output"),
    ];
  }
  return [{
    name: t("homeStats.knownUsd"), values: moneyTrendSeries(trend),
    exact: (index) => {
      const value = trend[index]?.money;
      if (!value || value.usd_value_picos === null) return unavailable();
      const exact = exactMoneyTooltip(value) ?? unavailable();
      return value.complete ? exact : `${exact} · ${t("homeStats.partial")}`;
    },
  }];
});
const chartOption = computed<EChartsOption>(() => ({
  animationDuration: 180,
  color: ["#111827", "#6b7280", "#9ca3af", "#d1d5db"],
  tooltip: {
    trigger: "axis", renderMode: "richText", appendToBody: true,
    formatter: (params: unknown) => {
      const items = (Array.isArray(params) ? params : [params]) as { dataIndex?: number }[];
      const index = items[0]?.dataIndex ?? -1;
      return index < 0 || index >= props.page.trend.length ? ""
        : [labels.value[index], ...lines.value.map((line) => `${line.name}: ${line.exact(index)}`)].join("\n");
    },
  },
  legend: lines.value.length > 1 ? { type: "scroll", top: 0, icon: "roundRect", textStyle: { color: "#6b7280", fontSize: 11 } } : { show: false },
  grid: { left: 8, right: 12, top: lines.value.length > 1 ? 40 : 14, bottom: 28, containLabel: true },
  xAxis: { type: "category", boundaryGap: false, data: labels.value, axisLabel: { color: "#6b7280", hideOverlap: true }, axisLine: { lineStyle: { color: "#e5e7eb" } }, axisTick: { show: false } },
  yAxis: { type: "value", min: 0, axisLabel: { color: "#6b7280" }, splitLine: { lineStyle: { color: "#e5e7eb", type: "dashed" } } },
  series: lines.value.map((line) => ({ name: line.name, type: "line" as const, showSymbol: false, connectNulls: false, data: line.values, lineStyle: { width: 2 } })),
}));
const identity = (row: { stable_id: number; provider_name: string | null; name: string; deleted: boolean }) => ({
  id: row.stable_id, label: `${row.provider_name ? `${row.provider_name} / ` : ""}${row.name}`, deleted: row.deleted,
});
const partial = (coverage: { unknown_amount_count: number; missing_fx_count: number; unclassified_count: number; pending_projection_count: number }) =>
  coverage.unknown_amount_count > 0 || coverage.missing_fx_count > 0 || coverage.unclassified_count > 0 || coverage.pending_projection_count > 0;
const rows = computed((): { combination: RankRow[]; apiKey: RankRow[] } => {
  const ranks = props.page.ranks;
  if (props.kind === "request") {
    const map = (row: typeof ranks.request.combination_count[number]): RankRow => ({
      ...identity(row), partial: false, display: integer(row.request.total_count), value: String(row.request.total_count),
    });
    return { combination: ranks.request.combination_count.map(map), apiKey: ranks.request.api_key_count.map(map) };
  }
  if (props.kind === "token") {
    const map = (row: typeof ranks.token.combination[number]): RankRow => {
      const token = row.token;
      const state = tokenValueState(token.total_known_lower_bound, [token.uncached_input, token.cache_write_input, token.cache_read_input, token.output]);
      return { ...identity(row), partial: state.partial, display: state.known === null ? unavailable() : integer(state.known), value: token.total_known_lower_bound };
    };
    return { combination: ranks.token.combination.map(map), apiKey: ranks.token.api_key.map(map) };
  }
  const map = (row: typeof ranks.money.combination[number]): RankRow => ({
    ...identity(row), partial: partial(row.coverage), display: money(row.coverage.known_usd_picos), value: row.coverage.known_usd_picos,
  });
  return { combination: ranks.money.combination.map(map), apiKey: ranks.money.api_key.map(map) };
});
const rankGroups = computed(() => [
  { key: "combination", title: t("usageStatistics.combinationTop"), rows: rows.value.combination },
  { key: "apiKey", title: t("usageStatistics.apiKeyTop"), rows: rows.value.apiKey },
]);
function rankWidth(value: string, group: RankRow[]): string {
  const max = group.reduce((current, row) => BigInt(row.value) > current ? BigInt(row.value) : current, 0n);
  if (max === 0n) return "0%";
  return `${Number(BigInt(value) * 1000n / max) / 10}%`;
}
</script>

<template>
  <section class="min-w-0 space-y-4 border-t border-border pt-5" :data-usage-group="kind">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-0">
        <h2 class="text-base font-semibold">{{ t(`homeStats.groups.${kind}`) }}</h2>
        <div class="mt-2 flex flex-wrap gap-x-5 gap-y-1 text-xs text-muted-foreground">
          <span v-for="([label, value], index) in summary" :key="index">{{ label }} <strong class="font-medium text-foreground tabular-nums">{{ value }}</strong></span>
        </div>
        <div v-if="kind === 'money' && sourceAmounts.length" class="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-xs tabular-nums">
          <span v-for="(value, index) in sourceAmounts" :key="index">{{ value }}</span>
        </div>
      </div>
      <div v-if="kind === 'money'" class="flex flex-wrap gap-1" :aria-label="t('homeStats.moneyMetric')">
        <Button v-for="metric in (['VALUATION', 'COST', 'WALLET_DEBIT'] as const)" :key="metric" size="sm" :variant="page.money.metric === metric ? 'default' : 'outline'" @click="emit('metric', metric)">
          {{ t(`usageStatistics.metrics.${metric}`) }}
        </Button>
      </div>
    </div>
    <div class="grid min-w-0 gap-4 xl:grid-cols-3">
      <div class="min-w-0 rounded-lg border border-border bg-white p-3" data-usage-trend>
        <h3 class="text-xs font-medium text-muted-foreground">{{ t('usageStatistics.trend') }}</h3>
        <div class="mt-2 h-64 min-h-64"><ECharts class="h-full w-full" :option="chartOption" /></div>
      </div>
      <div v-for="group in rankGroups" :key="group.key" class="min-w-0 rounded-lg border border-border bg-white p-3" :data-usage-rank="group.key">
        <h3 class="text-xs font-medium text-muted-foreground">{{ group.title }}</h3>
        <ol v-if="group.rows.length" class="mt-3 max-h-64 space-y-3 overflow-y-auto">
          <li v-for="(row, index) in group.rows" :key="row.id" class="min-w-0">
            <div class="flex min-w-0 justify-between gap-2 text-xs">
              <span class="min-w-0 truncate" :title="row.label">{{ index + 1 }}. {{ row.label }}<span v-if="row.deleted" class="ml-1 text-muted-foreground">{{ t('homeStats.deleted') }}</span></span>
              <span class="shrink-0 font-medium tabular-nums">{{ row.display }}<span v-if="row.partial" class="ml-1 text-muted-foreground">{{ t('homeStats.partial') }}</span></span>
            </div>
            <div class="mt-1 h-1.5 overflow-hidden rounded-full bg-muted"><div class="h-full rounded-full bg-gray-700" :style="{ width: rankWidth(row.value, group.rows) }" /></div>
          </li>
        </ol>
        <p v-else class="mt-5 text-xs text-muted-foreground">{{ t('homeStats.noValidData') }}</p>
      </div>
    </div>
  </section>
</template>
