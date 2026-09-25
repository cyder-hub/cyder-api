<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import { Button } from "@/components/ui/button";
import type { StatisticsMoneyMetric, StatisticsPage } from "@/services/types/statistics";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";
import {
  exactMoneyTooltip,
  formatAverageMs,
  moneyTrendSeries,
  requestTrendSeries,
  tokenTrendSeries,
  tokenValueState,
  ttftTrendSeries,
} from "@/utils/statisticsPresentation";

type GroupKind = "token" | "request" | "money" | "ttft";
interface RankRow {
  id: number;
  label: string;
  deleted: boolean;
  partial: boolean;
  display: string;
  value: number;
}
interface LineSpec {
  name: string;
  values: (number | null)[];
  exact: (index: number) => string;
}

const props = defineProps<{ kind: GroupKind; page: StatisticsPage }>();
const emit = defineEmits<{ metric: [value: "VALUATION" | "COST"] }>();
const { t, locale } = useI18n();
const unavailable = () => t("homeStats.noValidData");
const integer = (value: string | number) => formatIntegerString(String(value), locale.value) ?? unavailable();
const average = (sum: string, count: number) => {
  const value = formatAverageMs(sum, count);
  return value === null ? unavailable() : `${value} ms`;
};
const moneyText = (value: string) => formatPicoAmountString(value, "USD") ?? unavailable();
const tokenText = (known: string, quantities: StatisticsPage["token"]["output"][]) => {
  const state = tokenValueState(known, quantities);
  return state.known === null ? unavailable()
    : `${integer(state.known)}${state.partial ? ` · ${t("homeStats.partial")}` : ""}`;
};
const sourceAmounts = computed(() => Object.entries(props.page.money.totals.by_currency)
  .sort(([left], [right]) => left.localeCompare(right))
  .filter(([, totals]) => totals.source_known_count > 0)
  .map(([currency, totals]) => ({
    currency,
    text: formatPicoAmountString(totals.source_known_picos, currency) ?? unavailable(),
  })));

const summary = computed(() => {
  const page = props.page;
  switch (props.kind) {
    case "token": {
      const inputs = [page.token.uncached_input, page.token.cache_write_input, page.token.cache_read_input];
      return [
        [t("homeStats.totalInput"), tokenText(page.token.input_known_lower_bound, inputs)],
        [t("homeStats.output"), tokenText(page.token.output.known_sum, [page.token.output])],
        [t("homeStats.cacheRead"), tokenText(page.token.cache_read_input.known_sum, [page.token.cache_read_input])],
        [t("homeStats.cacheWrite"), tokenText(page.token.cache_write_input.known_sum, [page.token.cache_write_input])],
      ];
    }
    case "request": return [
      [t("homeStats.requests"), integer(page.request.total_count)],
      [t("homeStats.success"), integer(page.request.success_count)],
      [t("homeStats.failureIncludesCancelled"), integer(page.request.failure_count)],
    ];
    case "money": return [
      [t("homeStats.knownUsd"), page.money.totals.usd_known_count === 0 && !page.money.totals.complete
        ? unavailable() : moneyText(page.money.totals.known_usd_picos)],
      [t("homeStats.coverage"), page.money.totals.complete ? t("homeStats.complete") : t("homeStats.partial")],
    ];
    case "ttft": return [
      [t("homeStats.averageTtft"), average(page.request.ttft_ms.sum, page.request.ttft_ms.count)],
      [t("homeStats.validSamples"), integer(page.request.ttft_ms.count)],
    ];
  }
});

const labels = computed(() => props.page.trend.map((point) => new Intl.DateTimeFormat(locale.value, {
  timeZone: props.page.timezone, hour: "2-digit", minute: "2-digit", hourCycle: "h23",
}).format(new Date(point.bucket.start_ms))));

const lines = computed<LineSpec[]>(() => {
  const trend = props.page.trend;
  switch (props.kind) {
    case "token": {
      const series = tokenTrendSeries(trend);
      const spec = (name: string, values: (number | null)[], key: "uncached_input" | "cache_read_input" | "cache_write_input" | "output"): LineSpec => ({
        name, values,
        exact: (index) => {
          const quantity = trend[index]?.token[key];
          return quantity ? tokenText(quantity.known_sum, [quantity]) : unavailable();
        },
      });
      return [
        spec(t("homeStats.uncachedInput"), series.uncached, "uncached_input"),
        spec(t("homeStats.cacheRead"), series.cacheRead, "cache_read_input"),
        spec(t("homeStats.cacheWrite"), series.cacheWrite, "cache_write_input"),
        spec(t("homeStats.output"), series.output, "output"),
      ];
    }
    case "request": {
      const series = requestTrendSeries(trend);
      return [
        { name: t("homeStats.requests"), values: series.total, exact: (index) => integer(trend[index]?.request.total_count ?? 0) },
        { name: t("homeStats.success"), values: series.success, exact: (index) => integer(trend[index]?.request.success_count ?? 0) },
        { name: t("homeStats.failureIncludesCancelled"), values: series.failure, exact: (index) => integer(trend[index]?.request.failure_count ?? 0) },
      ];
    }
    case "money": return [{
      name: t("homeStats.knownUsd"), values: moneyTrendSeries(trend),
      exact: (index) => {
        const value = trend[index]?.money;
        if (!value || value.usd_value_picos === null) return unavailable();
        const exact = exactMoneyTooltip(value) ?? unavailable();
        return value.complete ? exact : `${exact} · ${t("homeStats.partial")}`;
      },
    }];
    case "ttft": return [{
      name: t("homeStats.averageTtft"), values: ttftTrendSeries(trend),
      exact: (index) => {
        const value = trend[index]?.request.ttft_ms;
        return value ? average(value.sum, value.count) : unavailable();
      },
    }];
  }
});

const chartOption = computed<EChartsOption>(() => ({
  animationDuration: 180,
  color: ["#111827", "#6b7280", "#9ca3af", "#d1d5db"],
  tooltip: {
    trigger: "axis", renderMode: "richText", appendToBody: true,
    formatter: (params: unknown) => {
      const items = (Array.isArray(params) ? params : [params]) as { dataIndex?: number }[];
      const index = items[0]?.dataIndex ?? -1;
      if (index < 0 || index >= props.page.trend.length) return "";
      return [labels.value[index], ...lines.value.map((line) => `${line.name}: ${line.exact(index)}`)].join("\n");
    },
  },
  legend: lines.value.length > 1
    ? { type: "scroll", top: 0, icon: "roundRect", textStyle: { color: "#6b7280", fontSize: 11 } }
    : { show: false },
  grid: { left: 8, right: 12, top: lines.value.length > 1 ? 40 : 14, bottom: 24, containLabel: true },
  xAxis: { type: "category", boundaryGap: false, data: labels.value, axisLabel: { color: "#6b7280", hideOverlap: true }, axisLine: { lineStyle: { color: "#e5e7eb" } }, axisTick: { show: false } },
  yAxis: { type: "value", min: 0, axisLabel: { color: "#6b7280" }, splitLine: { lineStyle: { color: "#e5e7eb", type: "dashed" } } },
  series: lines.value.map((line) => ({ name: line.name, type: "line" as const, showSymbol: false, connectNulls: false, data: line.values, lineStyle: { width: 2 } })),
}));

const ranks = computed<RankRow[]>(() => {
  const identity = (row: { stable_id: number; provider_name: string | null; name: string; deleted: boolean }) => ({
    id: row.stable_id,
    label: `${row.provider_name ? `${row.provider_name} / ` : ""}${row.name}`,
    deleted: row.deleted,
  });
  switch (props.kind) {
    case "request": return props.page.ranks.request.combination_count.map((row) => ({
      ...identity(row), partial: false, display: integer(row.request.total_count), value: row.request.total_count,
    }));
    case "token": return props.page.ranks.token.combination.map((row) => {
      const token = row.token;
      const state = tokenValueState(token.total_known_lower_bound, [token.uncached_input, token.cache_write_input, token.cache_read_input, token.output]);
      return { ...identity(row), partial: state.partial, display: state.known === null ? unavailable() : integer(state.known), value: Number(token.total_known_lower_bound) };
    });
    case "money": return props.page.ranks.money.combination.map((row) => ({
      ...identity(row),
      partial: row.coverage.unknown_amount_count > 0 || row.coverage.missing_fx_count > 0
        || row.coverage.unclassified_count > 0 || row.coverage.pending_projection_count > 0,
      display: moneyText(row.coverage.known_usd_picos),
      value: Number(row.coverage.known_usd_picos),
    }));
    case "ttft": return props.page.ranks.request.combination_ttft.map((row) => ({
      ...identity(row), partial: false,
      display: `${average(row.request.ttft_ms.sum, row.request.ttft_ms.count)} · n=${integer(row.request.ttft_ms.count)}`,
      value: Number(row.request.ttft_ms.sum) / row.request.ttft_ms.count,
    }));
  }
});
const rankMax = computed(() => Math.max(0, ...ranks.value.map((row) => Number.isFinite(row.value) ? row.value : 0)));
const rankWidth = (value: number) => rankMax.value > 0 && Number.isFinite(value)
  ? `${Math.max(2, Math.min(100, value / rankMax.value * 100))}%` : "0%";
const title = computed(() => t(`homeStats.groups.${props.kind}`));
const rankTitle = computed(() => props.kind === "ttft" ? t("homeStats.fastestTtft") : t("homeStats.topFive"));
const currentMoneyMetric = computed<StatisticsMoneyMetric>(() => props.page.money.metric);
</script>

<template>
  <section class="min-w-0 space-y-4 border-t border-border pt-5" :data-home-group="kind">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-0">
        <h2 class="text-base font-semibold text-foreground">{{ title }}</h2>
        <div class="mt-2 flex flex-wrap gap-x-5 gap-y-1 text-xs text-muted-foreground">
          <span v-for="([label, value], index) in summary" :key="index">
            {{ label }} <strong class="font-medium text-foreground tabular-nums">{{ value }}</strong>
          </span>
        </div>
        <div v-if="kind === 'money' && sourceAmounts.length" class="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-xs tabular-nums">
          <span v-for="item in sourceAmounts" :key="item.currency">{{ item.text }}</span>
        </div>
      </div>
      <div v-if="kind === 'money'" class="flex shrink-0 gap-1" :aria-label="t('homeStats.moneyMetric')">
        <Button size="sm" :variant="currentMoneyMetric === 'VALUATION' ? 'default' : 'outline'" @click="emit('metric', 'VALUATION')">{{ t('homeStats.valuation') }}</Button>
        <Button size="sm" :variant="currentMoneyMetric === 'COST' ? 'default' : 'outline'" @click="emit('metric', 'COST')">{{ t('homeStats.cost') }}</Button>
      </div>
    </div>
    <div class="grid min-w-0 gap-4 lg:grid-cols-[minmax(0,1.65fr)_minmax(0,1fr)]">
      <div class="min-w-0 rounded-lg border border-border bg-white p-3">
        <h3 class="text-xs font-medium text-muted-foreground">{{ t('homeStats.todayTrend') }}</h3>
        <div class="mt-2 h-60 min-h-60"><ECharts class="h-full w-full" :option="chartOption" /></div>
      </div>
      <div class="min-w-0 rounded-lg border border-border bg-white p-3">
        <h3 class="text-xs font-medium text-muted-foreground">{{ rankTitle }}</h3>
        <ol v-if="ranks.length" class="mt-3 space-y-3">
          <li v-for="(row, index) in ranks" :key="row.id" class="min-w-0">
            <div class="flex min-w-0 justify-between gap-3 text-xs">
              <span class="min-w-0 truncate" :title="row.label">{{ index + 1 }}. {{ row.label }}<span v-if="row.deleted" class="ml-1 text-muted-foreground">{{ t('homeStats.deleted') }}</span></span>
              <span class="shrink-0 font-medium tabular-nums">{{ row.display }}<span v-if="row.partial" class="ml-1 text-muted-foreground">{{ t('homeStats.partial') }}</span></span>
            </div>
            <div class="mt-1 h-1.5 overflow-hidden rounded-full bg-muted"><div class="h-full rounded-full bg-gray-700" :style="{ width: rankWidth(row.value) }" /></div>
          </li>
        </ol>
        <p v-else class="mt-5 text-xs text-muted-foreground">{{ t('homeStats.noValidData') }}</p>
      </div>
    </div>
  </section>
</template>
