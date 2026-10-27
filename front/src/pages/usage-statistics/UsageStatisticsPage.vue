<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Popover, PopoverTrigger, PopoverContent } from "@/components/ui/popover";
import OperationsStatisticsControls from "@/components/OperationsStatisticsControls.vue";
import OperationsStatisticsEvidence from "@/components/OperationsStatisticsEvidence.vue";
import OperationsHistoryFilter from "@/components/OperationsHistoryFilter.vue";
import OperationsModelTable from "@/components/OperationsModelTable.vue";
import { OPERATIONS_FAILURE_CATEGORIES, OPERATIONS_RESPONSE_MODES, OPERATIONS_TRAFFIC_SOURCES } from "@/services/types/operationsStatistics";
import { Select, SelectTrigger, SelectValue, SelectContent, SelectGroup, SelectItem } from "@/components/ui/select";
import StatisticsRangePicker from "@/components/StatisticsRangePicker.vue";
import { useStatisticsQuery } from "@/composables/useStatisticsQuery";
import type { StatisticsFilters, StatisticsPage } from "@/services/types/statistics";
import { formatRequestCount, formatAggregatePicoAmount, formatSeconds } from "@/utils/exactAmounts";
import { tokenValueState, requestTrendSeries, moneyTrendSeries, quantityChartValue, selectedMoney } from "@/utils/statisticsPresentation";
import OperationsChartGroup from "@/components/OperationsChartGroup.vue";
import StatisticsMetricCard from "@/components/StatisticsMetricCard.vue";
import HelpHint from "@/components/HelpHint.vue";

interface MetricCard {
  key: string;
  title: string;
  primary: string | null;
  tokens?: boolean;
  details: {label:string;value:string|null;tokens?:boolean;hint?:string}[];
  series: (number | null)[];
  note?: string;
}

const { t, locale } = useI18n();
const query = useStatisticsQuery("USAGE");
const data = computed(() => query.state.value.data);
const filters = computed(() => query.state.value.applied.filters);
const historyScopeKey = computed(() => {
  const {time,filters,view,grouping,metric}=query.state.value.applied;
  return JSON.stringify({time,filters,view,grouping,metric});
});
const identities = [
  {kind:'PROVIDER',key:'provider_id'},{kind:'PHYSICAL',key:'physical_model_id'},
  {kind:'USER',key:'user_id'},{kind:'API_KEY',key:'api_key_id'},
] as const;
const advancedIdentities = [{kind:'PRIMARY',key:'primary_model_id'},{kind:'LOGICAL',key:'logical_model_id'}] as const;
const enumFilters = [
  {key:'protocol',values:['OPENAI','RESPONSES','ANTHROPIC','GEMINI']},
  {key:'operation',values:['CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS']},
  {key:'status',values:['SUCCESS','ERROR','CANCELLED']},
  {key:'response_mode',values:OPERATIONS_RESPONSE_MODES},
  {key:'source',values:OPERATIONS_TRAFFIC_SOURCES},
  {key:'failure_category',values:OPERATIONS_FAILURE_CATEGORIES},
  {key:'channel_api',values:['responses','chat_completions','images_generations','images_edits','embeddings','messages','generate_content','count_tokens','openai_chat','openai_embeddings','rerank']},
] as const;
function setFilter<K extends keyof StatisticsFilters>(key:K,value:string) {query.setFilters({[key]:value==="ALL" ? undefined : value});}
const integer = (value: string | number) => formatRequestCount(String(value), locale.value) ?? t("homeStats.noValidData");
const average = (sum: string, count: string) => {
  const value = formatSeconds(sum, count);
  return value === null ? t("homeStats.noValidData") : `${value} s`;
};
const cards = computed<MetricCard[]>(() => {
  const page = data.value;
  if (!page) return [];
  const usage = page.current.totals.usage;
  const available = page.view === 'REQUEST' || page.include_usage_details;
  const tokenTotal = tokenValueState(usage.known_token_lower_bound.known_sum, [usage.known_token_lower_bound]);
  const tokenDetail = (label: string, quantity: typeof usage.input_tokens) => {
    const state = tokenValueState(quantity.known_sum, [quantity]);
    return {label, value: available ? state.known : null, tokens: true, hint: state.partial ? t("homeStats.partial") : undefined};
  };
  const money = selectedMoney(page.current.totals, page.metric);

  return [
    { key: "requests", title: t(page.view === 'COMPONENT' ? 'operationsStatistics.involvedRequests' : 'usageStatistics.cards.requests'), primary: integer(page.current.totals.requests.total), details: [
      {label:t("homeStats.success"),value:integer(page.current.totals.requests.success)},
      {label:t("operationsStatistics.errors"),value:integer(page.current.totals.requests.error)},
      {label:t("operationsStatistics.cancelled"),value:integer(page.current.totals.requests.cancelled)},
    ], series: requestTrendSeries(page.current.trend).total },
    { key: "tokens", title: t("usageStatistics.cards.tokens"), tokens: true,
      primary: available ? tokenTotal.known : null,
      note: !available ? t("statisticsV22.usageDetailsHelp") : tokenTotal.partial ? t("homeStats.partial") : undefined,
      details: [tokenDetail(t("homeStats.totalInput"), usage.input_tokens), tokenDetail(t("homeStats.output"), usage.output_tokens), tokenDetail(t("homeStats.cacheRead"), usage.cache_read_input_tokens),
        ...(page.include_usage_details ? [tokenDetail(t("homeStats.uncachedInput"),page.current.totals.tokens.uncached_input),tokenDetail(t("homeStats.cacheWrite"),page.current.totals.tokens.cache_write_input)] : [])],
      series: page.current.trend.map(point => available ? quantityChartValue(point.totals.usage.known_token_lower_bound) : 0) },
    {key:"money",title:t(`usageStatistics.metrics.${page.metric}`),primary: formatAggregatePicoAmount(money.known_usd_picos,"USD") ?? "USD 0.000",
      details:Object.entries(money.source_picos).sort(([a],[b])=>a.localeCompare(b)).map(([currency,value])=>({label:currency,value:formatAggregatePicoAmount(value,currency)})),
      note:!money.complete ? t("homeStats.partial") : undefined,series:moneyTrendSeries(page.current.trend,page.metric)},
    ...(page.view === "REQUEST" ? [{ key: "latency", title: t("usageStatistics.cards.latency"), primary: average(page.current.totals.quality.total_duration.sum_ms, page.current.totals.quality.total_duration.valid_samples), details: [
      {label:t("homeStats.averageTtft"),value:average(page.current.totals.quality.ttft.sum_ms,page.current.totals.quality.ttft.valid_samples)},
      {label:t("homeStats.validSamples"),value:integer(page.current.totals.quality.ttft.valid_samples)},
    ],series:page.current.trend.map(point=>{const value=point.totals.quality.total_duration;return BigInt(value.valid_samples)>0n ? Number(value.sum_ms)/Number(value.valid_samples) : 0;}) }] : []),
  ];
});
function rangeLabel(page: StatisticsPage): string {
  const format = new Intl.DateTimeFormat(locale.value, { timeZone: page.timezone, dateStyle: "medium", timeStyle: "short" });
  return `${format.format(new Date(page.current.range.start_ms))} – ${format.format(new Date(page.current.range.end_ms))}`;
}
</script>

<template>
  <div class="flex min-w-0 flex-col gap-6" data-usage-statistics>

    <div class="flex flex-col gap-4 border-b border-border pb-5" data-usage-filters>
      <StatisticsRangePicker
        :applied="query.state.value.applied.time" :draft="query.state.value.customDraft"
        :timezone="query.state.value.context?.timezone ?? data?.timezone ?? 'UTC'"
        :field-errors="query.state.value.fieldErrors" :range="data?.current.range" :apply-custom="query.applyCustom"
        @preset="query.setPreset" @draft="query.setCustomDraft"
      />
      <OperationsStatisticsControls :view="query.state.value.applied.view" :grouping="query.state.value.applied.grouping" :metric="query.state.value.applied.metric" :usage-details="query.state.value.applied.includeUsageDetails" @usage-details="query.setUsageDetails" @view="query.setView" @grouping="query.setGrouping" @metric="query.setMetric" />
      <FieldGroup class="grid min-w-0 gap-3 sm:grid-cols-2 xl:grid-cols-4">
        <OperationsHistoryFilter v-for="identity in identities" :key="identity.kind" :kind="identity.kind" :selected="filters[identity.key]" :page="data" :scope-key="historyScopeKey" :disabled="query.state.value.refreshing" @select="value=>query.setFilters({[identity.key]:value})" />
      </FieldGroup>
      <Popover>
        <PopoverTrigger as-child><Button variant="outline" size="sm" data-usage-more-trigger>{{ t('usageStatistics.moreFilters') }}</Button></PopoverTrigger>
        <PopoverContent align="start" :collision-padding="12" class="w-[min(42rem,calc(100vw-2rem))] max-h-[min(70dvh,var(--reka-popover-content-available-height))] overflow-y-auto" data-usage-more-filters>
          <h2 class="mb-4 text-sm font-semibold">{{ t('usageStatistics.moreFilters') }}</h2>
          <FieldGroup class="grid gap-4 sm:grid-cols-2">
            <OperationsHistoryFilter v-for="identity in advancedIdentities" :key="identity.kind" :kind="identity.kind" :selected="filters[identity.key]" :page="data" :scope-key="historyScopeKey" :disabled="query.state.value.refreshing" @select="value=>query.setFilters({[identity.key]:value})" />
            <Field v-for="filter in enumFilters" :key="filter.key" class="min-w-0">
              <FieldLabel :for="`usage-${filter.key}`">{{ t(`operationsStatistics.filters.${filter.key}`) }}</FieldLabel>
              <Select :model-value="filters[filter.key] ?? 'ALL'" @update:model-value="setFilter(filter.key,String($event))"><SelectTrigger :id="`usage-${filter.key}`" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectGroup>
                <SelectItem value="ALL">{{ t('usageStatistics.allEntities') }}</SelectItem>
                <SelectItem v-for="value in filter.values" :key="value" :value="value">{{ t(`operationsStatistics.values.${value}`) }}</SelectItem>
              </SelectGroup></SelectContent></Select>
            </Field>
          </FieldGroup>
        </PopoverContent>
      </Popover>
    </div>

    <div v-if="!data && query.state.value.phase === 'LOADING'" class="py-6 text-sm text-muted-foreground" role="status">{{ t('usageStatistics.loading') }}</div>
    <div v-if="query.state.value.error" class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-800" role="alert">
      <span>{{ t('homeStats.loadFailed') }} · {{ query.state.value.error }}</span>
      <Button variant="outline" size="sm" :disabled="query.state.value.refreshing" @click="query.refresh()">{{ t('homeStats.retry') }}</Button>
    </div>
    <template v-if="data">
      <div class="flex items-center justify-end gap-1 text-xs text-muted-foreground">
        <span>{{ rangeLabel(data) }}</span>
        <HelpHint :label="t('statisticsTime.title')" :content="`${data.timezone}`" />
      </div>
      <div class="grid gap-4 lg:grid-cols-2" data-usage-cards>
        <StatisticsMetricCard v-for="card in cards" :key="card.key" :data-usage-card="card.key" :title="card.title" :value="card.primary" :tokens="card.tokens" :details="card.details" :series="card.series" :hint="card.note" />
      </div>
      <OperationsStatisticsEvidence :page="data" />
      <OperationsModelTable :page="data" :disabled="query.state.value.refreshing" @order="query.setOrder" @page="query.setModelPage" />
      <div class="grid min-w-0 items-start gap-6 xl:grid-cols-2" data-usage-chart-groups>
        <OperationsChartGroup v-for="kind in (['request', 'token', 'money'] as const)" :key="kind" :kind="kind" :page="data" />
      </div>
    </template>
  </div>
</template>
