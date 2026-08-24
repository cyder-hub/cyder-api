<script setup lang="ts">
import { computed, ref } from "vue";
import type { EChartsOption } from "echarts";

import ECharts from "@/components/ECharts.vue";
import SectionHeader from "@/components/SectionHeader.vue";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useAppI18n } from "@/i18n";
import type { CostAnalysisQueryResponse } from "@/services/types";
import { formatNumberValue } from "@/utils/number";
import {
  COST_ANALYSIS_USAGE_DETAILS,
  COST_ANALYSIS_USAGE_METERS,
  formatCostMicros,
} from "../composables/costViewModel";
import { costUsageLabel } from "../composables/costLabels";

const props = defineProps<{
  query: CostAnalysisQueryResponse;
}>();

const { t } = useAppI18n();
const selectedUsage = ref<string>("token.uncached_input");

const usageOptions = computed(() => [
  ...COST_ANALYSIS_USAGE_METERS.map((value) => ({ value, label: costUsageLabel(value, t) })),
  ...COST_ANALYSIS_USAGE_DETAILS.map((value) => ({ value, label: costUsageLabel(value, t) })),
]);

function chartBase(): EChartsOption {
  return {
    animation: false,
    grid: { left: 16, right: 20, top: 24, bottom: 18, containLabel: true },
    xAxis: {
      type: "category",
      boundaryGap: false,
      data: props.query.trend.map((point) => point.bucket.local_start),
      axisLabel: { color: "#6b7280", hideOverlap: true },
      axisLine: { lineStyle: { color: "#e5e7eb" } },
    },
    yAxis: {
      type: "value",
      minInterval: 1,
      axisLabel: { color: "#6b7280" },
      splitLine: { lineStyle: { color: "#f3f4f6" } },
    },
  };
}

function dataIndex(params: unknown): number {
  const first = Array.isArray(params) ? params[0] : params;
  if (!first || typeof first !== "object") return -1;
  const value = (first as { dataIndex?: unknown }).dataIndex;
  return typeof value === "number" ? value : -1;
}

function tooltip(params: unknown, valueLabel: (index: number) => string): string {
  const index = dataIndex(params);
  const point = props.query.trend[index];
  if (!point) return "";
  const bucket = point.bucket;
  const partial = bucket.partial_start || bucket.partial_end;
  return [
    `<strong>${bucket.local_start} — ${bucket.local_end}</strong>`,
    `${t("costPage.charts.timezone")}: ${props.query.scope.effective_timezone}`,
    `${t("costPage.charts.utcBoundary")}: ${new Date(bucket.bucket_start_ms).toISOString()} — ${new Date(bucket.bucket_end_ms).toISOString()}`,
    partial ? t("costPage.charts.partialBucket") : t("costPage.charts.completeBucket"),
    valueLabel(index),
  ].join("<br/>");
}

const requestOption = computed<EChartsOption>(() => ({
  ...chartBase(),
  tooltip: {
    trigger: "axis",
    formatter: (params: unknown) =>
      tooltip(params, (index) =>
        `${t("costPage.charts.requests")}: ${formatNumberValue(props.query.trend[index]?.request_count ?? 0)}`,
      ),
  },
  series: [
    {
      name: t("costPage.charts.requests"),
      type: "line",
      smooth: false,
      showSymbol: props.query.trend.length < 80,
      itemStyle: { color: "#111827" },
      lineStyle: { color: "#111827", width: 2 },
      areaStyle: { color: "rgba(17,24,39,0.06)" },
      data: props.query.trend.map((point) => point.request_count),
    },
  ],
}));

function selectedUsageValue(index: number): number | null {
  const point = props.query.trend[index];
  if (!point) return null;
  const meter = point.usage_meters.find((item) => item.meter === selectedUsage.value);
  if (meter) return meter.value.known_sum;
  return (
    point.usage_details.find((item) => item.detail === selectedUsage.value)?.value
      .known_sum ?? null
  );
}

const usageOption = computed<EChartsOption>(() => ({
  ...chartBase(),
  tooltip: {
    trigger: "axis",
    formatter: (params: unknown) =>
      tooltip(params, (index) => {
        const value = selectedUsageValue(index);
        const label = costUsageLabel(
          selectedUsage.value as (typeof COST_ANALYSIS_USAGE_METERS)[number] | (typeof COST_ANALYSIS_USAGE_DETAILS)[number],
          t,
        );
        return `${label}: ${value === null ? t("common.notAvailable") : formatNumberValue(value)}`;
      }),
  },
  series: [
    {
      name: costUsageLabel(
        selectedUsage.value as (typeof COST_ANALYSIS_USAGE_METERS)[number] | (typeof COST_ANALYSIS_USAGE_DETAILS)[number],
        t,
      ),
      type: "line",
      connectNulls: false,
      showSymbol: props.query.trend.length < 80,
      itemStyle: { color: "#4b5563" },
      lineStyle: { color: "#4b5563", width: 2 },
      data: props.query.trend.map((_, index) => selectedUsageValue(index)),
    },
  ],
}));

const costOption = computed<EChartsOption | null>(() => {
  const currency = props.query.money?.currency_code;
  if (!currency) return null;
  return {
    ...chartBase(),
    tooltip: {
      trigger: "axis",
      formatter: (params: unknown) =>
        tooltip(params, (index) => {
          const point = props.query.trend[index];
          return [
            `${t("costPage.money.complete")}: ${formatCostMicros(point?.complete_cost_micros, currency) ?? t("common.notAvailable")}`,
            `${t("costPage.money.known")}: ${formatCostMicros(point?.known_cost_micros, currency) ?? t("common.notAvailable")}`,
          ].join("<br/>");
        }),
    },
    legend: { data: [t("costPage.money.complete"), t("costPage.money.known")] },
    series: [
      {
        name: t("costPage.money.complete"),
        type: "line",
        connectNulls: false,
        showSymbol: props.query.trend.length < 80,
        itemStyle: { color: "#111827" },
        lineStyle: { color: "#111827", width: 2 },
        data: props.query.trend.map((point) => point.complete_cost_micros),
      },
      {
        name: t("costPage.money.known"),
        type: "line",
        connectNulls: false,
        showSymbol: props.query.trend.length < 80,
        itemStyle: { color: "#d97706" },
        lineStyle: { color: "#d97706", width: 2, type: "dashed" },
        data: props.query.trend.map((point) => point.known_cost_micros),
      },
    ],
  };
});
</script>

<template>
  <section v-if="query.trend.length" class="space-y-3">
    <SectionHeader :title="t('costPage.charts.title')" />
    <div class="grid grid-cols-1 gap-4 xl:grid-cols-2">
      <div class="overflow-hidden rounded-xl border border-gray-200 bg-white">
        <div class="border-b border-gray-100 px-4 py-3 text-sm font-semibold text-gray-900">{{ t("costPage.charts.requestTrend") }}</div>
        <div class="overflow-x-auto">
          <ECharts :option="requestOption" class="h-72 min-w-[42rem]" role="img" :aria-label="t('costPage.charts.requestTrend')" />
        </div>
      </div>
      <div class="overflow-hidden rounded-xl border border-gray-200 bg-white">
        <div class="flex flex-col gap-2 border-b border-gray-100 px-4 py-3 sm:flex-row sm:items-center sm:justify-between">
          <span class="text-sm font-semibold text-gray-900">{{ t("costPage.charts.usageTrend") }}</span>
          <Select v-model="selectedUsage">
            <SelectTrigger class="w-full sm:w-64" :aria-label="t('costPage.charts.usageMetric')"><SelectValue /></SelectTrigger>
            <SelectContent><SelectItem v-for="item in usageOptions" :key="item.value" :value="item.value">{{ item.label }}</SelectItem></SelectContent>
          </Select>
        </div>
        <div class="overflow-x-auto">
          <ECharts :option="usageOption" class="h-72 min-w-[42rem]" role="img" :aria-label="t('costPage.charts.usageTrend')" />
        </div>
      </div>
      <div v-if="costOption" class="overflow-hidden rounded-xl border border-gray-200 bg-white xl:col-span-2">
        <div class="border-b border-gray-100 px-4 py-3 text-sm font-semibold text-gray-900">{{ t("costPage.charts.costTrend") }}</div>
        <div class="overflow-x-auto">
          <ECharts :option="costOption" class="h-80 min-w-[42rem]" role="img" :aria-label="t('costPage.charts.costTrend')" />
        </div>
      </div>
    </div>
  </section>
</template>
