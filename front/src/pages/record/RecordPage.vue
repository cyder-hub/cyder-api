<template>
  <div class="app-page app-page--fill flex h-full min-h-0 flex-col overflow-hidden">
    <div
      ref="listScrollElement"
      class="app-page-shell app-page-shell--fill min-h-0 flex-1 overflow-y-auto"
      data-record-scroll-root
      @scroll.passive="rememberScroll"
    >
      <div class="app-section app-section--fill min-h-full gap-4 sm:gap-6">
        <PageHeader :title="t('recordPage.title')" />

        <RecordFilters
          :filters="draftFilters"
          :applied-filters="store.filters"
          :advanced-open="advancedFiltersOpen"
          :provider-options="filterOptions.providers"
          :model-options="filterOptions.models"
          :logical-model-options="filterOptions.logicalModels"
          :api-key-options="filterOptions.apiKeys"
          :source-options="filterOptions.sources"
          :credential-options="filterOptions.credentials"
          @update-filter="updateDraftFilter"
          @select-filter="applyDiscreteFilters"
          @toggle-advanced="advancedFiltersOpen = !advancedFiltersOpen"
          @apply="applyFilters"
          @reset="resetFilters"
          @remove-filter="removeAppliedFilter"
        />

        <RecordTable
          :records="records"
          :loading="loading"
          :loading-more="loadingMore"
          :error="error"
          :current-page="currentPage"
          :page-size="pageSize"
          :total="total"
          @open="openRecord"
          @page="loadPage"
          @retry="retryList"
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
      :cost-loading="cost.loading.value"
      :cost-error="cost.error.value"
      :cost-view="cost.view.value"
      :diagnostics-loading="diagnostics.loading.value"
      :diagnostics-error="diagnostics.error.value"
      :diagnostics="diagnostics.diagnostics.value"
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
      @retry-cost="cost.retry"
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
import PageHeader from "@/components/PageHeader.vue";
import * as recordService from "@/services/records";
import * as costFactService from "@/services/costFacts";
import * as providerService from "@/services/providers";
import * as modelService from "@/services/models";
import * as logicalModelService from "@/services/logicalModels";
import * as apiKeyService from "@/services/apiKeys";
import { downloadManagerArtifact } from "@/services/managerArtifactRuntime";
import { useAuthStore } from "@/store/authStore";
import RecordDetailDrawer from "./components/RecordDetailDrawer.vue";
import RecordFilters from "./components/RecordFilters.vue";
import RecordTable from "./components/RecordTable.vue";
import { useRecordDetail } from "./composables/useRecordDetail";
import { useRecordCost } from "./composables/useRecordCost";
import { useRecordDiagnostics } from "./composables/useRecordDiagnostics";
import { useRecordList } from "./composables/useRecordList";
import { useRecordPayload } from "./composables/useRecordPayload";
import {
  useRecordPayloadAnalysis,
  type PayloadWorkbenchInputs,
} from "./composables/useRecordPayloadAnalysis";
import { useRecordPayloadOutput } from "./composables/useRecordPayloadOutput";
import { createBrowserPayloadAnalysisWorkerClient } from "./payload-analysis/runtime";
import { saveBrowserBlob } from "./payload-analysis/output";
import {
  PAYLOAD_STAGE_DEFINITIONS,
  payloadArtifactFor,
} from "./payload-analysis/workbench";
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
  recordTabRequiresDiagnostics,
  type PayloadRouteStage,
  type RecordTab,
} from "./composables/useRecordQuery";
import type { PayloadAnalysisMode } from "./payload-analysis/contracts";
import type { FilterOption, RecordFilters as RecordFilterState } from "./types";
import { sourceProfileLabel } from "@/pages/provider-edit/composables/sourceProfileContract";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const authStore = useAuthStore();
const listScrollElement = ref<HTMLElement | null>(null);
const advancedFiltersOpen = ref(false);
const selectedRequestId = ref("");
const activeRecordTab = ref<RecordTab>("overview");
const activePayloadStage = ref<PayloadRouteStage>(DEFAULT_PAYLOAD_ROUTE_STAGE);
const activePayloadMode = ref<PayloadAnalysisMode>(DEFAULT_PAYLOAD_ROUTE_MODE);
const ready = ref(false);
const draftFilters = reactive<RecordFilterState>({ ...DEFAULT_RECORD_FILTERS });
const dirtyInputFilters = new Set<keyof RecordFilterState>();
const filterOptions = reactive({
  providers: [] as FilterOption[],
  models: [] as FilterOption[],
  logicalModels: [] as FilterOption[],
  apiKeys: [] as FilterOption[],
  sources: [] as FilterOption[],
  credentials: [] as FilterOption[],
});

const list = useRecordList(t, recordService);
const {
  records,
  currentPage,
  pageSize,
  total,
  loading,
  loadingMore,
  error,
  loadFirst,
  loadPage,
  matchesCache,
  store,
} = list;

const sourceHost = (url: string) => {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
};
const loadFilterOptions = async () => {
  const [providers, models, logicalModels, apiKeys] = await Promise.allSettled([
    providerService.getProviderDetailList(),
    modelService.getModelSummaryList(),
    logicalModelService.getLogicalModelList(),
    apiKeyService.getApiKeyList(),
  ]);
  const providerItems = providers.status === "fulfilled" ? providers.value : [];
  const providerName = new Map(
    providerItems.map(({ provider }) => [provider.id, provider.name]),
  );
  filterOptions.providers = [
    ...providerItems.map(({ provider }) => ({
      value: String(provider.id),
      label: provider.name,
    })),
  ];
  filterOptions.models = [
    ...(models.status === "fulfilled" ? models.value : []).map((model) => ({
      value: String(model.id),
      label: model.public_name,
      providerId: String(model.provider_id),
    })),
  ];
  filterOptions.logicalModels = [
    ...(logicalModels.status === "fulfilled" ? logicalModels.value : []).map(
      ({ logical_model: logical }) => ({
        value: String(logical.id),
        label: logical.public_name,
      }),
    ),
  ];
  filterOptions.apiKeys = [
    ...(apiKeys.status === "fulfilled" ? apiKeys.value : []).map((key) => ({
      value: String(key.id),
      label: `${key.name} · ${key.key_prefix}••••${key.key_last4}`,
    })),
  ];
  filterOptions.sources = [
    ...providerItems.flatMap(({ provider }) =>
      provider.upstream_sources.map((source) => ({
        value: String(source.id),
        label: `${providerName.get(source.provider_id) || provider.name} · ${sourceProfileLabel(source.profile_type)} · ${sourceHost(source.base_url)}`,
      })),
    ),
  ];
  filterOptions.credentials = [
    ...providerItems.flatMap(({ provider, provider_credentials: credentials }) =>
      credentials.map((credential) => ({
        value: String(credential.id),
        label: `${provider.name} · ${credential.description || `${credential.key_prefix}••••${credential.key_last4}`}`,
      })),
    ),
  ];
};
const detail = useRecordDetail(t, recordService);
const cost = useRecordCost(t, {
  getRequestCostFacts: costFactService.getRequestCostFacts,
});
const diagnostics = useRecordDiagnostics(t, recordService);
const payload = useRecordPayload(t, recordService);
const payloadAnalysis = useRecordPayloadAnalysis({
  createClient: (onProgress) =>
    createBrowserPayloadAnalysisWorkerClient(onProgress),
  refreshMetadata: payload.retryMetadata,
});
const payloadOutput = useRecordPayloadOutput({
  downloadArtifact: downloadManagerArtifact,
  saveBlob: saveBrowserBlob,
  refreshMetadata: payload.retryMetadata,
});
const activePayloadResult = computed(
  () =>
    payloadAnalysis.resultFor({
      mode: activePayloadMode.value,
      stage: activePayloadStage.value,
      metadata: payload.metadata.value,
      record: detail.record.value,
    }),
);

const changePayloadContext = (
  reason: "superseded" | "tab-exit",
): void => {
  payloadAnalysis.cancel(reason);
  payloadAnalysis.clearTransientStatus();
  payloadOutput.cancelDownload();
  payloadOutput.clearErrors();
};

const restoreScroll = async () => {
  await nextTick();
  listScrollElement.value?.scrollTo({ top: store.scrollPosition });
};

const rememberScroll = () => {
  if (!selectedRequestId.value && listScrollElement.value) {
    store.rememberScroll(listScrollElement.value.scrollTop);
  }
};

const normalizeInvalidTab = async () => {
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

const applyRouteState = async ({ forceListRefresh = false } = {}) => {
  const parsed = parseRecordRouteState(route.query);
  const pendingInputs = [...dirtyInputFilters].map((key) => [key, draftFilters[key]] as const);
  Object.assign(draftFilters, parsed.filters);
  for (const [key, value] of pendingInputs) draftFilters[key] = value as never;
  const previousRequestId = selectedRequestId.value;
  const previousTab = activeRecordTab.value;
  const previousPayloadStage = activePayloadStage.value;
  const previousPayloadMode = activePayloadMode.value;
  selectedRequestId.value = parsed.selectedRequestId;
  activeRecordTab.value = parsed.recordTab;
  activePayloadStage.value = parsed.payloadStage;
  activePayloadMode.value = parsed.payloadMode;
  let detailRequest: Promise<void> | undefined;
  let costRequest: Promise<void> | undefined;
  let diagnosticsRequest: Promise<void> | undefined;
  if (parsed.selectedRequestId && parsed.selectedRequestId !== previousRequestId) {
    cost.reset();
    diagnostics.reset();
    payload.reset();
    payloadOutput.reset();
    payloadAnalysis.beginRequest(parsed.selectedRequestId);
    detailRequest = detail.load(parsed.selectedRequestId);
    costRequest = cost.load(parsed.selectedRequestId);
  } else if (!parsed.selectedRequestId && previousRequestId) {
    detail.reset();
    cost.reset();
    diagnostics.reset();
    payload.reset();
    payloadOutput.reset();
    payloadAnalysis.reset("drawer-close");
    await restoreScroll();
  } else if (parsed.selectedRequestId) {
    if (previousTab === "payload" && parsed.recordTab !== "payload") {
      changePayloadContext("tab-exit");
    } else if (
      previousPayloadStage !== parsed.payloadStage ||
      previousPayloadMode !== parsed.payloadMode
    ) {
      changePayloadContext("superseded");
    }
  }
  if (
    parsed.selectedRequestId &&
    recordTabRequiresDiagnostics(parsed.recordTab)
  ) {
    diagnosticsRequest = diagnostics.load(parsed.selectedRequestId);
  }
  if (parsed.selectedRequestId && parsed.recordTab === "overview" && !cost.view.value) {
    costRequest = cost.load(parsed.selectedRequestId);
  }

  const listRequest =
    forceListRefresh || !matchesCache(parsed.filters, parsed.cursor, parsed.limit)
      ? loadFirst(parsed.filters, parsed.cursor, parsed.limit)
      : undefined;
  await Promise.all([detailRequest, costRequest, diagnosticsRequest, listRequest]);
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
  const query = mergeRecordFiltersIntoQuery(route.query, draftFilters);
  await router.replace({ query });
  if (refreshUnchangedQuery) {
    await loadFirst(draftFilters, "", DEFAULT_RECORD_LIMIT);
  }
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
  await router.replace({ query: mergeRecordFiltersIntoQuery(route.query, filters) });
};

const openRecord = async (requestId: string) => {
  if (listScrollElement.value) {
    store.rememberScroll(listScrollElement.value.scrollTop);
  }
  const historyState = (globalThis.history?.state || {}) as Record<string, unknown>;
  await router.push(buildOpenRecordLocation(route.query, requestId, historyState));
};

const closeRecord = async () => {
  cost.reset();
  diagnostics.reset();
  payload.reset();
  payloadOutput.reset();
  payloadAnalysis.reset("drawer-close");
  const historyState = (globalThis.history?.state || {}) as Record<string, unknown>;
  if (historyState.requestRecordDrawerFromList === true) {
    router.back();
    return;
  }
  await router.replace({ query: buildClosedRecordQuery(route.query) });
  await restoreScroll();
};

const changeRecordTab = async (tab: RecordTab) => {
  if (tab === activeRecordTab.value) return;
  await router.replace({ query: buildRecordTabQuery(route.query, tab) });
};

const changePayloadStage = async (stage: PayloadRouteStage) => {
  if (stage === activePayloadStage.value) return;
  await router.replace({
    query: buildPayloadAnalysisQuery(route.query, stage, activePayloadMode.value),
  });
};

const changePayloadMode = async (mode: PayloadAnalysisMode) => {
  if (mode === activePayloadMode.value) return;
  const stage =
    mode === "events" &&
    activePayloadStage.value !== "upstream_response" &&
    activePayloadStage.value !== "downstream_response"
      ? "upstream_response"
      : activePayloadStage.value;
  await router.replace({
    query: buildPayloadAnalysisQuery(route.query, stage, mode),
  });
};

const updatePayloadInput = (key: keyof PayloadWorkbenchInputs, value: string) => {
  if (payloadAnalysis.inputs[key] === value) return;
  changePayloadContext("superseded");
  Object.assign(payloadAnalysis.inputs, { [key]: value });
};

const runPayloadAnalysis = () => {
  payloadOutput.cancelDownload();
  payloadOutput.clearErrors();
  return payloadAnalysis.run({
    mode: activePayloadMode.value,
    stage: activePayloadStage.value,
    metadata: payload.metadata.value,
    record: detail.record.value,
  });
};

const selectedPayloadArtifact = () => {
  const kind = PAYLOAD_STAGE_DEFINITIONS.find(
    (entry) => entry.route === activePayloadStage.value,
  )!.kind;
  return payloadArtifactFor(payload.metadata.value, kind);
};

const downloadPayloadArtifact = () => {
  const artifact = selectedPayloadArtifact();
  if (!artifact || !selectedRequestId.value) return;
  payloadAnalysis.cancel("superseded");
  return payloadOutput.download(selectedRequestId.value, artifact);
};

const exportPayloadResult = () => {
  const slot = activePayloadResult.value;
  const metadata = payload.metadata.value;
  if (!slot || !metadata) return false;
  return payloadOutput.exportResult(slot, metadata);
};

const retryList = () => {
  const parsed = parseRecordRouteState(route.query);
  return loadFirst(parsed.filters, parsed.cursor, parsed.limit);
};

watch(
  () => route.query,
  async () => {
    if (!ready.value) return;
    await normalizeInvalidTab();
    await applyRouteState();
  },
);

watch(
  () => payload.metadata.value,
  (metadata) => {
    if (metadata) payloadAnalysis.reconcileMetadata(metadata);
  },
);

watch(
  () => authStore.lifecycle,
  (lifecycle) => {
    if (lifecycle === "anonymous") {
      cost.reset();
      payloadAnalysis.reset("auth-revoked");
      payload.reset();
      payloadOutput.reset();
    }
  },
);

watch(
  [
    selectedRequestId,
    activeRecordTab,
    () => detail.record.value?.request.operation,
  ],
  async ([requestId, tab, operation]) => {
    if (tab !== "payload" || !requestId || !operation) return;
    if (operation === "MODELS_LIST") return;
    await payload.loadMetadata(requestId);
  },
);

onMounted(async () => {
  void loadFilterOptions();
  await normalizeInvalidTab();
  await applyRouteState({ forceListRefresh: true });
  ready.value = true;
  await restoreScroll();
});

onBeforeUnmount(() => {
  cost.reset();
  payload.reset();
  payloadAnalysis.dispose();
  payloadOutput.dispose();
});
</script>
