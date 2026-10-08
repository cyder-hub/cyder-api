<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";

import type { StatisticsMoneyMetric, StatisticsPage } from "@/services/types/statistics";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";
import { recordDrilldownQuery } from "@/utils/operationsStatisticsPresentation";
import { RouteName } from "@/router/route-names";
import { exactMoneyTooltip,selectedMoney,modelRowIdentity, moneyTrendSeries, requestTrendSeries, tokenTrendSeries, tokenValueState } from "@/utils/statisticsPresentation";

type Kind = "request" | "token" | "money";
interface RankRow { id: string; label: string; query:Record<string,string>; deleted: boolean; partial: boolean; display: string; value: string }
interface Line { name: string; values: (number | null)[]; exact: (index: number) => string }

const props = defineProps<{ kind: Kind; page: StatisticsPage }>();
const emit = defineEmits<{ metric: [value: StatisticsMoneyMetric] }>();
const { t, locale } = useI18n();
const unavailable = () => t("homeStats.noValidData");
const integer = (value: string | number) => formatIntegerString(String(value), locale.value) ?? unavailable();
const money = (value: string) => formatPicoAmountString(value, "USD") ?? unavailable();
const tokenText = (known: string, quantities: StatisticsPage["current"]["totals"]["tokens"]["output"][]) => {
  const state = tokenValueState(known, quantities);
  return state.known === null ? unavailable()
    : `${integer(state.known)}${state.partial ? ` · ${t("homeStats.partial")}` : ""}`;
};
const sourceAmounts=computed(()=>Object.entries(selectedMoney(props.page.current.totals,props.page.metric).source_picos).sort(([a],[b])=>a.localeCompare(b)).map(([currency,amount])=>formatPicoAmountString(amount,currency) ?? unavailable()));
const summary = computed(() => {
  const page = props.page;
  if (props.kind === "request") return [
    [t("homeStats.requests"), integer(page.current.totals.requests.total)],
    [t("homeStats.success"), integer(page.current.totals.requests.success)],
    [t("homeStats.failureIncludesCancelled"), integer((page.current.totals.requests.error+page.current.totals.requests.cancelled))],
  ];
  if (props.kind === "token") return [
    [t("usageStatistics.totalTokens"), tokenText(page.current.totals.tokens.total_known_lower_bound, [page.current.totals.tokens.uncached_input, page.current.totals.tokens.cache_write_input, page.current.totals.tokens.cache_read_input, page.current.totals.tokens.output])],
    [t("homeStats.totalInput"), tokenText(page.current.totals.tokens.input_known_lower_bound, [page.current.totals.tokens.uncached_input, page.current.totals.tokens.cache_write_input, page.current.totals.tokens.cache_read_input])],
    [t("homeStats.output"), tokenText(page.current.totals.tokens.output.known_sum, [page.current.totals.tokens.output])],
    [t("homeStats.cacheRead"), tokenText(page.current.totals.tokens.cache_read_input.known_sum, [page.current.totals.tokens.cache_read_input])],
    [t("homeStats.cacheWrite"), tokenText(page.current.totals.tokens.cache_write_input.known_sum, [page.current.totals.tokens.cache_write_input])],
  ];
  return [
    [t("homeStats.knownUsd"), selectedMoney(page.current.totals,page.metric).known_usd_components === 0 && !selectedMoney(page.current.totals,page.metric).complete ? unavailable() : money(selectedMoney(page.current.totals,page.metric).known_usd_picos)],
    [t("homeStats.coverage"), selectedMoney(page.current.totals,page.metric).complete ? t("homeStats.complete") : t("homeStats.partial")],
  ];
});
const labels = computed(() => props.page.current.trend.map(({ bucket }) => `${bucket.local_start} (${bucket.utc_offset_seconds >= 0 ? "+" : ""}${bucket.utc_offset_seconds / 3600}h)`));
const lines = computed<Line[]>(() => {
  const trend = props.page.current.trend;
  if (props.kind === "request") {
    const series = requestTrendSeries(trend);
    return [
      { name: t("homeStats.requests"), values: series.total, exact: (index) => integer(trend[index]?.totals.requests.total ?? 0) },
      { name: t("homeStats.success"), values: series.success, exact: (index) => integer(trend[index]?.totals.requests.success ?? 0) },
      { name: t("homeStats.failureIncludesCancelled"), values: series.failure, exact: (index) => integer((trend[index]?.totals.requests.error ?? 0)+(trend[index]?.totals.requests.cancelled ?? 0)) },
    ];
  }
  if (props.kind === "token") {
    const series = tokenTrendSeries(trend);
    const line = (name: string, values: (number | null)[], key: "uncached_input" | "cache_read_input" | "cache_write_input" | "output"): Line => ({
      name, values, exact: (index) => trend[index] ? tokenText(trend[index].totals.tokens[key].known_sum, [trend[index].totals.tokens[key]]) : unavailable(),
    });
    return [
      line(t("homeStats.uncachedInput"), series.uncached, "uncached_input"),
      line(t("homeStats.cacheRead"), series.cacheRead, "cache_read_input"),
      line(t("homeStats.cacheWrite"), series.cacheWrite, "cache_write_input"),
      line(t("homeStats.output"), series.output, "output"),
    ];
  }
  return [{
    name: t("homeStats.knownUsd"), values: moneyTrendSeries(trend,props.page.metric),
    exact: (index) => {
      const value = trend[index] ? selectedMoney(trend[index].totals,props.page.metric) : undefined;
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
      return index < 0 || index >= props.page.current.trend.length ? ""
        : [labels.value[index], ...lines.value.map((line) => `${line.name}: ${line.exact(index)}`)].join("\n");
    },
  },
  legend: lines.value.length > 1 ? { type: "scroll", top: 0, icon: "roundRect", textStyle: { color: "#6b7280", fontSize: 11 } } : { show: false },
  grid: { left: 8, right: 12, top: lines.value.length > 1 ? 40 : 14, bottom: 28, containLabel: true },
  xAxis: { type: "category", boundaryGap: false, data: labels.value, axisLabel: { color: "#6b7280", hideOverlap: true }, axisLine: { lineStyle: { color: "#e5e7eb" } }, axisTick: { show: false } },
  yAxis: { type: "value", min: 0, axisLabel: { color: "#6b7280" }, splitLine: { lineStyle: { color: "#e5e7eb", type: "dashed" } } },
  series: lines.value.map((line) => ({ name: line.name, type: "line" as const, showSymbol: false, connectNulls: false, data: line.values, lineStyle: { width: 2 } })),
}));
const rows=computed<RankRow[]>(()=>props.page.models.items.map(row=>{
  const token=row.current.tokens;const amount=selectedMoney(row.current,props.page.metric);
  const identity={id:modelRowIdentity(row),label:row.name ?? (row.group.id ? `#${row.group.id}` : t(`usageStatistics.groupKinds.${row.group.kind}`)),query:Object.fromEntries(recordDrilldownQuery(props.page,row.group)),deleted:false};
  if(props.kind==="request") return {...identity,partial:false,display:integer(row.current.requests.total),value:String(row.current.requests.total)};
  if(props.kind==="token") {const state=tokenValueState(token.total_known_lower_bound,[token.uncached_input,token.cache_write_input,token.cache_read_input,token.output]);return {...identity,partial:state.partial,display:state.known===null ? unavailable() : integer(state.known),value:token.total_known_lower_bound};}
  return {...identity,partial:!amount.complete,display:amount.known_usd_components===0 && !amount.complete ? unavailable() : money(amount.known_usd_picos),value:amount.known_usd_picos};
}));
const rankGroups=computed(()=>[{key:"models",title:t("usageStatistics.modelsOrdered",{order:t(`usageStatistics.orders.${props.page.models.order}`)}),rows:rows.value}]);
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
              <RouterLink :to="{name:RouteName.Record,query:row.query}" class="min-w-0 break-words underline-offset-4 hover:underline focus-visible:underline">{{ page.models.offset + index + 1 }}. {{ row.label }}<span v-if="row.deleted" class="ml-1 text-muted-foreground">{{ t('homeStats.deleted') }}</span></RouterLink>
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
