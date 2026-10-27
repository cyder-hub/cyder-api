<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import OperationsStatisticsControls from "@/components/OperationsStatisticsControls.vue";
import OperationsStatisticsEvidence from "@/components/OperationsStatisticsEvidence.vue";
import OperationsModelTable from "@/components/OperationsModelTable.vue";
import { Button } from "@/components/ui/button";
import { useStatisticsQuery } from "@/composables/useStatisticsQuery";
import type { StatisticsPage } from "@/services/types/statistics";
import { formatRequestCount, formatAggregatePicoAmount } from "@/utils/exactAmounts";
import { formatSeconds } from "@/utils/exactAmounts";
import { buildHomeMetrics } from "../composables/homePresentation";
import DashboardFxRates from "./DashboardFxRates.vue";
import OperationsChartGroup from "@/components/OperationsChartGroup.vue";
import StatisticsMetricCard from "@/components/StatisticsMetricCard.vue";
import HelpHint from "@/components/HelpHint.vue";

interface MetricCard {
  key: "requests" | "tokens" | "money" | "cache";
  title: string;
  primary: string | null;
  tokens?: boolean;
  details: { label: string; value: string | null; tokens?: boolean; hint?: string }[];
  spark: (number | null)[];
  note?: string;
}

const { t, locale } = useI18n();
const query = useStatisticsQuery("HOME");
const data = computed(() => query.state.value.data);
const view = computed(() => data.value ? buildHomeMetrics(data.value) : null);
const integer = (value: string | number | bigint) => formatRequestCount(String(value), locale.value) ?? "0";
const picos = (value: string, currency: string) => formatAggregatePicoAmount(value, currency) ?? `${currency} 0.000`;
const averageTtft = (page: StatisticsPage) => {
  const value = formatSeconds(page.current.totals.quality.ttft.sum_ms, page.current.totals.quality.ttft.valid_samples);
  return value === null ? "/" : `${value} s`;
};
const tokenHint = (partial: boolean) => partial ? t("homeStats.partial") : undefined;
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
      primary: values.todayKnownTotal, tokens: true,
      note: values.tokenPartial ? t("homeStats.partial") : undefined,
      details: [
        { label: t("homeStats.totalInput"), value: values.todayKnownInput, tokens: true, hint: tokenHint(values.todayInputPartial) },
        { label: t("homeStats.output"), value: values.todayKnownOutput, tokens: true, hint: tokenHint(values.todayOutputPartial) },
        { label: t("homeStats.lifetimeInput"), value: values.lifetimeInput, tokens: true },
        { label: t("homeStats.lifetimeOutput"), value: values.lifetimeOutput, tokens: true },
      ],
      spark: values.tokenSpark,
    },
    {
      key: "money", title: t("homeStats.cards.money"),
      primary: picos(values.knownUsd ?? "0", "USD"),
      details: values.sourceAmounts.length
        ? values.sourceAmounts.map(({ currency, picos: amount }) => ({ label: t("homeStats.sourceAmount"), value: picos(amount, currency) }))
        : [{ label: t("homeStats.sourceAmount"), value: picos("0", "USD") }],
      spark: values.moneySpark,
      note: values.moneyState !== "COMPLETE" ? t(`homeStats.states.${values.moneyState}`) : undefined,
    },
    {
      key: "cache", title: t("homeStats.cards.cache"),
      primary: values.todayCacheHit ?? "/",
      details: [{
        label: t("homeStats.lifetimeCache"),
        value: values.lifetimeCacheHit ?? "/",
      }],
      spark: values.cacheSpark,
    },
  ];
});

const groups = ["token", "request", "money", "ttft"] as const;
</script>

<template>
  <div class="flex min-w-0 flex-col gap-6" data-home-statistics>

    <div v-if="!data && query.state.value.phase === 'LOADING'" class="py-6 text-sm text-muted-foreground" role="status">
      {{ t('homeStats.loading') }}
    </div>
    <div v-if="query.state.value.error" class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-800" role="alert">
      <span>{{ t('homeStats.loadFailed') }} · {{ query.state.value.error }}</span>
      <Button variant="outline" size="sm" :disabled="query.state.value.refreshing" @click="query.refresh()">{{ t('homeStats.retry') }}</Button>
    </div>

    <template v-if="data">
      <section class="border-b border-border pb-5" data-home-resources>
        <div class="mb-4 flex items-center gap-1.5">
          <h2 class="text-sm font-semibold">{{ t('homeStats.basicInfo') }}</h2>
          <HelpHint :label="t('homeStats.basicInfo')" :content="`${data.timezone} · ${t('homeStats.snapshotAt', { value: new Intl.DateTimeFormat(locale, { timeZone: data.timezone, timeStyle: 'medium' }).format(new Date(data.snapshot_ms)) })}`" />
        </div>
        <dl class="grid grid-cols-2 gap-x-6 gap-y-5 sm:grid-cols-3 xl:grid-cols-7">
          <div v-for="item in [
            { key: 'providers', label: t('homeStats.providers'), value: data.resources.providers },
            { key: 'models', label: t('homeStats.models'), value: data.resources.models },
            { key: 'logical_models', label: t('homeStats.logicalModels'), value: data.resources.logical_models },
            { key: 'rate_cards', label: t('homeStats.rateCards'), value: data.resources.rate_cards },
            { key: 'users', label: t('homeStats.users'), value: data.resources.users },
            { key: 'user_groups', label: t('homeStats.userGroups'), value: data.resources.user_groups },
          ]" :key="item.key" class="min-w-0">
            <dt class="text-xs text-muted-foreground">{{ item.label }}</dt>
            <dd class="mt-1 text-xl font-semibold tabular-nums">
              {{ integer(item.value) }}
              <span v-if="item.key === 'users'" class="text-sm font-normal text-muted-foreground">({{ integer(data.resources.enabled_users) }})<HelpHint :label="t('homeStats.enabledUsers')" :content="t('homeStats.enabledUsers')" class="ml-1 size-4 align-middle" /></span>
            </dd>
          </div>
          <DashboardFxRates />
        </dl>
      </section>
    </template>

    <template v-if="data">
      <OperationsStatisticsControls home :view="query.state.value.applied.view" :grouping="query.state.value.applied.grouping" :metric="query.state.value.applied.metric" @view="query.setView" @grouping="query.setGrouping" @metric="query.setMetric" />
      <div class="grid grid-cols-2 gap-4 xl:grid-cols-4" data-home-cards>
        <StatisticsMetricCard v-for="card in cards" :key="card.key" :data-home-card="card.key" :title="card.title" :value="card.primary" :tokens="card.tokens" :details="card.details" :series="card.spark" :hint="card.note" empty-text="/" />
      </div>

      <OperationsStatisticsEvidence :page="data" />
      <OperationsModelTable home :page="data" :disabled="query.state.value.refreshing" @order="query.setOrder" @page="query.setModelPage" />
      <div class="grid min-w-0 items-start gap-6 xl:grid-cols-2" data-home-chart-groups>
        <OperationsChartGroup home v-for="kind in groups" :key="kind" :kind="kind" :page="data" @metric="query.setMetric" />
      </div>
    </template>
  </div>
</template>
