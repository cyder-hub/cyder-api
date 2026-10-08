<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import { Button } from "@/components/ui/button";
import type { StatisticsMoneyMetric, StatisticsPage } from "@/services/types/statistics";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";
import { recordDrilldownQuery } from "@/utils/operationsStatisticsPresentation";
import { RouteName } from "@/router/route-names";
import {
  exactMoneyTooltip,
  selectedMoney,modelRowIdentity,
  formatAverageMs,
  moneyTrendSeries,
  requestTrendSeries,
  tokenTrendSeries,
  tokenValueState,
  ttftTrendSeries,
} from "@/utils/statisticsPresentation";

type GroupKind = "token" | "request" | "money" | "ttft";
interface RankRow {
  id: string;
  label: string;
  query:Record<string,string>;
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
const tokenText = (known: string, quantities: StatisticsPage["current"]["totals"]["tokens"]["output"][]) => {
  const state = tokenValueState(known, quantities);
  return state.known === null ? unavailable()
    : `${integer(state.known)}${state.partial ? ` · ${t("homeStats.partial")}` : ""}`;
};
const sourceAmounts=computed(()=>Object.entries(selectedMoney(props.page.current.totals,props.page.metric).source_picos).sort(([a],[b])=>a.localeCompare(b)).map(([currency,amount])=>({currency,text:formatPicoAmountString(amount,currency) ?? unavailable()})));

const summary = computed(() => {
  const page = props.page;
  switch (props.kind) {
    case "token": {
      const inputs = [page.current.totals.tokens.uncached_input, page.current.totals.tokens.cache_write_input, page.current.totals.tokens.cache_read_input];
      return [
        [t("homeStats.totalInput"), tokenText(page.current.totals.tokens.input_known_lower_bound, inputs)],
        [t("homeStats.output"), tokenText(page.current.totals.tokens.output.known_sum, [page.current.totals.tokens.output])],
        [t("homeStats.cacheRead"), tokenText(page.current.totals.tokens.cache_read_input.known_sum, [page.current.totals.tokens.cache_read_input])],
        [t("homeStats.cacheWrite"), tokenText(page.current.totals.tokens.cache_write_input.known_sum, [page.current.totals.tokens.cache_write_input])],
      ];
    }
    case "request": return [
      [t("homeStats.requests"), integer(page.current.totals.requests.total)],
      [t("homeStats.success"), integer(page.current.totals.requests.success)],
      [t("homeStats.failureIncludesCancelled"), integer((page.current.totals.requests.error+page.current.totals.requests.cancelled))],
    ];
    case "money": return [
      [t("homeStats.knownUsd"), selectedMoney(page.current.totals,page.metric).known_usd_components === 0 && !selectedMoney(page.current.totals,page.metric).complete
        ? unavailable() : moneyText(selectedMoney(page.current.totals,page.metric).known_usd_picos)],
      [t("homeStats.coverage"), selectedMoney(page.current.totals,page.metric).complete ? t("homeStats.complete") : t("homeStats.partial")],
    ];
    case "ttft": return [
      [t("homeStats.averageTtft"), average(page.current.totals.quality.ttft.sum_ms, page.current.totals.quality.ttft.valid_samples)],
      [t("homeStats.validSamples"), integer(page.current.totals.quality.ttft.valid_samples)],
    ];
  }
});

const labels = computed(() => props.page.current.trend.map((point) => new Intl.DateTimeFormat(locale.value, {
  timeZone: props.page.timezone, hour: "2-digit", minute: "2-digit", hourCycle: "h23",
}).format(new Date(point.bucket.start_ms))));

const lines = computed<LineSpec[]>(() => {
  const trend = props.page.current.trend;
  switch (props.kind) {
    case "token": {
      const series = tokenTrendSeries(trend);
      const spec = (name: string, values: (number | null)[], key: "uncached_input" | "cache_read_input" | "cache_write_input" | "output"): LineSpec => ({
        name, values,
        exact: (index) => {
          const quantity = trend[index]?.totals.tokens[key];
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
        { name: t("homeStats.requests"), values: series.total, exact: (index) => integer(trend[index]?.totals.requests.total ?? 0) },
        { name: t("homeStats.success"), values: series.success, exact: (index) => integer(trend[index]?.totals.requests.success ?? 0) },
        { name: t("homeStats.failureIncludesCancelled"), values: series.failure, exact: (index) => integer((trend[index]?.totals.requests.error ?? 0)+(trend[index]?.totals.requests.cancelled ?? 0)) },
      ];
    }
    case "money": return [{
      name: t("homeStats.knownUsd"), values: moneyTrendSeries(trend,props.page.metric),
      exact: (index) => {
        const value = trend[index] ? selectedMoney(trend[index].totals,props.page.metric) : undefined;
        if (!value || value.usd_value_picos === null) return unavailable();
        const exact = exactMoneyTooltip(value) ?? unavailable();
        return value.complete ? exact : `${exact} · ${t("homeStats.partial")}`;
      },
    }];
    case "ttft": return [{
      name: t("homeStats.averageTtft"), values: ttftTrendSeries(trend),
      exact: (index) => {
        const value = trend[index]?.totals.quality.ttft;
        return value ? average(value.sum_ms, value.valid_samples) : unavailable();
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
      if (index < 0 || index >= props.page.current.trend.length) return "";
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

const ranks=computed<RankRow[]>(()=>props.page.models.items.map(row=>{
  const token=row.current.tokens;const money=selectedMoney(row.current,props.page.metric);const timing=row.current.quality.ttft;
  const identity={id:modelRowIdentity(row),label:row.name ?? (row.group.id ? `#${row.group.id}` : t(`usageStatistics.groupKinds.${row.group.kind}`)),query:Object.fromEntries(recordDrilldownQuery(props.page,row.group)),deleted:false};
  if(props.kind==="request") return {...identity,partial:false,display:integer(row.current.requests.total),value:row.current.requests.total};
  if(props.kind==="token") {const state=tokenValueState(token.total_known_lower_bound,[token.uncached_input,token.cache_write_input,token.cache_read_input,token.output]);return {...identity,partial:state.partial,display:state.known===null ? unavailable() : integer(state.known),value:Number(token.total_known_lower_bound)};}
  if(props.kind==="money") return {...identity,partial:!money.complete,display:money.known_usd_components===0 && !money.complete ? unavailable() : moneyText(money.known_usd_picos),value:Number(money.known_usd_picos)};
  return {...identity,partial:false,display:`${average(timing.sum_ms,timing.valid_samples)} · n=${integer(timing.valid_samples)}`,value:timing.valid_samples ? Number(timing.sum_ms)/timing.valid_samples : 0};
}));
const rankMax = computed(() => Math.max(0, ...ranks.value.map((row) => Number.isFinite(row.value) ? row.value : 0)));
const rankWidth = (value: number) => rankMax.value > 0 && Number.isFinite(value)
  ? `${Math.max(2, Math.min(100, value / rankMax.value * 100))}%` : "0%";
const title = computed(() => t(`homeStats.groups.${props.kind}`));
const rankTitle=computed(()=>t("usageStatistics.modelsOrdered",{order:t(`usageStatistics.orders.${props.page.models.order}`)}));
const currentMoneyMetric = computed<StatisticsMoneyMetric>(() => props.page.metric);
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
    <p v-if="kind==='ttft' && page.view==='COMPONENT'" class="text-xs text-muted-foreground">{{ t('operationsStatistics.componentQuality') }}</p>
    <div v-else class="grid min-w-0 gap-4 lg:grid-cols-[minmax(0,1.65fr)_minmax(0,1fr)]">
      <div class="min-w-0 rounded-lg border border-border bg-white p-3">
        <h3 class="text-xs font-medium text-muted-foreground">{{ t('homeStats.todayTrend') }}</h3>
        <div class="mt-2 h-60 min-h-60"><ECharts class="h-full w-full" :option="chartOption" /></div>
      </div>
      <div class="min-w-0 rounded-lg border border-border bg-white p-3">
        <h3 class="text-xs font-medium text-muted-foreground">{{ rankTitle }}</h3>
        <ol v-if="ranks.length" class="mt-3 space-y-3">
          <li v-for="(row, index) in ranks" :key="row.id" class="min-w-0">
            <div class="flex min-w-0 justify-between gap-3 text-xs">
              <RouterLink :to="{name:RouteName.Record,query:row.query}" class="min-w-0 break-words underline-offset-4 hover:underline focus-visible:underline">{{ page.models.offset + index + 1 }}. {{ row.label }}<span v-if="row.deleted" class="ml-1 text-muted-foreground">{{ t('homeStats.deleted') }}</span></RouterLink>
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
