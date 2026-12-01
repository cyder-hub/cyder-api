<template>
  <div class="app-page flex min-h-0 flex-1 flex-col overflow-hidden">
    <div class="app-page-shell app-page-shell--fill overflow-hidden" data-record-scroll-root>
      <div class="app-section app-section--fill gap-3 overflow-hidden">
        <Button v-if="statisticsBacklink" as-child variant="outline" class="self-start" data-statistics-backlink><RouterLink :to="{name:RouteName.UsageStatistics,query:statisticsBacklink}">{{ t('operationsStatistics.backToStatistics') }}</RouterLink></Button>
        <RecordFilters
          :filters="draftFilters"
          :applied-filters="store.filters"
          :advanced-open="advancedFiltersOpen"
          :provider-options="filterOptions.providers"
          :model-options="filterOptions.models"
          :logical-model-options="filterOptions.logicalModels"
          :credential-options="filterOptions.credentials"
          @update-filter="updateDraftFilter"
          @select-filter="applyDiscreteFilters"
          @toggle-advanced="advancedFiltersOpen = !advancedFiltersOpen"
          @apply="applyFilters"
          @reset="resetFilters"
          @remove-filter="removeAppliedFilter"
        >
          <template #user-filter><OperationsHistoryFilter kind="USER" class="gap-1 [&_[data-slot=field-label]]:text-xs [&_[data-slot=field-label]]:font-normal [&_[data-slot=field-label]]:text-muted-foreground" :selected="store.filters.user_id||undefined" :selected-name="historyNames['USER:'+store.filters.user_id]" :block="historyState.USER" @select="(id,name)=>selectHistory('USER','user_id',id,name)" @open="historyOptions.open('USER')" @search="historyOptions.open('USER',$event)" @more="historyOptions.open('USER','',true)" @close="historyOptions.close('USER')" @retry="historyOptions.retry('USER')" /></template>
          <template #key-filter><OperationsHistoryFilter kind="KEY" class="gap-1 [&_[data-slot=field-label]]:text-xs [&_[data-slot=field-label]]:font-normal [&_[data-slot=field-label]]:text-muted-foreground" :selected="store.filters.api_key_id||undefined" :selected-name="historyNames['KEY:'+store.filters.api_key_id]" :block="historyState.KEY" @select="(id,name)=>selectHistory('KEY','api_key_id',id,name)" @open="historyOptions.open('KEY')" @search="historyOptions.open('KEY',$event)" @more="historyOptions.open('KEY','',true)" @close="historyOptions.close('KEY')" @retry="historyOptions.retry('KEY')" /></template>
        </RecordFilters>
        <RecordTable
          ref="recordTable"
          :records="records"
          :loading="loading"
          :loading-more="loadingMore"
          :error="error"
          :current-page="currentPage"
          :page-size="pageSize"
          :total="total"
          :money-metric="store.filters.money_metric"
          @open="openRecord"
          @page="loadPage"
          @retry="retryList"
          @scroll="rememberScroll"
        />
      </div>
    </div>

    <RecordDetailDrawer
      :open="Boolean(selectedRequestId)"
      :request-id="selectedRequestId"
      :active-tab="activeRecordTab"
      :detail-loading="detail.loading.value"
      :detail-error="detail.error.value"
      :record="detail.record.value"
      :diagnostics="diagnostics.facts.value"
      :diagnostics-loading="diagnostics.loading.value"
      :diagnostics-error="diagnostics.error.value"
      :payload-metadata-loading="payload.metadataLoading.value"
      :payload-metadata-error="payload.metadataError.value"
      :payload-metadata-loaded="payload.metadataLoaded.value"
      :payload-metadata="payload.metadata.value"
      :payload-stage="activePayloadStage"
      :payload-mode="activePayloadMode"
      :payload-inputs="payloadAnalysis.inputs"
      :payload-analysis-active="payloadAnalysis.active.value"
      :payload-analysis-progress="payloadAnalysis.progress.value"
      :payload-analysis-outcome="payloadAnalysis.lastOutcome.value"
      :payload-analysis-build-error="payloadAnalysis.buildError.value"
      :payload-result-slot="activePayloadResult"
      :payload-output-download-active="payloadOutput.activeDownload.value !== null"
      :payload-output-error="payloadOutput.downloadError.value"
      :payload-export-error="payloadOutput.exportError.value"
      @close="closeRecord"
      @update-tab="changeRecordTab"
      @retry-detail="detail.retry"
      @retry-diagnostics="diagnostics.retry"
      @retry-payload-metadata="payload.retryMetadata"
      @update-payload-stage="changePayloadStage"
      @update-payload-mode="changePayloadMode"
      @update-payload-input="updatePayloadInput"
      @run-payload-analysis="runPayloadAnalysis"
      @cancel-payload-analysis="payloadAnalysis.cancel('user')"
      @download-payload-artifact="downloadPayloadArtifact"
      @export-payload-result="exportPayloadResult"
    />
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter, type LocationQueryRaw } from "vue-router";
import { Button } from "@/components/ui/button";
import OperationsHistoryFilter from "@/components/OperationsHistoryFilter.vue";
import { RouteName } from "@/router/route-names";
import { statisticsBacklinkQuery } from "@/utils/operationsStatisticsPresentation";
import * as recordService from "@/services/records";
import * as providerService from "@/services/providers";
import * as modelService from "@/services/models";
import * as logicalModelService from "@/services/logicalModels";
import { getStatisticsContext, getOperationsStatisticsOptions } from "@/services/statistics";
import { downloadManagerArtifact } from "@/services/managerArtifactRuntime";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { createRecordHistoryOptions } from "./composables/recordHistoryOptions";
import { useAuthStore } from "@/store/authStore";
import RecordDetailDrawer from "./components/RecordDetailDrawer.vue";
import RecordFilters from "./components/RecordFilters.vue";
import RecordTable from "./components/RecordTable.vue";
import { useRecordDiagnostics } from "./composables/useRecordDiagnostics";
import { useRecordDetail } from "./composables/useRecordDetail";
import { useRecordList } from "./composables/useRecordList";
import { useRecordPayload } from "./composables/useRecordPayload";
import { useRecordPayloadAnalysis, type PayloadWorkbenchInputs } from "./composables/useRecordPayloadAnalysis";
import { useRecordPayloadOutput } from "./composables/useRecordPayloadOutput";
import { createBrowserPayloadAnalysisWorkerClient } from "./payload-analysis/runtime";
import { saveBrowserBlob } from "./payload-analysis/output";
import { PAYLOAD_STAGE_DEFINITIONS, payloadArtifactFor } from "./payload-analysis/workbench";
import {
  DEFAULT_PAYLOAD_ROUTE_MODE,
  DEFAULT_PAYLOAD_ROUTE_STAGE,
  DEFAULT_RECORD_LIMIT,
  DEFAULT_RECORD_FILTERS,
  buildClosedRecordQuery,
  buildOpenRecordLocation,
  buildPayloadAnalysisQuery,
  buildRecordTabQuery,
  mergeRecordFiltersIntoQuery,
  parseRecordRouteState,
  recordListRouteMatches,
  type PayloadRouteStage,
  type RecordTab,
} from "./composables/useRecordQuery";
import type { PayloadAnalysisMode } from "./payload-analysis/contracts";
import type { FilterOption, RecordFilters as RecordFilterState } from "./types";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const statisticsBacklink=computed(()=>statisticsBacklinkQuery(route.query.statistics_scope));
const authStore = useAuthStore();
const recordTable = ref<InstanceType<typeof RecordTable> | null>(null);
const advancedFiltersOpen = ref(false);
const selectedRequestId = ref("");
const activeRecordTab = ref<RecordTab>("overview");
const activePayloadStage = ref<PayloadRouteStage>(DEFAULT_PAYLOAD_ROUTE_STAGE);
const activePayloadMode = ref<PayloadAnalysisMode>(DEFAULT_PAYLOAD_ROUTE_MODE);
const ready = ref(false);
let disposed = false;
const draftFilters = reactive<RecordFilterState>({ ...DEFAULT_RECORD_FILTERS });
const dirtyInputFilters = new Set<keyof RecordFilterState>();
const filterOptions = reactive({
  providers: [] as FilterOption[],
  models: [] as FilterOption[],
  logicalModels: [] as FilterOption[],
  credentials: [] as FilterOption[],
});
const historyRevision=ref(0),historyNames=ref<Record<string,string>>({});
const verification=ref(accountVerificationState());
const historyOptions=createRecordHistoryOptions({context:getStatisticsContext,options:getOperationsStatisticsOptions,generation:currentAccountGeneration,
  blocked:()=>disposed||verification.value.pending||verification.value.failed||document.visibilityState!=="visible"},()=>historyRevision.value++);
const historyState=computed(()=>{historyRevision.value;return {USER:{...historyOptions.state.USER},KEY:{...historyOptions.state.KEY}};});
function selectHistory(kind:"USER"|"KEY",key:"user_id"|"api_key_id",id?:string,name?:string|null) {
  if(id&&name)historyNames.value={...historyNames.value,[kind+":"+id]:name};
  void applyDiscreteFilters({[key]:id??""});
}
function historyVisibility(){if(document.visibilityState!=="visible")historyOptions.pause();else historyOptions.resume();}
const stopHistoryScope=onAccountScopeChange(()=>{historyOptions.clear();historyOptions.scope(parseRecordRouteState(route.query).filters);historyNames.value={};});
const stopHistoryVerification=onAccountVerificationChange(value=>{verification.value=value;if(value.pending||value.failed)historyOptions.pause();else historyOptions.resume();});
watch(()=>parseRecordRouteState(route.query).filters,value=>historyOptions.scope(value),{immediate:true});

const list = useRecordList(t, recordService);
const { records, currentPage, pageSize, total, loading, loadingMore, error, loadFirst, loadPage, store } = list;

const loadFilterOptions = async () => {
  const [providers, models, logicalModels] = await Promise.allSettled([
    providerService.getProviderDetailList(),
    modelService.getModelSummaryList(),
    logicalModelService.getLogicalModelList(),
  ]);
  if (disposed) return;
  const providerItems = providers.status === "fulfilled" ? providers.value : [];
  filterOptions.providers = providerItems.map(({ provider }) => ({
    value: String(provider.id),
    label: provider.name,
  }));
  filterOptions.models = (models.status === "fulfilled" ? models.value : []).map((model) => ({
    value: String(model.id),
    label: model.public_name,
    providerId: String(model.provider_id),
  }));
  filterOptions.logicalModels = (logicalModels.status === "fulfilled" ? logicalModels.value : []).map((logical) => ({
    value: String(logical.id),
    label: logical.public_name,
  }));
  if (disposed) return;
  filterOptions.credentials = providerItems.flatMap(({ provider, provider_credentials: credentials }) =>
    credentials.map((credential) => ({
      value: String(credential.id),
      label: `${provider.name} · ${credential.description || credential.key_mask}`,
    })),
  );
};
const detail = useRecordDetail(t, recordService);
const diagnostics = useRecordDiagnostics(t, recordService);
const payload = useRecordPayload(t, recordService);
const payloadAnalysis = useRecordPayloadAnalysis({
  createClient: (onProgress) => createBrowserPayloadAnalysisWorkerClient(onProgress),
  refreshMetadata: payload.retryMetadata,
});
const payloadOutput = useRecordPayloadOutput({
  downloadArtifact: downloadManagerArtifact,
  saveBlob: saveBrowserBlob,
  refreshMetadata: payload.retryMetadata,
});
const activePayloadResult = computed(() => payloadAnalysis.resultFor({
  mode: activePayloadMode.value,
  stage: activePayloadStage.value,
  metadata: payload.metadata.value,
  record: detail.record.value,
}));

const changePayloadContext = (reason: "superseded" | "tab-exit") => {
  payloadAnalysis.cancel(reason);
  payloadAnalysis.clearTransientStatus();
  payloadOutput.cancelDownload();
  payloadOutput.clearErrors();
};
const restoreScroll = async () => {
  await nextTick();
  if (!disposed) recordTable.value?.scrollTo(store.scrollPosition);
};
const rememberScroll = (top: number) => {
  if (!selectedRequestId.value) store.rememberScroll(top);
};

const normalizeRoute = async () => {
  const parsed = parseRecordRouteState(route.query);
  if (!parsed.invalidRecordTab && !parsed.invalidPayloadParams) return;
  const query: LocationQueryRaw = { ...route.query };
  if (parsed.selectedRequestId) {
    if (parsed.invalidRecordTab) query.record_tab = "overview";
    if (parsed.invalidPayloadParams) {
      query.payload_stage = DEFAULT_PAYLOAD_ROUTE_STAGE;
      query.payload_mode = DEFAULT_PAYLOAD_ROUTE_MODE;
    }
  } else {
    delete query.record_tab;
    delete query.payload_stage;
    delete query.payload_mode;
  }
  await router.replace({ query });
};

const applyRouteState = async (forceList = false) => {
  if (disposed) return;
  const parsed = parseRecordRouteState(route.query);
  const pendingInputs = [...dirtyInputFilters].map((key) => [key, draftFilters[key]] as const);
  Object.assign(draftFilters, parsed.filters);
  for (const [key, value] of pendingInputs) draftFilters[key] = value as never;
  const previousRequest = selectedRequestId.value;
  const previousTab = activeRecordTab.value;
  const previousStage = activePayloadStage.value;
  const previousMode = activePayloadMode.value;
  selectedRequestId.value = parsed.selectedRequestId;
  activeRecordTab.value = parsed.recordTab;
  activePayloadStage.value = parsed.payloadStage;
  activePayloadMode.value = parsed.payloadMode;

  const pending: Promise<unknown>[] = [];
  if (parsed.selectedRequestId && parsed.selectedRequestId !== previousRequest) {
    detail.reset();
    diagnostics.reset();
    payload.reset();
    payloadOutput.reset();
    payloadAnalysis.beginRequest(parsed.selectedRequestId);
  } else if (!parsed.selectedRequestId && previousRequest) {
    detail.reset();
    diagnostics.reset();
    payload.reset();
    payloadOutput.reset();
    payloadAnalysis.reset("drawer-close");
    pending.push(restoreScroll());
  } else if (parsed.selectedRequestId && (previousStage !== parsed.payloadStage || previousMode !== parsed.payloadMode || (previousTab === "payload" && parsed.recordTab !== "payload"))) {
    changePayloadContext(parsed.recordTab !== "payload" ? "tab-exit" : "superseded");
  }
  if (parsed.selectedRequestId && parsed.payloadMode === "events" && (parsed.selectedRequestId !== previousRequest || parsed.payloadMode !== previousMode)) {
    payloadAnalysis.inputs.eventDirection = parsed.payloadStage === "downstream_response" ? "downstream" : "upstream";
  }
  if (previousTab === "diagnostics" && parsed.recordTab !== "diagnostics") diagnostics.cancel();
  if (parsed.selectedRequestId && parsed.recordTab === "diagnostics") {
    if (!diagnostics.facts.value && !diagnostics.loading.value) pending.push(diagnostics.load(parsed.selectedRequestId));
  } else if (parsed.selectedRequestId && !detail.record.value && !detail.loading.value) {
    pending.push(detail.load(parsed.selectedRequestId));
  }
  if (forceList || !list.matchesCache(parsed.filters, parsed.cursor, parsed.limit)) {
    pending.push(loadFirst(parsed.filters, parsed.cursor, parsed.limit));
  }
  await Promise.all(pending);
};

const updateDraftFilter = (key: keyof RecordFilterState, value: string) => {
  draftFilters[key] = value as never;
  dirtyInputFilters.add(key);
};
const applyDiscreteFilters = async (updates: Partial<RecordFilterState>) => {
  const parsed = parseRecordRouteState(route.query);
  const filters = { ...parsed.filters, ...updates };
  for (const [key, value] of Object.entries(updates) as Array<[keyof RecordFilterState, RecordFilterState[keyof RecordFilterState]]>) {
    draftFilters[key] = value as never;
  }
  await router.replace({ query: mergeRecordFiltersIntoQuery(route.query, filters) });
};
const replaceListFilters = async () => {
  const refreshUnchangedQuery = recordListRouteMatches(route.query, draftFilters);
  await router.replace({ query: mergeRecordFiltersIntoQuery(route.query, draftFilters) });
  if (refreshUnchangedQuery) await loadFirst(draftFilters, "", DEFAULT_RECORD_LIMIT);
};
const applyFilters = async () => {
  advancedFiltersOpen.value = false;
  dirtyInputFilters.clear();
  await replaceListFilters();
};
const resetFilters = async () => {
  Object.assign(draftFilters, DEFAULT_RECORD_FILTERS);
  dirtyInputFilters.clear();
  advancedFiltersOpen.value = false;
  await replaceListFilters();
};
const removeAppliedFilter = async (key: keyof RecordFilterState) => {
  const parsed = parseRecordRouteState(route.query);
  const filters: RecordFilterState = {
    ...parsed.filters,
    [key]: DEFAULT_RECORD_FILTERS[key],
  };
  Object.assign(draftFilters, filters);
  dirtyInputFilters.delete(key);
  await router.replace({ query: mergeRecordFiltersIntoQuery(route.query, filters) });
};
const openRecord = async (requestId: string) => {
  store.rememberScroll(recordTable.value?.scrollTop() ?? 0);
  await router.push(buildOpenRecordLocation(route.query, requestId, (globalThis.history?.state || {}) as Record<string, unknown>));
};
const closeRecord = async () => {
  detail.reset();
  diagnostics.reset();
  payload.reset();
  payloadOutput.reset();
  payloadAnalysis.reset("drawer-close");
  const state = (globalThis.history?.state || {}) as Record<string, unknown>;
  if (state.requestRecordDrawerFromList === true) router.back();
  else {
    await router.replace({ query: buildClosedRecordQuery(route.query) });
    await restoreScroll();
  }
};
const changeRecordTab = async (tab: RecordTab) => {
  if (tab !== activeRecordTab.value) await router.replace({ query: buildRecordTabQuery(route.query, tab) });
};
const changePayloadStage = async (stage: PayloadRouteStage) => {
  if (stage !== activePayloadStage.value) {
    await router.replace({ query: buildPayloadAnalysisQuery(route.query, stage, activePayloadMode.value) });
  }
};
const changePayloadMode = async (mode: PayloadAnalysisMode) => {
  if (mode === activePayloadMode.value) return;
  const stage = mode === "events" && !["upstream_response", "downstream_response"].includes(activePayloadStage.value) ? "upstream_response" : activePayloadStage.value;
  if (mode === "events") {
    payloadAnalysis.inputs.eventDirection = stage === "downstream_response" ? "downstream" : "upstream";
  }
  await router.replace({ query: buildPayloadAnalysisQuery(route.query, stage as PayloadRouteStage, mode) });
};
const updatePayloadInput = (key: keyof PayloadWorkbenchInputs, value: string) => {
  if (payloadAnalysis.inputs[key] === value) return;
  changePayloadContext("superseded");
  Object.assign(payloadAnalysis.inputs, { [key]: value });
};
const runPayloadAnalysis = () => {
  payloadOutput.cancelDownload();
  payloadOutput.clearErrors();
  return payloadAnalysis.run({ mode: activePayloadMode.value, stage: activePayloadStage.value, metadata: payload.metadata.value, record: detail.record.value });
};
const selectedPayloadArtifact = () => payloadArtifactFor(payload.metadata.value, PAYLOAD_STAGE_DEFINITIONS.find((item) => item.route === activePayloadStage.value)!.kind);
const downloadPayloadArtifact = () => {
  const artifact = selectedPayloadArtifact();
  if (!artifact || !selectedRequestId.value) return;
  payloadAnalysis.cancel("superseded");
  return payloadOutput.download(selectedRequestId.value, artifact);
};
const exportPayloadResult = () => {
  const slot = activePayloadResult.value;
  const metadata = payload.metadata.value;
  return slot && metadata ? payloadOutput.exportResult(slot, metadata) : false;
};
const retryList = () => {
  const parsed = parseRecordRouteState(route.query);
  return loadFirst(parsed.filters, parsed.cursor, parsed.limit);
};

watch(() => route.query, async () => {
  if (!ready.value || disposed) return;
  await normalizeRoute();
  if (!disposed) await applyRouteState();
});
watch(() => payload.metadata.value, (metadata) => { if (metadata) payloadAnalysis.reconcileMetadata(metadata); });
watch(() => authStore.lifecycle, (lifecycle) => {
  if (lifecycle === "anonymous") {
    detail.reset();
    diagnostics.reset();
    list.cancelPending();
    store.clearSession();
    payloadAnalysis.reset("auth-revoked");
    payload.reset();
    payloadOutput.reset();
  }
});
watch([selectedRequestId, activeRecordTab, () => detail.record.value?.operation], async ([requestId, tab, operation]) => {
  if (tab === "payload" && requestId && operation) await payload.loadMetadata(requestId);
});

onMounted(async () => {
  document.addEventListener("visibilitychange",historyVisibility);
  void loadFilterOptions();
  await normalizeRoute();
  if (disposed) return;
  await applyRouteState(true);
  if (disposed) return;
  ready.value = true;
  await restoreScroll();
});
onBeforeUnmount(() => {
  disposed = true;
  detail.dispose();
  diagnostics.dispose();
  list.cancelPending();
  document.removeEventListener('visibilitychange',historyVisibility);stopHistoryScope();stopHistoryVerification();historyOptions.clear();
  payload.reset();
  payloadAnalysis.dispose();
  payloadOutput.dispose();
});
</script>
