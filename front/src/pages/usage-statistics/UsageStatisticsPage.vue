<script setup lang="ts">
import { Loader2,RefreshCw } from "lucide-vue-next";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel, FieldDescription } from "@/components/ui/field";
import { Popover, PopoverTrigger, PopoverContent } from "@/components/ui/popover";
import OperationsStatisticsControls from "@/components/OperationsStatisticsControls.vue";
import OperationsStatisticsEvidence from "@/components/OperationsStatisticsEvidence.vue";
import OperationsHistoryFilter from "@/components/OperationsHistoryFilter.vue";
import OperationsModelTable from "@/components/OperationsModelTable.vue";
import { OPERATIONS_FAILURE_CATEGORIES, OPERATIONS_RESPONSE_MODES, OPERATIONS_TRAFFIC_SOURCES } from "@/services/types/operationsStatistics";
import { NativeSelect, NativeSelectOption } from "@/components/ui/native-select";
import StatisticsRangePicker from "@/components/StatisticsRangePicker.vue";
import { useStatisticsQuery } from "@/composables/useStatisticsQuery";
import type { StatisticsFilters, StatisticsPage } from "@/services/types/statistics";
import { formatIntegerString } from "@/utils/exactAmounts";
import { formatAverageMs, tokenValueState } from "@/utils/statisticsPresentation";
import UsageChartGroup from "./components/UsageChartGroup.vue";

interface MetricCard {
  key: string;
  title: string;
  primary: string;
  details: string[][];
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
const integer = (value: string | number) => formatIntegerString(String(value), locale.value) ?? t("homeStats.noValidData");
const average = (sum: string, count: number) => {
  const value = formatAverageMs(sum, count);
  return value === null ? t("homeStats.noValidData") : `${value} ms`;
};
const cards = computed<MetricCard[]>(() => {
  const page = data.value;
  if (!page) return [];
  const tokenParts = [page.current.totals.tokens.uncached_input, page.current.totals.tokens.cache_write_input, page.current.totals.tokens.cache_read_input, page.current.totals.tokens.output];
  const tokenUnknown = tokenParts.some((part) => part.unknown_samples > 0);
  const tokenTotal = tokenValueState(page.current.totals.tokens.total_known_lower_bound, tokenParts);
  const tokenText = (known: string, quantities: typeof tokenParts) => {
    const state = tokenValueState(known, quantities);
    return state.known === null ? t("homeStats.noValidData")
      : `${integer(state.known)}${state.partial ? ` · ${t("homeStats.partial")}` : ""}`;
  };
  return [
    { key: "requests", title: t(page.view==='COMPONENT'?'operationsStatistics.involvedRequests':'usageStatistics.cards.requests'), primary: integer(page.current.totals.requests.total), details: [
      [t("homeStats.success"), integer(page.current.totals.requests.success)],
      [t("operationsStatistics.errors"), integer(page.current.totals.requests.error)],
      [t("operationsStatistics.cancelled"), integer(page.current.totals.requests.cancelled)],
      [t("operationsStatistics.components"), integer(page.current.totals.component_count)],
    ] },
    { key: "tokens", title: t("usageStatistics.cards.tokens"),
      primary: tokenTotal.known === null ? t("homeStats.noValidData") : integer(tokenTotal.known),
      note: tokenUnknown ? t("homeStats.partial") : undefined,
      details: [
      [t("homeStats.totalInput"), tokenText(page.current.totals.tokens.input_known_lower_bound, tokenParts.slice(0, 3))],
      [t("homeStats.output"), tokenText(page.current.totals.tokens.output.known_sum, [page.current.totals.tokens.output])],
      [t("homeStats.cacheRead"), tokenText(page.current.totals.tokens.cache_read_input.known_sum, [page.current.totals.tokens.cache_read_input])],
      [t("homeStats.cacheWrite"), tokenText(page.current.totals.tokens.cache_write_input.known_sum, [page.current.totals.tokens.cache_write_input])],
    ] },
    { key: "latency", title: t("usageStatistics.cards.latency"), primary: average(page.current.totals.quality.total_duration.sum_ms, page.current.totals.quality.total_duration.valid_samples), details: [
      [t("homeStats.averageTtft"), average(page.current.totals.quality.ttft.sum_ms, page.current.totals.quality.ttft.valid_samples)],
      [t("homeStats.validSamples"), integer(page.current.totals.quality.ttft.valid_samples)],
    ] },
  ];
});
const statusText = computed(() => data.value?.current.query_complete ? t("homeStats.factQueryComplete") : "");
function rangeLabel(page: StatisticsPage): string {
  const format = new Intl.DateTimeFormat(locale.value, { timeZone: page.timezone, dateStyle: "medium", timeStyle: "short" });
  return `${format.format(new Date(page.current.range.start_ms))} – ${format.format(new Date(page.current.range.end_ms))}`;
}
</script>

<template>
  <div class="min-w-0 space-y-6" data-usage-statistics>
    <div class="flex justify-end"><Button variant="outline" size="sm" :disabled="query.state.value.refreshing" data-statistics-refresh @click="query.refresh()"><Loader2 v-if="query.state.value.refreshing" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button></div>
    <div class="space-y-4 rounded-lg border border-border bg-white p-4" data-usage-filters>
      <StatisticsRangePicker
        :applied="query.state.value.applied.time" :draft="query.state.value.customDraft"
        :timezone="query.state.value.context?.timezone ?? data?.timezone ?? 'UTC'"
        :field-errors="query.state.value.fieldErrors"
        @preset="query.setPreset" @draft="query.setCustomDraft" @apply="query.applyCustom"
      />
      <OperationsStatisticsControls :view="query.state.value.applied.view" :grouping="query.state.value.applied.grouping" :metric="query.state.value.applied.metric" @view="query.setView" @grouping="query.setGrouping" @metric="query.setMetric" />
      <FieldGroup class="grid min-w-0 gap-3 sm:grid-cols-2 xl:grid-cols-4">
        <OperationsHistoryFilter v-for="identity in identities" :key="identity.kind" :kind="identity.kind" :selected="filters[identity.key]" :page="data" :scope-key="historyScopeKey" :disabled="query.state.value.refreshing" @select="value=>query.setFilters({[identity.key]:value})" />
      </FieldGroup>
      <FieldDescription>{{ t('operationsStatistics.historyScope') }}</FieldDescription>
      <Popover>
        <PopoverTrigger as-child><Button variant="outline" size="sm" data-usage-more-trigger>{{ t('usageStatistics.moreFilters') }}</Button></PopoverTrigger>
        <PopoverContent align="start" class="w-[min(42rem,calc(100vw-2rem))] max-h-[70vh] overflow-y-auto" data-usage-more-filters>
          <h2 class="mb-4 text-sm font-semibold">{{ t('usageStatistics.moreFilters') }}</h2>
          <FieldGroup class="grid gap-4 sm:grid-cols-2">
            <OperationsHistoryFilter v-for="identity in advancedIdentities" :key="identity.kind" :kind="identity.kind" :selected="filters[identity.key]" :page="data" :scope-key="historyScopeKey" :disabled="query.state.value.refreshing" @select="value=>query.setFilters({[identity.key]:value})" />
            <Field v-for="filter in enumFilters" :key="filter.key" class="min-w-0">
              <FieldLabel :for="`usage-${filter.key}`">{{ t(`operationsStatistics.filters.${filter.key}`) }}</FieldLabel>
              <NativeSelect :id="`usage-${filter.key}`" class="w-full" :model-value="filters[filter.key] ?? 'ALL'" @update:model-value="setFilter(filter.key,String($event))">
                <NativeSelectOption value="ALL">{{ t('usageStatistics.allEntities') }}</NativeSelectOption>
                <NativeSelectOption v-for="value in filter.values" :key="value" :value="value">{{ t(`operationsStatistics.values.${value}`) }}</NativeSelectOption>
              </NativeSelect>
            </Field>
          </FieldGroup>
        </PopoverContent>
      </Popover>
    </div>

    <div v-if="!data && query.state.value.phase === 'LOADING'" class="rounded-lg border border-border p-6 text-sm text-muted-foreground" role="status">{{ t('usageStatistics.loading') }}</div>
    <div v-if="query.state.value.error" class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-800" role="alert">
      <span>{{ t('homeStats.loadFailed') }} · {{ query.state.value.error }}</span>
      <Button variant="outline" size="sm" :disabled="query.state.value.refreshing" @click="query.refresh()">{{ t('homeStats.retry') }}</Button>
    </div>
    <template v-if="data">
      <div class="flex flex-wrap justify-between gap-2 text-xs text-muted-foreground">
        <span>{{ statusText }}<span v-if="query.state.value.refreshing"> · {{ t('usageStatistics.refreshing') }}</span></span>
        <span>{{ rangeLabel(data) }} · {{ data.timezone }} · {{ data.granularity }}</span>
      </div>
      <div class="grid gap-3 md:grid-cols-3" data-usage-cards>
        <section v-for="card in cards" :key="card.key" class="min-w-0 rounded-lg border border-border bg-white p-4" :data-usage-card="card.key">
          <h2 class="text-xs font-medium text-muted-foreground">{{ card.title }}</h2>
          <p class="mt-1 break-all text-xl font-semibold tabular-nums">{{ card.primary }}</p>
          <p v-if="card.note" class="mt-1 text-xs text-amber-700">{{ card.note }}</p>
          <dl class="mt-3 space-y-1 text-xs">
            <div v-for="([label, value], index) in card.details" :key="index" class="flex justify-between gap-2"><dt class="text-muted-foreground">{{ label }}</dt><dd class="text-right font-medium tabular-nums">{{ value }}</dd></div>
          </dl>
        </section>
      </div>
      <OperationsStatisticsEvidence :page="data" />
      <OperationsModelTable :page="data" :disabled="query.state.value.refreshing" @order="query.setOrder" @page="query.setModelPage" />
      <div class="space-y-6" data-usage-chart-groups>
        <UsageChartGroup v-for="kind in (['request', 'token', 'money'] as const)" :key="kind" :kind="kind" :page="data" @metric="query.setMetric" />
      </div>
    </template>
  </div>
</template>
