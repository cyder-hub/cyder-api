<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import { RotateCcw, SlidersHorizontal } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Popover, PopoverTrigger, PopoverContent } from "@/components/ui/popover";
import { Select, SelectTrigger, SelectValue, SelectContent, SelectGroup, SelectItem } from "@/components/ui/select";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { Skeleton } from "@/components/ui/skeleton";
import HelpHint from "@/components/HelpHint.vue";
import TokenAmount from "@/components/TokenAmount.vue";
import AdminReadNotice from "@/components/AdminReadNotice.vue";
import AdminMoneyAmounts from "@/components/AdminMoneyAmounts.vue";
import OperationsHistoryFilter from "@/components/OperationsHistoryFilter.vue";
import OperationsProviderModelFilter from "@/components/OperationsProviderModelFilter.vue";
import OperationsModelTable from "@/components/OperationsModelTable.vue";
import OperationsChartGroup from "@/components/OperationsChartGroup.vue";
import StatisticsRangePicker from "@/components/StatisticsRangePicker.vue";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getStatisticsContext, resolveStatisticsRange, getStatisticsCurrent, getStatisticsPrevious, getStatisticsModels, getStatisticsAnalysis, getOperationsStatisticsOptions } from "@/services/statistics";
import { beginPageMeasurement } from "@/services/performance";
import { ADMIN_OPTION_KINDS, createAdminStatisticsState } from "@/composables/adminStatisticsBlocks";
import { OPERATIONS_FAILURE_CATEGORIES, OPERATIONS_RESPONSE_MODES, OPERATIONS_TRAFFIC_SOURCES } from "@/services/types/operationsStatistics";
import type { AdminCurrent, AdminFilters, AdminOptionKind, AdminView } from "@/services/types/adminStatistics";
import type { AdminChange } from "@/utils/adminStatisticsPresentation";
import { ADMIN_MONEY_METRICS, adminChangeText, adminMeanSeconds, adminQuantity, adminQuantileText, adminRateText, adminSummaryComparison } from "@/utils/adminStatisticsPresentation";
import { formatRatioPercent, formatRequestCount } from "@/utils/exactAmounts";
import { statisticsTimestamp } from "@/pages/account-statistics/statisticsPresentation";

const { t, locale } = useI18n(), route = useRoute(), router = useRouter();
const revision = ref(0), verification = ref(accountVerificationState());
const moreOpen = ref(false), selectedNames = ref<Record<string,string>>({});
const retainedData = shallowRef<AdminCurrent | null>(null);
const retainedView = ref<AdminView | null>(null);
const blocked = () => document.visibilityState !== "visible" || verification.value.pending || verification.value.failed;
const urlSignature = (value:Record<string,unknown>) => JSON.stringify(Object.entries(value).sort(([a],[b])=>a.localeCompare(b)));
const controller = createAdminStatisticsState({
  context:getStatisticsContext, resolve:resolveStatisticsRange, current:getStatisticsCurrent, previous:getStatisticsPrevious,
  models:getStatisticsModels, analysis:getStatisticsAnalysis, options:getOperationsStatisticsOptions,
  generation:currentAccountGeneration, blocked, beginMeasurement:()=>beginPageMeasurement("MANAGEMENT_STATISTICS"),
  writeUrl(query,mode) { if(urlSignature(route.query)!==urlSignature(query)) void router[mode]({query}); },
},()=>{revision.value++;});
const state = computed(()=>{revision.value;return {...controller.state,
  models:{...controller.state.models},
  options:Object.fromEntries(ADMIN_OPTION_KINDS.map(kind=>[kind,{...controller.state.options[kind]}])) as typeof controller.state.options,
};});
const query = computed(()=>{revision.value;return controller.query();});
const draft = computed(()=>{revision.value;return controller.draft();});
const expanded = computed(()=>{revision.value;return controller.expanded();});
const visible = computed(()=>!verification.value.pending&&!verification.value.failed);
const data = computed(()=>visible.value?state.value.current.data:null);
watch(
  () => [visible.value, state.value.current.status, state.value.current.data, query.value.view] as const,
  ([isVisible, status, value, view]) => {
    if (!isVisible || status === "failure") {
      retainedData.value = null;
      retainedView.value = null;
    } else if (value) {
      retainedData.value = value;
      retainedView.value = view;
    } else if (retainedView.value !== view) {
      retainedData.value = null;
      retainedView.value = null;
    }
  },
  { immediate: true },
);
const displayData = computed(() => data.value ?? (retainedView.value === query.value.view ? retainedData.value : null));
const currentLoading = computed(() =>
  !data.value &&
  state.value.current.status !== "failure" &&
  state.value.resolution.status !== "failure" &&
  state.value.context.status !== "failure",
);
const reloading = computed(() => currentLoading.value && Boolean(displayData.value));
const resolved = computed(()=>visible.value?state.value.resolution.data:null);
const changes = computed(()=>data.value&&state.value.previous.data?adminSummaryComparison(data.value.summary,state.value.previous.data.summary):null);
const filtersDisabled = computed(()=>state.value.context.status!=="success");
const hasFilters = computed(()=>Object.values(query.value.filters).some(value=>value!=null));
const identities = [{kind:"USER",key:"user_id"},{kind:"KEY",key:"api_key_id"},{kind:"PRIMARY",key:"primary_model_id"}] as const;
const operations = ["CONVERSATION","IMAGE_GENERATION","IMAGE_EDIT","EMBEDDING","RERANK","COUNT_TOKENS"] as const;
const enumFilters = [
  {key:"protocol",values:["OPENAI","RESPONSES","ANTHROPIC","GEMINI"]},
  {key:"status",values:["SUCCESS","ERROR","CANCELLED"]},
  {key:"response_mode",values:OPERATIONS_RESPONSE_MODES},
  {key:"source",values:OPERATIONS_TRAFFIC_SOURCES},
  {key:"failure_category",values:OPERATIONS_FAILURE_CATEGORIES},
  {key:"channel_api",values:["responses","chat_completions","images_generations","images_edits","embeddings","messages","generate_content","count_tokens","openai_chat","openai_embeddings","rerank"]},
] as const;
const moreFilterKeys = [
  "user_id",
  "api_key_id",
  "primary_model_id",
  "protocol",
  "status",
  "response_mode",
  "source",
  "failure_category",
  "channel_api",
] as const;
const moreFilterCount = computed(() =>
  moreFilterKeys.filter((key) => query.value.filters[key] != null).length,
);
function setFilters(patch:AdminFilters) { controller.business({filters:{...query.value.filters,...patch}}); }
function setEnum(key:keyof AdminFilters,value:unknown) { setFilters({[key]:value==="ALL"?undefined:String(value)}); }
function selectIdentity(kind:AdminOptionKind,key:keyof AdminFilters,id?:string,name?:string|null) {
  if(id&&name) selectedNames.value={...selectedNames.value,[kind+":"+id]:name};
  setFilters({[key]:id});
}
function selectProvider(filters:Pick<AdminFilters,"provider_id"|"physical_model_id">,names:Record<string,string>) {
  selectedNames.value={...selectedNames.value,...names}; setFilters(filters);
}
function providerOptions(kind:"PROVIDER"|"PHYSICAL",search:string,more:boolean,providerId?:string|null) {
  controller.openOptions(kind,search,more,{physical_model_id:undefined,...(kind==="PHYSICAL"?{provider_id:providerId??undefined}:{})});
}
function closeHierarchy() { controller.closeOptions("PROVIDER");controller.closeOptions("PHYSICAL"); }
function closeOptions() { moreOpen.value=false;ADMIN_OPTION_KINDS.forEach(controller.closeOptions); }
function resetFilters() { closeOptions();selectedNames.value={};controller.business({filters:{}}); }
function stop() { closeOptions();controller.pause(); }
function visibilityChanged() { if(document.visibilityState!=="visible") stop();else controller.resume(); }
const stopScope=onAccountScopeChange(()=>{stop();selectedNames.value={};retainedData.value=null;retainedView.value=null;controller.clear();});
const stopVerification=onAccountVerificationChange(value=>{verification.value=value;if(value.pending||value.failed)stop();else controller.resume();});
watch(()=>route.query,value=>controller.restoreUrl(value));
onMounted(()=>{document.addEventListener("visibilitychange",visibilityChanged);controller.restoreUrl(route.query,true);});
onBeforeUnmount(()=>{document.removeEventListener("visibilitychange",visibilityChanged);stopScope();stopVerification();stop();});
const count=(value:string)=>formatRequestCount(value,locale.value)!;
const delta=(value?:AdminChange)=>!value||value.kind==="UNAVAILABLE"?null:value.kind==="NEW"?t("adminStatistics.new"):adminChangeText(value);
const totalTokens=computed(()=>displayData.value?adminQuantity(displayData.value.summary.usage.total):null);
const successRate=computed(()=>{const rate=displayData.value?.summary.success_rate;return rate?formatRatioPercent(rate.numerator,rate.denominator):t("adminStatistics.noRequests");});
const tokenRows=computed(()=>displayData.value?(["input","output","uncached_input","cache_read_input","cache_write_input"] as const).map(key=>({key,...adminQuantity(displayData.value!.summary.usage[key])})):[]);
const cacheRatio=computed(()=>{const ratio=displayData.value?.summary.usage.cache_ratio;return ratio&&BigInt(ratio.valid_samples)>0n?formatRatioPercent(ratio.read_tokens,ratio.total_input_tokens):null;});
const timestamp=(value:number)=>statisticsTimestamp(value,resolved.value?.timezone??"UTC");
const comparisonHelp=computed(()=>{
  const time=resolved.value;if(!time)return t("adminStatistics.comparisonHelp");
  return [t("adminStatistics.comparisonHelp"),time.timezone,
    t("adminStatistics.currentRange")+": ["+timestamp(time.current.start_ms)+", "+timestamp(time.current.end_ms)+")",
    time.previous?t("adminStatistics.previousRange")+": ["+timestamp(time.previous.start_ms)+", "+timestamp(time.previous.end_ms)+")":t("adminStatistics.noPrevious"),
    ...(Object.values(time.adjustments).some(Boolean)?[t("adminStatistics.calendarAdjusted")]:[])].join("\n");
});
const performanceRows=computed(()=>{
  const p=displayData.value?.performance;
  return p?[
    {key:"duration",text:adminMeanSeconds(p.total_duration_mean_ms)},
    {key:"ttft",text:adminMeanSeconds(p.ttft_mean_ms)},
    {key:"generation",text:adminRateText(p.generation_output_rate)},
    {key:"endToEnd",text:adminRateText(p.end_to_end_output_rate)},
  ]:[];
});
const analysisRows=computed(()=>{
  const p=state.value.analysis.data?.quality;
  return p?(["total_duration","first_response","ttft"] as const).map(key=>({key,
    mean:adminMeanSeconds(p[key].mean_ms),p95:adminQuantileText(p[key].p95),p99:adminQuantileText(p[key].p99),
    unstable:Boolean(p[key].p95?.unstable||p[key].p99?.unstable),
  })):[];
});
const analysisByKey = computed(() =>
  Object.fromEntries(analysisRows.value.map((row) => [row.key, row])) as Partial<
    Record<"total_duration" | "first_response" | "ttft", (typeof analysisRows.value)[number]>
  >,
);
const analysisLoading = computed(() =>
  ["idle", "loading", "interrupted"].includes(state.value.analysis.status),
);
let activeAnalysisPopovers = 0;
function openAnalysisPopover() {
  activeAnalysisPopovers++;
  if (!expanded.value) controller.expand(true);
}
function closeAnalysisPopover() {
  activeAnalysisPopovers = Math.max(0, activeAnalysisPopovers - 1);
  if (activeAnalysisPopovers === 0 && expanded.value) controller.expand(false);
}
function performanceQuantileKeys(key: string): Array<"total_duration" | "ttft" | "first_response"> {
  if (key === "duration") return ["total_duration"];
  if (key === "ttft") return ["ttft", "first_response"];
  return [];
}
</script>

<template>
  <div class="app-page" data-usage-statistics>
    <div class="app-page-shell flex flex-col gap-6">
      <div v-if="!visible" role="status" class="py-10 text-center text-sm text-gray-500">
        {{ t('common.loading') }}
      </div>

      <template v-else>
        <!-- Compact Filter & Scope Bar -->
        <div class="flex min-w-0 flex-col gap-3 border-b border-gray-100 pb-5" data-usage-filters>
          <div class="flex flex-wrap items-center justify-between gap-2.5">
            <StatisticsRangePicker
              :applied="query.time"
              :draft="draft"
              :timezone="state.context.data?.timezone ?? 'UTC'"
              :anchor="state.context.data?.server_time_ms ?? 0"
              :range="resolved?.current"
              :field-errors="state.resolution.issue?.fields"
              :disabled="filtersDisabled"
              :apply-custom="controller.applyCustom"
              @preset="controller.business({ time: { kind: 'PRESET', preset: $event } })"
              @draft="controller.customDraft"
            />
            <div class="flex flex-wrap items-center gap-1.5">
              <ToggleGroup
                type="single"
                variant="outline"
                size="sm"
                :model-value="query.view"
                :disabled="filtersDisabled"
                :aria-label="t('adminStatistics.view')"
                @update:model-value="value => { if (value === 'REQUEST' || value === 'COMPONENT') controller.business({ view: value }); }"
              >
                <ToggleGroupItem value="REQUEST" class="h-8 text-xs">{{ t('adminStatistics.views.REQUEST') }}</ToggleGroupItem>
                <ToggleGroupItem value="COMPONENT" class="h-8 text-xs">{{ t('adminStatistics.views.COMPONENT') }}</ToggleGroupItem>
              </ToggleGroup>
              <HelpHint :label="t('adminStatistics.view')" :content="t('adminStatistics.viewHelp')" class="size-5" />
            </div>
          </div>

          <div class="grid min-w-0 grid-cols-1 gap-2 sm:grid-cols-2 xl:grid-cols-[minmax(0,1.25fr)_minmax(0,1fr)_minmax(0,0.9fr)_auto]">
            <OperationsProviderModelFilter
              compact
              :filters="query.filters"
              :provider="state.options.PROVIDER"
              :physical="state.options.PHYSICAL"
              :names="selectedNames"
              :disabled="filtersDisabled"
              @select="selectProvider"
              @options="providerOptions"
              @close="closeHierarchy"
              @retry="controller.retry"
            />

            <OperationsHistoryFilter
              compact
              kind="LOGICAL"
              :selected="query.filters.logical_model_id"
              :selected-name="selectedNames['LOGICAL:' + query.filters.logical_model_id]"
              :block="state.options.LOGICAL"
              :disabled="filtersDisabled"
              @select="(id, name) => selectIdentity('LOGICAL', 'logical_model_id', id, name)"
              @open="controller.openOptions('LOGICAL')"
              @search="controller.openOptions('LOGICAL', $event)"
              @more="controller.openOptions('LOGICAL', '', true)"
              @close="controller.closeOptions('LOGICAL')"
              @retry="controller.retry('LOGICAL')"
            />

            <div class="min-w-0">
              <Select
                :model-value="query.filters.operation ?? 'ALL'"
                :disabled="filtersDisabled"
                @update:model-value="setEnum('operation', $event)"
              >
                <SelectTrigger
                  id="usage-operation"
                  class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full rounded-lg border-gray-200 px-3 text-xs shadow-none transition-colors hover:bg-gray-50"
                  :class="query.filters.operation ? 'border-gray-300 bg-gray-50/80 font-medium text-gray-900' : 'bg-white text-gray-700'"
                  :aria-label="t('operationsStatistics.filters.operation')"
                >
                  <span class="flex min-w-0 items-center gap-1.5">
                    <span class="shrink-0 text-xs font-normal text-gray-400">{{ t('operationsStatistics.filters.operation') }}</span>
                    <SelectValue />
                  </span>
                </SelectTrigger>
                <SelectContent class="rounded-lg border-gray-200/90 bg-white p-1 shadow-sm">
                  <SelectGroup>
                    <SelectItem value="ALL" class="rounded-md text-xs sm:text-sm">{{ t('adminStatistics.all') }}</SelectItem>
                    <SelectItem
                      v-for="value in operations"
                      :key="value"
                      :value="value"
                      class="rounded-md text-xs sm:text-sm"
                    >{{ t('operationsStatistics.values.' + value) }}</SelectItem>
                  </SelectGroup>
                </SelectContent>
              </Select>
            </div>

            <div class="flex min-w-0 items-center justify-end gap-1.5 sm:col-span-2 xl:col-span-1">
              <Popover v-model:open="moreOpen">
                <PopoverTrigger as-child>
                  <Button
                    variant="outline"
                    size="sm"
                    class="h-9 min-h-0 sm:h-9 sm:min-h-0 gap-1.5 rounded-lg border-gray-200 px-3 text-xs font-medium shadow-none transition-colors hover:bg-gray-50"
                    :class="moreFilterCount > 0 ? 'border-gray-300 bg-gray-50/90 text-gray-900' : 'bg-white text-gray-700'"
                    :disabled="filtersDisabled"
                    data-usage-more-trigger
                  >
                    <SlidersHorizontal class="size-3.5 text-gray-500" aria-hidden="true" />
                    <span>{{ t('usageStatistics.moreFilters') }}</span>
                    <span
                      v-if="moreFilterCount > 0"
                      class="inline-flex size-4 items-center justify-center rounded-full bg-gray-900 text-[10px] font-semibold text-white tabular-nums"
                    >{{ moreFilterCount }}</span>
                  </Button>
                </PopoverTrigger>
                <PopoverContent
                  align="end"
                  :collision-padding="12"
                  class="w-[min(42rem,calc(100vw-2rem))] max-h-[min(75dvh,var(--reka-popover-content-available-height))] overflow-y-auto rounded-xl border-gray-200/90 bg-white p-0 shadow-md"
                  data-usage-more-filters
                >
                  <div class="border-b border-gray-100 bg-gray-50/60 px-4 py-2.5 text-xs font-semibold text-gray-900">
                    {{ t('usageStatistics.moreFilters') }}
                  </div>
                  <FieldGroup class="grid min-w-0 gap-3.5 p-4 sm:grid-cols-2">
                    <OperationsHistoryFilter
                      v-for="identity in identities"
                      :key="identity.kind"
                      :kind="identity.kind"
                      :selected="query.filters[identity.key]"
                      :selected-name="selectedNames[identity.kind + ':' + query.filters[identity.key]]"
                      :block="state.options[identity.kind]"
                      @select="(id, name) => selectIdentity(identity.kind, identity.key, id, name)"
                      @open="controller.openOptions(identity.kind)"
                      @search="controller.openOptions(identity.kind, $event)"
                      @more="controller.openOptions(identity.kind, '', true)"
                      @close="controller.closeOptions(identity.kind)"
                      @retry="controller.retry(identity.kind)"
                    />
                    <Field v-for="filter in enumFilters" :key="filter.key" class="min-w-0 gap-1.5">
                      <FieldLabel :for="'usage-' + filter.key" class="text-xs font-medium text-gray-700">
                        {{ t('operationsStatistics.filters.' + filter.key) }}
                      </FieldLabel>
                      <Select :model-value="query.filters[filter.key] ?? 'ALL'" @update:model-value="setEnum(filter.key, $event)">
                        <SelectTrigger :id="'usage-' + filter.key" class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full rounded-lg border-gray-200 bg-white text-xs shadow-none">
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent class="rounded-lg border-gray-200/90 bg-white p-1 shadow-sm">
                          <SelectGroup>
                            <SelectItem value="ALL" class="rounded-md text-xs">{{ t('adminStatistics.all') }}</SelectItem>
                            <SelectItem
                              v-for="value in filter.values"
                              :key="value"
                              :value="value"
                              class="rounded-md text-xs"
                            >{{ t('operationsStatistics.values.' + value) }}</SelectItem>
                          </SelectGroup>
                        </SelectContent>
                      </Select>
                    </Field>
                  </FieldGroup>
                </PopoverContent>
              </Popover>

              <Button
                variant="ghost"
                size="sm"
                class="h-9 min-h-0 sm:h-9 sm:min-h-0 gap-1 px-2.5 text-xs text-gray-500 hover:bg-gray-100/80 hover:text-gray-900"
                :disabled="!hasFilters"
                data-usage-reset
                @click="resetFilters"
              >
                <RotateCcw class="size-3.5" aria-hidden="true" />
                <span>{{ t('adminStatistics.reset') }}</span>
              </Button>
            </div>
          </div>
        </div>

        <AdminReadNotice v-if="state.context.status === 'failure'" :issue="state.context.issue" @retry="controller.retry('context')" />
        <AdminReadNotice v-if="state.resolution.status === 'failure'" :issue="state.resolution.issue" @retry="controller.retry('resolution')" />

        <!-- Unified Summary KPIs + Token Breakdown Band -->
        <section class="min-w-0 border-b border-gray-100 pb-6" data-usage-summary>
          <div class="flex items-center gap-1.5">
            <h2 class="text-sm font-semibold tracking-tight text-gray-900">{{ t('adminStatistics.summary') }}</h2>
            <HelpHint :label="t('adminStatistics.comparison')" :content="comparisonHelp" class="size-4" />
          </div>

          <AdminReadNotice v-if="state.current.status === 'failure'" :issue="state.current.issue" class="mt-3" @retry="controller.retry('current')" />
          <AdminReadNotice v-if="state.previous.status === 'failure'" :issue="state.previous.issue" class="mt-3" @retry="controller.retry('previous')" />

          <!-- Zero-Jump Initial Skeleton -->
          <div v-if="currentLoading && !displayData" class="mt-4 space-y-5">
            <div
              class="grid min-w-0 grid-cols-2 gap-x-6 gap-y-5 sm:grid-cols-3"
              :class="query.view === 'REQUEST' ? 'xl:grid-cols-6' : 'xl:grid-cols-5'"
            >
              <div v-for="index in (query.view === 'REQUEST' ? 6 : 5)" :key="index" class="space-y-2">
                <Skeleton class="h-3.5 w-16" />
                <Skeleton class="h-7 w-24" />
                <Skeleton class="h-4 w-12" />
              </div>
            </div>
            <div class="rounded-lg border border-gray-100 bg-gray-50/70 px-4 py-3 sm:px-5">
              <div class="grid grid-cols-2 gap-x-5 gap-y-2.5 sm:grid-cols-3 lg:grid-cols-6">
                <div v-for="index in 6" :key="index" class="space-y-1.5">
                  <Skeleton class="h-3 w-16" />
                  <Skeleton class="h-4 w-14" />
                </div>
              </div>
            </div>
          </div>

          <div
            v-else-if="displayData"
            class="mt-4 transition-opacity duration-150"
            :class="reloading && 'opacity-60'"
          >
            <dl
              class="grid min-w-0 grid-cols-2 gap-x-6 gap-y-5 sm:grid-cols-3 xl:gap-x-0 xl:divide-x xl:divide-gray-100"
              :class="query.view === 'REQUEST' ? 'xl:grid-cols-6' : 'xl:grid-cols-5'"
            >
              <div class="min-w-0 xl:pr-5" data-usage-summary-value="requests">
                <dt class="text-xs font-medium text-gray-500">{{ t('adminStatistics.requests.total') }}</dt>
                <dd class="mt-1.5 flex min-h-8 items-center text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
                  {{ count(displayData.summary.requests.total) }}
                </dd>
                <dd v-if="delta(changes?.requests)" class="mt-1.5">
                  <span class="inline-flex items-center rounded bg-gray-100 px-1.5 py-0.5 text-[11px] font-medium text-gray-700 tabular-nums">
                    {{ delta(changes?.requests) }}
                  </span>
                </dd>
              </div>

              <div v-if="query.view === 'REQUEST'" class="min-w-0 xl:px-5" data-usage-summary-value="success">
                <dt class="text-xs font-medium text-gray-500">{{ t('adminStatistics.successRate') }}</dt>
                <dd class="mt-1.5 flex min-h-8 items-center text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
                  {{ successRate }}
                </dd>
                <dd v-if="delta(changes?.success)" class="mt-1.5">
                  <span class="inline-flex items-center rounded bg-gray-100 px-1.5 py-0.5 text-[11px] font-medium text-gray-700 tabular-nums">
                    {{ delta(changes?.success) }}
                  </span>
                </dd>
              </div>

              <div class="min-w-0 xl:px-5" data-usage-summary-value="tokens">
                <dt class="flex items-center gap-1 text-xs font-medium text-gray-500">
                  <span>{{ t('adminStatistics.tokens.total') }}</span>
                  <HelpHint v-if="totalTokens?.partial" :label="t('adminStatistics.knownQuantity')" :content="t('adminStatistics.knownQuantity')" class="size-4" />
                </dt>
                <dd class="mt-1.5 flex min-h-8 items-center text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
                  <TokenAmount v-if="totalTokens?.value != null" :value="totalTokens.value" />
                  <span v-else>{{ t('adminStatistics.unknown') }}</span>
                </dd>
                <dd v-if="delta(changes?.tokens)" class="mt-1.5">
                  <span class="inline-flex items-center rounded bg-gray-100 px-1.5 py-0.5 text-[11px] font-medium text-gray-700 tabular-nums">
                    {{ delta(changes?.tokens) }}
                  </span>
                </dd>
              </div>

              <div
                v-for="(metric, idx) in ADMIN_MONEY_METRICS"
                :key="metric"
                class="min-w-0"
                :class="idx === ADMIN_MONEY_METRICS.length - 1 ? 'xl:pl-5' : 'xl:px-5'"
                :data-usage-money="metric"
              >
                <dt class="text-xs font-medium text-gray-500">{{ t('adminStatistics.money.' + metric) }}</dt>
                <dd class="mt-1.5 flex min-h-8 items-center text-lg leading-7 font-semibold tracking-tight text-gray-900">
                  <AdminMoneyAmounts :amounts="displayData.summary.money[metric]" />
                </dd>
                <dd v-if="delta(changes?.money[metric].change)" class="mt-1.5">
                  <span class="inline-flex items-center rounded bg-gray-100 px-1.5 py-0.5 text-[11px] font-medium text-gray-700 tabular-nums">
                    {{ delta(changes?.money[metric].change) }}
                  </span>
                </dd>
              </div>
            </dl>

            <dl
              class="mt-5 grid min-w-0 grid-cols-2 gap-x-5 gap-y-3 rounded-lg border border-gray-100 bg-gray-50/70 px-4 py-3 sm:grid-cols-3 sm:px-5 lg:grid-cols-6"
              data-usage-token-details
            >
              <div v-for="row in tokenRows" :key="row.key" class="min-w-0">
                <dt class="flex items-center gap-1 text-[11px] leading-4 text-gray-500">
                  <span>{{ t('adminStatistics.tokens.' + row.key) }}</span>
                  <HelpHint v-if="row.partial" :label="t('adminStatistics.knownQuantity')" :content="t('adminStatistics.knownQuantity')" class="size-4" />
                </dt>
                <dd class="mt-0.5 text-xs leading-5 font-semibold text-gray-900 tabular-nums">
                  <TokenAmount v-if="row.value !== null" :value="row.value" />
                  <span v-else>{{ t('adminStatistics.unknown') }}</span>
                </dd>
              </div>
              <div class="min-w-0">
                <dt class="flex items-center gap-1 text-[11px] leading-4 text-gray-500">
                  <span>{{ t('adminStatistics.cacheRatio') }}</span>
                  <HelpHint :label="t('adminStatistics.cacheRatio')" :content="t('adminStatistics.cacheHelp')" class="size-4" />
                </dt>
                <dd class="mt-0.5 text-xs leading-5 font-semibold text-gray-900 tabular-nums">
                  {{ cacheRatio ?? t('adminStatistics.noSamples') }}
                </dd>
              </div>
            </dl>
          </div>
        </section>

        <!-- Compact Performance Card (Averages + Hover P95/P99) -->
        <section
          v-if="displayData && query.view === 'REQUEST'"
          class="min-w-0 overflow-hidden rounded-xl border border-gray-200/80 bg-white transition-opacity duration-150"
          :class="reloading && 'opacity-60'"
          data-usage-performance
        >
          <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 bg-gray-50/50 px-4 py-2.5">
            <div class="flex items-center gap-1.5">
              <h2 class="text-xs font-semibold text-gray-900">{{ t('adminStatistics.performance.title') }}</h2>
              <HelpHint :label="t('adminStatistics.performance.title')" :content="t('adminStatistics.performance.help')" class="size-4" />
            </div>
          </div>

          <dl class="grid min-w-0 grid-cols-2 gap-px bg-gray-100 lg:grid-cols-4">
            <div
              v-for="row in performanceRows"
              :key="row.key"
              class="min-w-0 bg-white px-4 py-3"
              :data-usage-performance-value="row.key"
            >
              <dt class="flex items-center gap-1.5 text-[11px] font-medium text-gray-500">
                <span>{{ t('adminStatistics.performance.' + row.key) }}</span>
                <span
                  v-if="performanceQuantileKeys(row.key).length"
                  class="rounded bg-gray-100 px-1 py-0.5 font-mono text-[10px] leading-none font-normal text-gray-500"
                >P95/P99</span>
              </dt>
              <dd class="mt-1 text-sm font-semibold text-gray-900 tabular-nums">
                <HelpHint
                  v-if="performanceQuantileKeys(row.key).length"
                  text
                  align="start"
                  :label="`${t('adminStatistics.performance.' + row.key)} · P95 / P99`"
                  class="h-auto w-auto p-0 text-sm font-semibold text-gray-900 underline decoration-gray-300 decoration-dashed underline-offset-[5px] hover:bg-transparent hover:decoration-gray-500"
                  content-class="w-64 space-y-2.5 text-xs"
                  @open="openAnalysisPopover"
                  @close="closeAnalysisPopover"
                >
                  <template #icon>
                    <span>{{ row.text ?? t('adminStatistics.noSamples') }}</span>
                  </template>
                  <div class="space-y-2.5" data-usage-analysis>
                    <AdminReadNotice
                      v-if="state.analysis.status === 'failure'"
                      :issue="state.analysis.issue"
                      class="my-0"
                      @retry="controller.retry('analysis')"
                    />
                    <div v-else-if="analysisLoading" class="space-y-2 py-0.5">
                      <Skeleton class="h-3.5 w-24" />
                      <Skeleton class="h-4 w-full" />
                      <Skeleton class="h-4 w-5/6" />
                    </div>
                    <template v-else>
                      <div
                        v-for="(metricKey, metricIdx) in performanceQuantileKeys(row.key)"
                        :key="metricKey"
                        :class="metricIdx > 0 && 'border-t border-gray-100 pt-2.5'"
                      >
                        <div class="flex items-center gap-1 text-[11px] font-semibold text-gray-900">
                          <span>{{ t('adminStatistics.performance.' + metricKey) }}</span>
                          <span
                            v-if="analysisByKey[metricKey]?.unstable"
                            class="rounded bg-amber-50 px-1 py-0.5 text-[10px] font-medium text-amber-700"
                          >!</span>
                        </div>
                        <dl class="mt-1.5 space-y-1 text-xs tabular-nums">
                          <div v-if="metricKey === 'first_response'" class="flex items-center justify-between gap-3">
                            <dt class="text-gray-500">{{ t('adminStatistics.performance.mean') }}</dt>
                            <dd class="font-medium text-gray-900">{{ analysisByKey[metricKey]?.mean ?? t('adminStatistics.noSamples') }}</dd>
                          </div>
                          <div class="flex items-center justify-between gap-3">
                            <dt class="text-gray-500">P95</dt>
                            <dd class="font-semibold text-gray-900">{{ analysisByKey[metricKey]?.p95 ?? t('adminStatistics.noSamples') }}</dd>
                          </div>
                          <div class="flex items-center justify-between gap-3">
                            <dt class="text-gray-500">P99</dt>
                            <dd class="font-semibold text-gray-900">{{ analysisByKey[metricKey]?.p99 ?? t('adminStatistics.noSamples') }}</dd>
                          </div>
                        </dl>
                        <p v-if="analysisByKey[metricKey]?.unstable" class="mt-1.5 text-[11px] leading-snug text-amber-700">
                          {{ t('adminStatistics.performance.unstable') }}
                        </p>
                      </div>
                    </template>
                  </div>
                </HelpHint>
                <span v-else>{{ row.text ?? t('adminStatistics.noSamples') }}</span>
              </dd>
            </div>
          </dl>
        </section>

        <!-- Three-Chart Trend Section -->
        <div
          v-if="displayData"
          class="grid min-w-0 items-start gap-4 transition-opacity duration-150 xl:grid-cols-2"
          :class="reloading && 'opacity-60'"
          data-usage-chart-groups
        >
          <OperationsChartGroup
            v-for="kind in (['request', 'token', 'money'] as const)"
            :key="kind"
            :kind="kind"
            :current="displayData"
            :class="kind === 'request' && 'xl:col-span-2'"
          />
        </div>

        <!-- Grouped Model Table -->
        <OperationsModelTable
          v-if="resolved"
          :block="state.models"
          :query="query"
          :view="query.view"
          :disabled="filtersDisabled"
          @change="controller.table"
          @retry="controller.retry('models')"
        />
      </template>
    </div>
  </div>
</template>
