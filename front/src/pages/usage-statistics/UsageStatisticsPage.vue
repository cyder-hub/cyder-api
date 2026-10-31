<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import { ChevronDown, ChevronUp } from "lucide-vue-next";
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
import type { AdminFilters, AdminOptionKind } from "@/services/types/adminStatistics";
import type { AdminChange } from "@/utils/adminStatisticsPresentation";
import { ADMIN_MONEY_METRICS, adminChangeText, adminMeanSeconds, adminQuantity, adminQuantileText, adminRateText, adminSummaryComparison } from "@/utils/adminStatisticsPresentation";
import { formatRatioPercent, formatRequestCount } from "@/utils/exactAmounts";
import { statisticsTimestamp } from "@/pages/account-statistics/statisticsPresentation";

const { t, locale } = useI18n(), route = useRoute(), router = useRouter();
const revision = ref(0), verification = ref(accountVerificationState());
const moreOpen = ref(false), selectedNames = ref<Record<string,string>>({});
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
const stopScope=onAccountScopeChange(()=>{stop();selectedNames.value={};controller.clear();});
const stopVerification=onAccountVerificationChange(value=>{verification.value=value;if(value.pending||value.failed)stop();else controller.resume();});
watch(()=>route.query,value=>controller.restoreUrl(value));
onMounted(()=>{document.addEventListener("visibilitychange",visibilityChanged);controller.restoreUrl(route.query,true);});
onBeforeUnmount(()=>{document.removeEventListener("visibilitychange",visibilityChanged);stopScope();stopVerification();stop();});
const count=(value:string)=>formatRequestCount(value,locale.value)!;
const delta=(value?:AdminChange)=>!value||value.kind==="UNAVAILABLE"?null:value.kind==="NEW"?t("adminStatistics.new"):adminChangeText(value);
const totalTokens=computed(()=>data.value?adminQuantity(data.value.summary.usage.total):null);
const successRate=computed(()=>{const rate=data.value?.summary.success_rate;return rate?formatRatioPercent(rate.numerator,rate.denominator):t("adminStatistics.noRequests");});
const tokenRows=computed(()=>data.value?(["input","output","uncached_input","cache_read_input","cache_write_input"] as const).map(key=>({key,...adminQuantity(data.value!.summary.usage[key])})):[]);
const cacheRatio=computed(()=>{const ratio=data.value?.summary.usage.cache_ratio;return ratio&&BigInt(ratio.valid_samples)>0n?formatRatioPercent(ratio.read_tokens,ratio.total_input_tokens):null;});
const timestamp=(value:number)=>statisticsTimestamp(value,resolved.value?.timezone??"UTC");
const comparisonHelp=computed(()=>{
  const time=resolved.value;if(!time)return t("adminStatistics.comparisonHelp");
  return [t("adminStatistics.comparisonHelp"),time.timezone,
    t("adminStatistics.currentRange")+": ["+timestamp(time.current.start_ms)+", "+timestamp(time.current.end_ms)+")",
    time.previous?t("adminStatistics.previousRange")+": ["+timestamp(time.previous.start_ms)+", "+timestamp(time.previous.end_ms)+")":t("adminStatistics.noPrevious"),
    ...(Object.values(time.adjustments).some(Boolean)?[t("adminStatistics.calendarAdjusted")]:[])].join("\n");
});
const performanceRows=computed(()=>{
  const p=data.value?.performance;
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
</script>

<template>
  <div class="app-page" data-usage-statistics><div class="app-page-shell">
    <div v-if="!visible" role="status" class="py-10 text-center text-sm text-muted-foreground">{{t('common.loading')}}</div>
    <template v-else>
      <div class="min-w-0 border-b border-border pb-5" data-usage-filters>
        <div class="flex flex-wrap items-center justify-between gap-3">
          <StatisticsRangePicker :applied="query.time" :draft="draft" :timezone="state.context.data?.timezone??'UTC'" :anchor="state.context.data?.server_time_ms??0" :range="resolved?.current" :field-errors="state.resolution.issue?.fields" :disabled="filtersDisabled" :apply-custom="controller.applyCustom" @preset="controller.business({time:{kind:'PRESET',preset:$event}})" @draft="controller.customDraft" />
          <div class="flex flex-wrap items-center gap-2"><ToggleGroup type="single" variant="outline" :model-value="query.view" :disabled="filtersDisabled" :aria-label="t('adminStatistics.view')" @update:model-value="value=>{if(value==='REQUEST'||value==='COMPONENT')controller.business({view:value});}"><ToggleGroupItem value="REQUEST">{{t('adminStatistics.views.REQUEST')}}</ToggleGroupItem><ToggleGroupItem value="COMPONENT">{{t('adminStatistics.views.COMPONENT')}}</ToggleGroupItem></ToggleGroup><HelpHint :label="t('adminStatistics.view')" :content="t('adminStatistics.viewHelp')" /></div>
        </div>
        <FieldGroup class="mt-4 grid min-w-0 gap-3 sm:grid-cols-2 xl:grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)_minmax(0,1fr)_auto]">
          <OperationsProviderModelFilter :filters="query.filters" :provider="state.options.PROVIDER" :physical="state.options.PHYSICAL" :names="selectedNames" :disabled="filtersDisabled" @select="selectProvider" @options="providerOptions" @close="closeHierarchy" @retry="controller.retry" />
          <OperationsHistoryFilter kind="LOGICAL" :selected="query.filters.logical_model_id" :selected-name="selectedNames['LOGICAL:'+query.filters.logical_model_id]" :block="state.options.LOGICAL" :disabled="filtersDisabled" @select="(id,name)=>selectIdentity('LOGICAL','logical_model_id',id,name)" @open="controller.openOptions('LOGICAL')" @search="controller.openOptions('LOGICAL',$event)" @more="controller.openOptions('LOGICAL','',true)" @close="controller.closeOptions('LOGICAL')" @retry="controller.retry('LOGICAL')" />
          <Field class="min-w-0"><FieldLabel for="usage-operation">{{t('operationsStatistics.filters.operation')}}</FieldLabel><Select :model-value="query.filters.operation??'ALL'" :disabled="filtersDisabled" @update:model-value="setEnum('operation',$event)"><SelectTrigger id="usage-operation" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem value="ALL">{{t('adminStatistics.all')}}</SelectItem><SelectItem v-for="value in operations" :key="value" :value="value">{{t('operationsStatistics.values.'+value)}}</SelectItem></SelectGroup></SelectContent></Select></Field>
          <div class="flex min-w-0 items-end justify-end gap-2 sm:col-span-2 xl:col-span-1">
            <Popover v-model:open="moreOpen"><PopoverTrigger as-child><Button variant="outline" size="sm" :disabled="filtersDisabled" data-usage-more-trigger>{{t('usageStatistics.moreFilters')}}</Button></PopoverTrigger>
              <PopoverContent align="end" :collision-padding="12" class="w-[min(42rem,calc(100vw-2rem))] max-h-[min(75dvh,var(--reka-popover-content-available-height))] overflow-y-auto" data-usage-more-filters>
                <FieldGroup class="grid min-w-0 gap-4 sm:grid-cols-2">
                  <OperationsHistoryFilter v-for="identity in identities" :key="identity.kind" :kind="identity.kind" :selected="query.filters[identity.key]" :selected-name="selectedNames[identity.kind+':'+query.filters[identity.key]]" :block="state.options[identity.kind]" @select="(id,name)=>selectIdentity(identity.kind,identity.key,id,name)" @open="controller.openOptions(identity.kind)" @search="controller.openOptions(identity.kind,$event)" @more="controller.openOptions(identity.kind,'',true)" @close="controller.closeOptions(identity.kind)" @retry="controller.retry(identity.kind)" />
                  <Field v-for="filter in enumFilters" :key="filter.key" class="min-w-0"><FieldLabel :for="'usage-'+filter.key">{{t('operationsStatistics.filters.'+filter.key)}}</FieldLabel><Select :model-value="query.filters[filter.key]??'ALL'" @update:model-value="setEnum(filter.key,$event)"><SelectTrigger :id="'usage-'+filter.key" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem value="ALL">{{t('adminStatistics.all')}}</SelectItem><SelectItem v-for="value in filter.values" :key="value" :value="value">{{t('operationsStatistics.values.'+value)}}</SelectItem></SelectGroup></SelectContent></Select></Field>
                </FieldGroup>
              </PopoverContent>
            </Popover>
            <Button variant="ghost" size="sm" :disabled="!hasFilters" data-usage-reset @click="resetFilters">{{t('adminStatistics.reset')}}</Button>
          </div>
        </FieldGroup>
      </div>
      <AdminReadNotice v-if="state.context.status==='failure'" :issue="state.context.issue" @retry="controller.retry('context')" />
      <AdminReadNotice v-if="state.resolution.status==='failure'" :issue="state.resolution.issue" @retry="controller.retry('resolution')" />
      <section class="min-w-0 border-b border-border pb-5" data-usage-summary>
        <div class="flex items-center gap-1.5"><h2 class="text-base font-semibold">{{t('adminStatistics.summary')}}</h2><HelpHint :label="t('adminStatistics.comparison')" :content="comparisonHelp" /></div>
        <AdminReadNotice v-if="state.current.status==='failure'" :issue="state.current.issue" @retry="controller.retry('current')" />
        <AdminReadNotice v-if="state.previous.status==='failure'" :issue="state.previous.issue" @retry="controller.retry('previous')" />
        <div v-if="!data&&state.current.status!=='failure'&&state.resolution.status!=='failure'&&state.context.status!=='failure'" class="mt-4 grid grid-cols-2 gap-4 sm:grid-cols-4"><Skeleton v-for="index in 4" :key="index" class="h-8 w-24" /></div>
        <template v-if="data">
          <dl class="mt-4 grid min-w-0 grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-3" :class="query.view==='REQUEST'?'xl:grid-cols-6':'xl:grid-cols-5'">
            <div class="min-w-0" data-usage-summary-value="requests"><dt class="text-xs text-muted-foreground">{{t('adminStatistics.requests.total')}}</dt><dd class="mt-1 text-lg font-semibold tabular-nums">{{count(data.summary.requests.total)}}</dd><dd v-if="delta(changes?.requests)" class="mt-1 text-xs text-muted-foreground">{{delta(changes?.requests)}}</dd></div>
            <div v-if="query.view==='REQUEST'" class="min-w-0" data-usage-summary-value="success"><dt class="text-xs text-muted-foreground">{{t('adminStatistics.successRate')}}</dt><dd class="mt-1 text-lg font-semibold tabular-nums">{{successRate}}</dd><dd v-if="delta(changes?.success)" class="mt-1 text-xs text-muted-foreground">{{delta(changes?.success)}}</dd></div>
            <div class="min-w-0" data-usage-summary-value="tokens"><dt class="flex items-center gap-1 text-xs text-muted-foreground">{{t('adminStatistics.tokens.total')}}<HelpHint v-if="totalTokens?.partial" :label="t('adminStatistics.knownQuantity')" :content="t('adminStatistics.knownQuantity')" /></dt><dd class="mt-1 text-lg font-semibold tabular-nums"><TokenAmount v-if="totalTokens?.value!=null" :value="totalTokens.value" /><span v-else>{{t('adminStatistics.unknown')}}</span></dd><dd v-if="delta(changes?.tokens)" class="mt-1 text-xs text-muted-foreground">{{delta(changes?.tokens)}}</dd></div>
            <div v-for="metric in ADMIN_MONEY_METRICS" :key="metric" class="min-w-0" :data-usage-money="metric"><dt class="text-xs text-muted-foreground">{{t('adminStatistics.money.'+metric)}}</dt><dd class="mt-1 text-lg font-semibold"><AdminMoneyAmounts :amounts="data.summary.money[metric]" /></dd><dd v-if="delta(changes?.money[metric].change)" class="mt-1 text-xs text-muted-foreground">{{delta(changes?.money[metric].change)}}</dd></div>
          </dl>
          <dl class="mt-5 grid min-w-0 grid-cols-2 gap-x-5 gap-y-4 sm:grid-cols-3 xl:grid-cols-6" data-usage-token-details>
            <div v-for="row in tokenRows" :key="row.key" class="min-w-0"><dt class="flex items-center gap-1 text-xs text-muted-foreground">{{t('adminStatistics.tokens.'+row.key)}}<HelpHint v-if="row.partial" :label="t('adminStatistics.knownQuantity')" :content="t('adminStatistics.knownQuantity')" /></dt><dd class="mt-1 tabular-nums"><TokenAmount v-if="row.value!==null" :value="row.value" /><span v-else>{{t('adminStatistics.unknown')}}</span></dd></div>
            <div class="min-w-0"><dt class="flex items-center gap-1 text-xs text-muted-foreground">{{t('adminStatistics.cacheRatio')}}<HelpHint :label="t('adminStatistics.cacheRatio')" :content="t('adminStatistics.cacheHelp')" /></dt><dd class="mt-1 tabular-nums">{{cacheRatio??t('adminStatistics.noSamples')}}</dd></div>
          </dl>
        </template>
      </section>
      <section v-if="data&&query.view==='REQUEST'" class="min-w-0 border-b border-border pb-5" data-usage-performance>
        <div class="flex flex-wrap items-center justify-between gap-2"><div class="flex items-center gap-1.5"><h2 class="text-base font-semibold">{{t('adminStatistics.performance.title')}}</h2><HelpHint :label="t('adminStatistics.performance.title')" :content="t('adminStatistics.performance.help')" /></div><Button variant="ghost" size="sm" :aria-expanded="expanded" aria-controls="usage-analysis" @click="controller.expand(!expanded)">{{t(expanded?'adminStatistics.performance.collapse':'adminStatistics.performance.expand')}}<ChevronUp v-if="expanded" aria-hidden="true" /><ChevronDown v-else aria-hidden="true" /></Button></div>
        <dl class="mt-3 grid min-w-0 grid-cols-2 gap-4 lg:grid-cols-4"><div v-for="row in performanceRows" :key="row.key" class="min-w-0" :data-usage-performance-value="row.key"><dt class="text-xs text-muted-foreground">{{t('adminStatistics.performance.'+row.key)}}</dt><dd class="mt-1 text-sm font-semibold tabular-nums">{{row.text??t('adminStatistics.noSamples')}}</dd></div></dl>
        <div v-if="expanded" id="usage-analysis" class="mt-5 min-w-0" data-usage-analysis>
          <AdminReadNotice v-if="state.analysis.status==='failure'" :issue="state.analysis.issue" @retry="controller.retry('analysis')" />
          <div v-if="['idle','loading','interrupted'].includes(state.analysis.status)" class="grid grid-cols-2 gap-4 sm:grid-cols-3"><Skeleton v-for="index in 3" :key="index" class="h-10 w-full" /></div>
          <dl class="grid min-w-0 gap-4 sm:grid-cols-3"><div v-for="row in analysisRows" :key="row.key" class="min-w-0"><dt class="flex items-center gap-1 text-sm font-medium">{{t('adminStatistics.performance.'+row.key)}}<HelpHint v-if="row.unstable" :label="t('adminStatistics.performance.unstable')" :content="t('adminStatistics.performance.unstable')" /></dt><dd class="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-xs tabular-nums"><span v-if="row.key==='first_response'">{{t('adminStatistics.performance.mean')}} {{row.mean??t('adminStatistics.noSamples')}}</span><span>P95 {{row.p95??t('adminStatistics.noSamples')}}</span><span>P99 {{row.p99??t('adminStatistics.noSamples')}}</span></dd></div></dl>
        </div>
      </section>
      <div v-if="data" class="grid min-w-0 items-start gap-6 xl:grid-cols-2" data-usage-chart-groups><OperationsChartGroup v-for="kind in (['request','token','money'] as const)" :key="kind" :kind="kind" :current="data" :class="kind==='request'&&'xl:col-span-2'" /></div>
      <OperationsModelTable v-if="resolved" :block="state.models" :query="query" :view="query.view" :disabled="filtersDisabled" @change="controller.table" @retry="controller.retry('models')" />
    </template>
  </div></div>
</template>
