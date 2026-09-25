<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect, NativeSelectOption } from "@/components/ui/native-select";
import ProviderModelFilter from "@/components/ProviderModelFilter.vue";
import StatisticsRangePicker from "@/components/StatisticsRangePicker.vue";
import { useStatisticsQuery } from "@/composables/useStatisticsQuery";
import { getStatisticsContext } from "@/services/statistics";
import type { StatisticsEntityKind, StatisticsEntityOption, StatisticsFilters, StatisticsPage } from "@/services/types/statistics";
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
const kinds: StatisticsEntityKind[] = ["PROVIDER", "MODEL", "API_KEY"];
const options = reactive<Record<StatisticsEntityKind, StatisticsEntityOption[]>>({ PROVIDER: [], MODEL: [], API_KEY: [] });
const nextOffsets = reactive<Record<StatisticsEntityKind, number | null>>({ PROVIDER: null, MODEL: null, API_KEY: null });
const searches = reactive<Record<StatisticsEntityKind, string>>({ PROVIDER: "", MODEL: "", API_KEY: "" });
const optionErrors = reactive<Record<StatisticsEntityKind, string>>({ PROVIDER: "", MODEL: "", API_KEY: "" });
const optionLoading = reactive<Record<StatisticsEntityKind, boolean>>({ PROVIDER: false, MODEL: false, API_KEY: false });
const optionRequests = new Map<StatisticsEntityKind, AbortController>();
const showMore = ref(false);
let mounted = true;

async function fetchOptions(kind: StatisticsEntityKind, reset: boolean) {
  optionRequests.get(kind)?.abort();
  const controller = new AbortController();
  optionRequests.set(kind, controller);
  optionLoading[kind] = true;
  optionErrors[kind] = "";
  try {
    const result = await getStatisticsContext({
      entity_kind: kind, search: searches[kind], offset: reset ? 0 : nextOffsets[kind] ?? 0, limit: 100,
    }, controller.signal);
    if (!mounted || controller.signal.aborted || optionRequests.get(kind) !== controller) return;
    options[kind] = reset ? result.options.items : [...options[kind], ...result.options.items];
    nextOffsets[kind] = result.options.next_offset;
  } catch (error) {
    if (!controller.signal.aborted) optionErrors[kind] = error instanceof Error ? error.message : t("usageStatistics.optionsFailed");
  } finally {
    if (optionRequests.get(kind) === controller) {
      optionRequests.delete(kind);
      optionLoading[kind] = false;
    }
  }
}

onMounted(() => { for (const kind of kinds) void fetchOptions(kind, true); });
onUnmounted(() => { mounted = false; for (const controller of optionRequests.values()) controller.abort(); });

function withSelected(kind: StatisticsEntityKind, selected: number | null | undefined): StatisticsEntityOption[] {
  const list = options[kind];
  return selected && !list.some((option) => option.id === selected)
    ? [{ id: selected, name: `#${selected}`, deleted: false }, ...list] : list;
}
const providerOptions = computed(() => withSelected("PROVIDER", filters.value.provider_id)
  .map((option) => ({ value: String(option.id), label: option.name, deleted: option.deleted })));
const modelOptions = computed(() => withSelected("MODEL", filters.value.model_id)
  .map((option) => ({ value: String(option.id), label: option.name, providerId: option.provider_id == null ? undefined : String(option.provider_id), deleted: option.deleted })));
const keyOptions = computed(() => withSelected("API_KEY", filters.value.api_key_id));
function setEntity(value: { provider_id: string; model_id: string }) {
  query.setFilters({ provider_id: value.provider_id ? Number(value.provider_id) : undefined, model_id: value.model_id ? Number(value.model_id) : undefined });
}
function setFilter<K extends keyof StatisticsFilters>(key: K, value: string) {
  const numeric = key === "api_key_id";
  query.setFilters({ [key]: value === "ALL" ? undefined : numeric ? Number(value) : value });
}
const integer = (value: string | number) => formatIntegerString(String(value), locale.value) ?? t("homeStats.noValidData");
const average = (sum: string, count: number) => {
  const value = formatAverageMs(sum, count);
  return value === null ? t("homeStats.noValidData") : `${value} ms`;
};
const cards = computed<MetricCard[]>(() => {
  const page = data.value;
  if (!page) return [];
  const tokenParts = [page.token.uncached_input, page.token.cache_write_input, page.token.cache_read_input, page.token.output];
  const tokenUnknown = tokenParts.some((part) => part.unknown_samples > 0);
  const tokenTotal = tokenValueState(page.token.total_known_lower_bound, tokenParts);
  const tokenText = (known: string, quantities: typeof tokenParts) => {
    const state = tokenValueState(known, quantities);
    return state.known === null ? t("homeStats.noValidData")
      : `${integer(state.known)}${state.partial ? ` · ${t("homeStats.partial")}` : ""}`;
  };
  return [
    { key: "requests", title: t("usageStatistics.cards.requests"), primary: integer(page.request.total_count), details: [
      [t("homeStats.success"), integer(page.request.success_count)],
      [t("homeStats.failureIncludesCancelled"), integer(page.request.failure_count)],
    ] },
    { key: "tokens", title: t("usageStatistics.cards.tokens"),
      primary: tokenTotal.known === null ? t("homeStats.noValidData") : integer(tokenTotal.known),
      note: tokenUnknown ? t("homeStats.partial") : undefined,
      details: [
      [t("homeStats.totalInput"), tokenText(page.token.input_known_lower_bound, tokenParts.slice(0, 3))],
      [t("homeStats.output"), tokenText(page.token.output.known_sum, [page.token.output])],
      [t("homeStats.cacheRead"), tokenText(page.token.cache_read_input.known_sum, [page.token.cache_read_input])],
      [t("homeStats.cacheWrite"), tokenText(page.token.cache_write_input.known_sum, [page.token.cache_write_input])],
    ] },
    { key: "latency", title: t("usageStatistics.cards.latency"), primary: average(page.request.duration_ms.sum, page.request.duration_ms.count), details: [
      [t("homeStats.averageTtft"), average(page.request.ttft_ms.sum, page.request.ttft_ms.count)],
      [t("homeStats.validSamples"), integer(page.request.ttft_ms.count)],
    ] },
  ];
});
const statusText = computed(() => {
  const page = data.value;
  if (!page) return "";
  const updated = page.projection.data_updated_at == null ? t("homeStats.noDataTime")
    : new Intl.DateTimeFormat(locale.value, { timeZone: page.timezone, dateStyle: "medium", timeStyle: "medium" }).format(new Date(page.projection.data_updated_at));
  return `${t(`homeStats.states.${page.projection.mode}`)} · ${t("homeStats.dataUpdated", { value: updated })}`;
});
function rangeLabel(page: StatisticsPage): string {
  const format = new Intl.DateTimeFormat(locale.value, { timeZone: page.timezone, dateStyle: "medium", timeStyle: "short" });
  return `${format.format(new Date(page.range.start_ms))} – ${format.format(new Date(page.range.end_ms))}`;
}
</script>

<template>
  <div class="min-w-0 space-y-6" data-usage-statistics>
    <div class="space-y-4 rounded-lg border border-border bg-white p-4" data-usage-filters>
      <StatisticsRangePicker
        :applied="query.state.value.applied.time" :draft="query.state.value.customDraft"
        :timezone="query.state.value.context?.timezone ?? data?.timezone ?? 'UTC'"
        :field-errors="query.state.value.fieldErrors"
        @preset="query.setPreset" @draft="query.setCustomDraft" @apply="query.applyCustom"
      />
      <div class="grid min-w-0 gap-3 sm:grid-cols-2 xl:grid-cols-3">
        <div class="min-w-0 space-y-1">
          <ProviderModelFilter
            :provider-id="String(filters.provider_id ?? '')" :model-id="String(filters.model_id ?? '')"
            :providers="providerOptions" :models="modelOptions"
            :filter-label="t('usageStatistics.providerModel')" :all-models-label="t('usageStatistics.allEntities')"
            :deleted-label="t('homeStats.deleted')" @select="setEntity"
          />
          <div class="flex gap-1">
            <Input v-model="searches.PROVIDER" class="min-w-0" :placeholder="t('usageStatistics.searchProviders')" :aria-label="t('usageStatistics.searchProviders')" @keydown.enter="fetchOptions('PROVIDER', true)" />
            <Button variant="outline" size="sm" @click="fetchOptions('PROVIDER', true)">{{ t('usageStatistics.search') }}</Button>
          </div>
          <div class="flex gap-1">
            <Input v-model="searches.MODEL" class="min-w-0" :placeholder="t('usageStatistics.searchModels')" :aria-label="t('usageStatistics.searchModels')" @keydown.enter="fetchOptions('MODEL', true)" />
            <Button variant="outline" size="sm" @click="fetchOptions('MODEL', true)">{{ t('usageStatistics.search') }}</Button>
          </div>
          <p v-if="optionErrors.MODEL || optionErrors.PROVIDER" role="alert" class="text-xs text-red-700">{{ optionErrors.MODEL || optionErrors.PROVIDER }}</p>
          <div class="flex gap-2">
            <Button v-if="nextOffsets.PROVIDER !== null" variant="ghost" size="sm" :disabled="optionLoading.PROVIDER" @click="fetchOptions('PROVIDER', false)">{{ t('usageStatistics.moreProviders') }}</Button>
            <Button v-if="nextOffsets.MODEL !== null" variant="ghost" size="sm" :disabled="optionLoading.MODEL" @click="fetchOptions('MODEL', false)">{{ t('usageStatistics.moreModels') }}</Button>
          </div>
        </div>
        <div class="min-w-0 space-y-1">
          <label class="block text-xs font-medium text-muted-foreground" for="usage-api-key">{{ t('usageStatistics.apiKey') }}</label>
          <NativeSelect id="usage-api-key" class="w-full" :model-value="String(filters.api_key_id ?? 'ALL')" @update:model-value="setFilter('api_key_id', String($event))">
            <NativeSelectOption value="ALL">{{ t('usageStatistics.allEntities') }}</NativeSelectOption>
            <NativeSelectOption v-for="option in keyOptions" :key="option.id" :value="String(option.id)">{{ option.name }}{{ option.deleted ? ` ${t('homeStats.deleted')}` : '' }}</NativeSelectOption>
          </NativeSelect>
          <div class="flex gap-1">
            <Input v-model="searches.API_KEY" class="min-w-0" :placeholder="t('usageStatistics.searchApiKeys')" :aria-label="t('usageStatistics.searchApiKeys')" @keydown.enter="fetchOptions('API_KEY', true)" />
            <Button variant="outline" size="sm" @click="fetchOptions('API_KEY', true)">{{ t('usageStatistics.search') }}</Button>
          </div>
          <p v-if="optionErrors.API_KEY" role="alert" class="text-xs text-red-700">{{ optionErrors.API_KEY }}</p>
          <Button v-if="nextOffsets.API_KEY !== null" variant="ghost" size="sm" :disabled="optionLoading.API_KEY" @click="fetchOptions('API_KEY', false)">{{ t('usageStatistics.moreApiKeys') }}</Button>
        </div>
      </div>
      <Button variant="ghost" size="sm" :aria-expanded="showMore" aria-controls="usage-more-filters" @click="showMore = !showMore">{{ t('usageStatistics.moreFilters') }}</Button>
      <div v-if="showMore" id="usage-more-filters" class="grid gap-3 border-t border-border pt-3 sm:grid-cols-2 xl:grid-cols-4" data-usage-more-filters>
        <label v-for="filter in ([
          { key: 'protocol', values: ['OPENAI', 'RESPONSES', 'ANTHROPIC', 'GEMINI'] },
          { key: 'operation', values: ['CONVERSATION', 'IMAGE_GENERATION', 'IMAGE_EDIT', 'EMBEDDING', 'RERANK', 'COUNT_TOKENS'] },
          { key: 'wallet', values: ['DEBIT', 'NO_DEBIT'] },
          { key: 'cost', values: ['INCLUDED', 'EXCLUDED', 'UNCLASSIFIED'] },
        ] as const)" :key="filter.key" class="min-w-0 space-y-1">
          <span class="text-xs font-medium text-muted-foreground">{{ t(`usageStatistics.filters.${filter.key}`) }}</span>
          <NativeSelect class="w-full" :model-value="filters[filter.key] ?? 'ALL'" @update:model-value="setFilter(filter.key, String($event))">
            <NativeSelectOption value="ALL">{{ t('usageStatistics.allEntities') }}</NativeSelectOption>
            <NativeSelectOption v-for="value in filter.values" :key="value" :value="value">{{ t(`usageStatistics.values.${value}`) }}</NativeSelectOption>
          </NativeSelect>
        </label>
      </div>
    </div>

    <div v-if="!data && query.state.value.phase === 'LOADING'" class="rounded-lg border border-border p-6 text-sm text-muted-foreground" role="status">{{ t('usageStatistics.loading') }}</div>
    <div v-if="query.state.value.error" class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-red-200 bg-red-50 px-4 py-3 text-sm text-red-800" role="alert">
      <span>{{ t('homeStats.loadFailed') }} · {{ query.state.value.error }}</span>
      <Button variant="outline" size="sm" @click="query.refresh(true)">{{ t('homeStats.retry') }}</Button>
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
      <div class="space-y-6" data-usage-chart-groups>
        <UsageChartGroup v-for="kind in (['request', 'token', 'money'] as const)" :key="kind" :kind="kind" :page="data" @metric="query.setMetric" />
      </div>
    </template>
  </div>
</template>
