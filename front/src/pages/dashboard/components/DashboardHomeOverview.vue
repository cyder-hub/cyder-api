<script setup lang="ts">
import { Loader2,RefreshCw } from "lucide-vue-next";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import OperationsStatisticsControls from "@/components/OperationsStatisticsControls.vue";
import OperationsStatisticsEvidence from "@/components/OperationsStatisticsEvidence.vue";
import OperationsModelTable from "@/components/OperationsModelTable.vue";
import { Button } from "@/components/ui/button";
import { useStatisticsQuery } from "@/composables/useStatisticsQuery";
import type { StatisticsPage } from "@/services/types/statistics";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";
import { formatAverageMs } from "@/utils/statisticsPresentation";
import { buildHomeMetrics } from "../composables/homePresentation";
import DashboardFxRates from "./DashboardFxRates.vue";
import HomeChartGroup from "./HomeChartGroup.vue";

interface MetricCard {
  key: "requests" | "tokens" | "money" | "cache";
  title: string;
  primary: string;
  details: { label: string; value: string }[];
  spark: (number | null)[];
  note?: string;
}

const { t, locale } = useI18n();
const query = useStatisticsQuery("HOME");
const data = computed(() => query.state.value.data);
const view = computed(() => data.value ? buildHomeMetrics(data.value) : null);
const integer = (value: string | number | bigint) => formatIntegerString(String(value), locale.value) ?? t("homeStats.noValidData");
const picos = (value: string, currency: string) => formatPicoAmountString(value, currency) ?? t("homeStats.noValidData");
const averageTtft = (page: StatisticsPage) => {
  const value = formatAverageMs(page.current.totals.quality.ttft.sum_ms, page.current.totals.quality.ttft.valid_samples);
  return value === null ? t("homeStats.noValidData") : `${value} ms`;
};
const tokenDetail = (known: string | null, partial: boolean) => known === null
  ? t("homeStats.noValidData")
  : `${integer(known)}${partial ? ` · ${t("homeStats.partial")}` : ""}`;
const cards = computed<MetricCard[]>(() => {
  const page = data.value;
  const values = view.value;
  if (!page || !values) return [];
  return [
    {
      key: "requests", title: t(page.view==='COMPONENT'?'operationsStatistics.involvedRequests':'homeStats.cards.requests'), primary: integer(values.todayRequests),
      details: [
        ...(page.view === "REQUEST" ? [{ label: t("homeStats.averageTtft"), value: averageTtft(page) }] : []),
        { label: t("homeStats.lifetimeRequests"), value: integer(values.lifetimeRequests) },
        { label: t("statisticsV22.owners"), value: integer(page.current.totals.owner_count) },
      ],
      spark: values.requestSpark,
    },
    {
      key: "tokens", title: t("homeStats.cards.tokens"),
      primary: values.todayKnownTotal === null ? t("homeStats.noValidData") : integer(values.todayKnownTotal),
      note: values.tokenPartial ? t("homeStats.partial") : undefined,
      details: [
        { label: t("homeStats.totalInput"), value: tokenDetail(values.todayKnownInput, values.todayInputPartial) },
        { label: t("homeStats.output"), value: tokenDetail(values.todayKnownOutput, values.todayOutputPartial) },
        { label: t("homeStats.lifetimeInput"), value: integer(values.lifetimeInput) },
        { label: t("homeStats.lifetimeOutput"), value: integer(values.lifetimeOutput) },
      ],
      spark: values.tokenSpark,
    },
    {
      key: "money", title: t("homeStats.cards.money"),
      primary: values.knownUsd === null ? t("homeStats.noValidData") : picos(values.knownUsd, "USD"),
      details: values.sourceAmounts.length
        ? values.sourceAmounts.map(({ currency, picos: amount }) => ({ label: t("homeStats.sourceAmount"), value: picos(amount, currency) }))
        : [{ label: t("homeStats.sourceAmount"), value: t("homeStats.noValidData") }],
      spark: values.moneySpark,
      note: values.moneyState !== "COMPLETE" ? t(`homeStats.states.${values.moneyState}`) : undefined,
    },
    {
      key: "cache", title: t("homeStats.cards.cache"),
      primary: values.todayCacheHit ?? t("homeStats.noValidData"),
      details: [{
        label: t("homeStats.lifetimeCache"),
        value: values.lifetimeCacheHit ?? t("homeStats.noValidData"),
      }],
      spark: values.cacheSpark,
    },
  ];
});

function sparkOption(values: (number | null)[]): EChartsOption {
  return {
    animation: false,
    color: ["#374151"],
    grid: { left: 0, right: 0, top: 3, bottom: 0 },
    xAxis: { type: "category", show: false, data: values.map((_, index) => index) },
    yAxis: { type: "value", show: false, min: 0 },
    series: [{ type: "line", showSymbol: false, connectNulls: false, data: values, lineStyle: { width: 1.5 } }],
    tooltip: { show: false },
    legend: { show: false },
  };
}

const statusText = computed(() => data.value?.current.query_complete ? t("homeStats.factQueryComplete") : "");
const groups = ["token", "request", "money", "ttft"] as const;
</script>

<template>
  <div class="min-w-0 space-y-6" data-home-statistics>
    <div class="flex justify-end"><Button variant="outline" size="sm" :disabled="query.state.value.refreshing" data-statistics-refresh @click="query.refresh()"><Loader2 v-if="query.state.value.refreshing" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button></div>
    <div v-if="!data && query.state.value.phase === 'LOADING'" class="rounded-lg border border-border p-6 text-sm text-muted-foreground" role="status">
      {{ t('homeStats.loading') }}
    </div>
    <div v-if="query.state.value.error" class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-800" role="alert">
      <span>{{ t('homeStats.loadFailed') }} · {{ query.state.value.error }}</span>
      <Button variant="outline" size="sm" :disabled="query.state.value.refreshing" @click="query.refresh()">{{ t('homeStats.retry') }}</Button>
    </div>

    <template v-if="data">
      <div class="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
        <span>{{ statusText }}</span>
        <span>{{ data.timezone }} · {{ t('homeStats.snapshotAt', { value: new Intl.DateTimeFormat(locale, { timeZone: data.timezone, timeStyle: 'medium' }).format(new Date(data.snapshot_ms)) }) }}</span>
      </div>
      <div class="grid grid-cols-1 gap-3 rounded-lg border border-border bg-white p-4 sm:grid-cols-3" data-home-resources>
        <div v-for="item in [
          { key: 'providers', label: t('homeStats.providers'), value: data.resources.providers },
          { key: 'models', label: t('homeStats.models'), value: data.resources.models },
          { key: 'users', label: t('homeStats.users'), value: data.resources.users },
          { key: 'enabled_users', label: t('homeStats.enabledUsers'), value: data.resources.enabled_users },
        ]" :key="item.key" class="min-w-0">
          <p class="text-xs text-muted-foreground">{{ item.label }}</p>
          <p class="mt-1 text-xl font-semibold tabular-nums">{{ integer(item.value) }}</p>
        </div>
      </div>
    </template>

    <DashboardFxRates />

    <template v-if="data">
      <OperationsStatisticsControls home :view="query.state.value.applied.view" :grouping="query.state.value.applied.grouping" :metric="query.state.value.applied.metric" @view="query.setView" @grouping="query.setGrouping" @metric="query.setMetric" />
      <div class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4" data-home-cards>
        <section v-for="card in cards" :key="card.key" class="min-w-0 rounded-lg border border-border bg-white p-4" :data-home-card="card.key">
          <h2 class="text-xs font-medium text-muted-foreground">{{ card.title }}</h2>
          <p class="mt-1 break-all text-xl font-semibold tabular-nums">{{ card.primary }}</p>
          <p v-if="card.note" class="mt-1 text-xs text-amber-700">{{ card.note }}</p>
          <dl class="mt-3 space-y-1 text-xs">
            <div v-for="(detail, index) in card.details" :key="index" class="flex min-w-0 justify-between gap-2">
              <dt class="text-muted-foreground">{{ detail.label }}</dt>
              <dd class="min-w-0 break-all text-right font-medium tabular-nums">{{ detail.value }}</dd>
            </div>
          </dl>
          <div class="mt-3 h-10 min-h-10" :data-home-sparkline="card.key"><ECharts class="h-full w-full" :option="sparkOption(card.spark)" /></div>
        </section>
      </div>

      <OperationsStatisticsEvidence :page="data" />
      <OperationsModelTable :page="data" :disabled="query.state.value.refreshing" @order="query.setOrder" @page="query.setModelPage" />
      <div class="space-y-6" data-home-chart-groups>
        <HomeChartGroup v-for="kind in groups" :key="kind" :kind="kind" :page="data" @metric="query.setMetric" />
      </div>
    </template>
  </div>
</template>
