<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import HelpHint from "@/components/HelpHint.vue";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow, TableCaption } from "@/components/ui/table";
import type { AdminCurrent } from "@/services/types/adminStatistics";
import { adminTrendLines, type AdminChartLine } from "@/utils/adminStatisticsPresentation";
import { formatIntegerString, formatPicoAmountString, formatRequestCount, formatTokenCount } from "@/utils/exactAmounts";
import { statisticsTimestamp, statisticsTrendTooltip } from "@/pages/account-statistics/statisticsPresentation";

const props = defineProps<{ kind: "request" | "token" | "money"; current: AdminCurrent }>();
const { t, locale } = useI18n();
const focused = ref<number | null>(null);
const selected = ref<Record<string, boolean>>({});
const lines = computed(() => adminTrendLines(props.current.trend, props.kind));
const title = computed(() => t(`adminStatistics.trends.${props.kind}`));
const label = (line: AdminChartLine) => props.kind === "money"
  ? `${t(`adminStatistics.money.${line.metric}`)} · ${line.currency}`
  : t(`adminStatistics.${props.kind === "request" ? "requests" : "tokens"}.${line.metric}`);
const stamp = (index: number, short = false) => {
  const point = props.current.trend[index];
  return point ? statisticsTimestamp(point.bucket.start_ms, props.current.time.timezone, short) : "";
};
const offset = (index: number) => {
  const seconds = props.current.trend[index]?.bucket.utc_offset_seconds ?? 0, n = Math.abs(seconds);
  return `UTC${seconds < 0 ? "-" : "+"}${String(Math.floor(n / 3600)).padStart(2, "0")}:${String(Math.floor(n % 3600 / 60)).padStart(2, "0")}`;
};
const exact = (line: AdminChartLine, index: number) => {
  const value = line.exact[index];
  if (props.kind === "money") return value ? `${formatPicoAmountString(value.original_picos, line.currency)} · ${formatPicoAmountString(value.usd_picos, "USD")}` : t("adminStatistics.unknown");
  return value?.value === null || value?.value === undefined ? t("adminStatistics.unknown") : formatIntegerString(value.value, locale.value)!;
};
const detail = (index: number) => lines.value.filter(line => selected.value[line.key] !== false).map(line => ({ label: label(line), value: exact(line, index), color: line.color }));
const option = computed<EChartsOption>(() => ({
  animationDuration: 180,
  color: lines.value.length ? lines.value.map(line => line.color) : undefined,
  tooltip: {
    trigger: "axis",
    triggerOn: "mousemove|click|mousewheel",
    enterable: true,
    confine: true,
    backgroundColor: "#ffffff",
    borderColor: "#e5e7eb",
    borderWidth: 1,
    padding: [10, 12],
    textStyle: { color: "#111827" },
    axisPointer: {
      type: "line",
      lineStyle: { color: "#d1d5db", width: 1 },
    },
    extraCssText: "border-radius:8px;box-shadow:0 4px 12px rgba(17,24,39,0.06);max-width:min(28rem,calc(100vw - 3rem));max-height:15rem;overflow-y:auto;white-space:normal;overflow-wrap:anywhere;",
    formatter: (params: unknown) => {
      const values = (Array.isArray(params) ? params : [params]) as { dataIndex?: number }[];
      const index = values[0]?.dataIndex;
      return index === undefined ? "" : statisticsTrendTooltip(stamp(index), detail(index), offset(index));
    },
  },
  legend: {
    type: "scroll",
    top: 0,
    left: 0,
    icon: "circle",
    itemWidth: 7,
    itemHeight: 7,
    itemGap: 12,
    selected: Object.fromEntries(lines.value.map(line => [label(line), selected.value[line.key] !== false])),
    textStyle: { color: "#6b7280", fontSize: 11 },
  },
  grid: { left: 4, right: 8, top: props.kind === "money" ? 50 : 36, bottom: 6, containLabel: true },
  xAxis: {
    type: "category",
    boundaryGap: false,
    data: props.current.trend.map((_, index) => stamp(index, ["DAY", "MONTH"].includes(props.current.time.granularity))),
    axisLabel: { hideOverlap: true, color: "#9ca3af", fontSize: 11 },
    axisTick: { show: false },
    axisLine: { lineStyle: { color: "#f3f4f6" } },
  },
  yAxis: {
    type: "value",
    min: 0,
    splitNumber: 4,
    minInterval: props.kind === "money" ? 0 : 1,
    name: props.kind === "money" ? "USD" : undefined,
    nameTextStyle: { color: "#9ca3af", fontSize: 11 },
    axisLabel: {
      color: "#9ca3af",
      fontSize: 11,
      formatter: (value: number) => props.kind === "money" ? value.toFixed(3) : (props.kind === "token" ? formatTokenCount : formatRequestCount)(BigInt(Math.max(0, Math.round(value))), locale.value) ?? "",
    },
    splitLine: { lineStyle: { color: "#f3f4f6", type: "dashed" } },
  },
  series: lines.value.map(line => ({
    id: line.key,
    name: label(line),
    type: "line" as const,
    showSymbol: false,
    symbolSize: 5,
    connectNulls: false,
    data: line.values,
    lineStyle: { width: 2, type: "solid" as const },
    itemStyle: { color: line.color },
  })),
}));
function step(direction: number) {
  if (!props.current.trend.length) return;
  focused.value = Math.max(0, Math.min(props.current.trend.length - 1, (focused.value ?? 0) + direction));
}
function choose(event: unknown) {
  const index = (event as { dataIndex?: unknown })?.dataIndex;
  if (typeof index === "number" && index >= 0 && index < props.current.trend.length) focused.value = index;
}
function legendChanged(event: unknown) {
  const values=(event as {selected?:Record<string,boolean>})?.selected;
  if (values) selected.value=Object.fromEntries(lines.value.map(line=>[line.key,values[label(line)]!==false]));
}
</script>

<template>
  <section
    class="flex min-w-0 flex-col rounded-xl border border-gray-200/80 bg-white p-4"
    :data-usage-group="kind"
  >
    <div class="flex min-h-5 items-center gap-1.5">
      <h3 class="text-xs font-semibold text-gray-900">{{ title }}</h3>
      <HelpHint v-if="kind === 'money'" :label="title" :content="t('adminStatistics.moneyChartHelp')" class="size-4" />
    </div>
    <div
      class="mt-2.5 h-60 min-w-0 rounded-md focus-visible:outline focus-visible:outline-1 focus-visible:outline-ring"
      tabindex="0"
      :aria-label="t('adminStatistics.chartKeyboard', { title })"
      @focus="focused = current.trend.length ? 0 : null"
      @blur="focused = null"
      @keydown.right.prevent="step(1)"
      @keydown.left.prevent="step(-1)"
    >
      <ECharts class="size-full" :option="option" @click="choose" @legendselectchanged="legendChanged" />
    </div>
    <dl
      v-if="focused !== null"
      class="mt-3 grid min-w-0 gap-1.5 rounded-lg border border-gray-100 bg-gray-50/80 px-3 py-2 text-xs tabular-nums"
      aria-live="polite"
      data-admin-chart-focus
    >
      <dt class="font-mono text-[11px] text-gray-500">{{ stamp(focused) }} · {{ offset(focused) }}</dt>
      <dd v-for="row in detail(focused)" :key="row.label" class="flex flex-wrap justify-between gap-x-3 gap-y-1">
        <span class="flex min-w-0 items-center gap-1.5 text-gray-600">
          <span class="size-2 shrink-0 rounded-full" :style="{ backgroundColor: row.color }" aria-hidden="true" />
          {{ row.label }}
        </span>
        <span class="min-w-0 break-all font-medium text-gray-900">{{ row.value }}</span>
      </dd>
    </dl>
    <div class="sr-only" :data-admin-trend-data="kind">
      <Table><TableCaption>{{ title }}</TableCaption><TableHeader><TableRow><TableHead>{{ t('adminStatistics.bucket') }}</TableHead><TableHead v-for="line in lines" :key="line.key">{{ label(line) }}</TableHead></TableRow></TableHeader>
        <TableBody><TableRow v-for="(_, index) in current.trend" :key="index"><TableCell>{{ stamp(index) }} · {{ offset(index) }}</TableCell><TableCell v-for="line in lines" :key="line.key">{{ exact(line, index) }}</TableCell></TableRow></TableBody>
      </Table>
    </div>
  </section>
</template>
