<template>
  <div class="app-page flex h-full min-h-0 flex-col overflow-hidden">
    <div
      ref="listScrollElement"
      class="app-page-shell min-h-0 flex-1 overflow-y-auto"
      @scroll.passive="rememberScroll"
    >
      <div class="flex min-h-full flex-col gap-4 sm:gap-6">
        <PageHeader :title="t('recordPage.title')" />

        <RecordFilters
          :filters="draftFilters"
          :panel-open="filterPanelOpen"
          :advanced-open="advancedFiltersOpen"
          @update-filter="updateDraftFilter"
          @toggle-panel="filterPanelOpen = !filterPanelOpen"
          @toggle-advanced="advancedFiltersOpen = !advancedFiltersOpen"
          @apply="applyFilters"
          @reset="resetFilters"
        />

        <RecordTable
          :records="records"
          :loading="loading"
          :loading-more="loadingMore"
          :error="error"
          :next-cursor="nextCursor"
          @open="openRecord"
          @continue="loadNext"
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
      :diagnostics-loading="diagnostics.loading.value"
      :diagnostics-error="diagnostics.error.value"
      :diagnostics="diagnostics.diagnostics.value"
      :payload-metadata-loading="payload.metadataLoading.value"
      :payload-metadata-error="payload.metadataError.value"
      :payload-metadata-loaded="payload.metadataLoaded.value"
      :payload-metadata="payload.metadata.value"
      :payload-downstream-state="payload.downstream"
      :payload-upstream-state="payload.upstream"
      @close="closeRecord"
      @update-tab="changeRecordTab"
      @retry-detail="detail.retry"
      @retry-diagnostics="diagnostics.retry"
      @retry-payload-metadata="payload.retryMetadata"
      @retry-payload-content="payload.retryContent"
      @preview-payload="payload.previewArtifact"
      @download-payload="payload.downloadArtifact"
    />
  </div>
</template>

<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter, type LocationQueryRaw } from "vue-router";
import PageHeader from "@/components/PageHeader.vue";
import * as recordService from "@/services/records";
import RecordDetailDrawer from "./components/RecordDetailDrawer.vue";
import RecordFilters from "./components/RecordFilters.vue";
import RecordTable from "./components/RecordTable.vue";
import { useRecordDetail } from "./composables/useRecordDetail";
import { useRecordDiagnostics } from "./composables/useRecordDiagnostics";
import { useRecordList } from "./composables/useRecordList";
import { useRecordPayload } from "./composables/useRecordPayload";
import {
  DEFAULT_RECORD_LIMIT,
  DEFAULT_RECORD_FILTERS,
  buildClosedRecordQuery,
  buildOpenRecordLocation,
  buildRecordTabQuery,
  mergeRecordFiltersIntoQuery,
  parseRecordRouteState,
  recordListRouteMatches,
  recordTabRequiresDiagnostics,
  type RecordTab,
} from "./composables/useRecordQuery";
import type { RecordFilters as RecordFilterState } from "./types";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const listScrollElement = ref<HTMLElement | null>(null);
const filterPanelOpen = ref(false);
const advancedFiltersOpen = ref(false);
const selectedRequestId = ref("");
const activeRecordTab = ref<RecordTab>("overview");
const ready = ref(false);
const draftFilters = reactive<RecordFilterState>({ ...DEFAULT_RECORD_FILTERS });

const list = useRecordList(t, recordService);
const {
  records,
  nextCursor,
  loading,
  loadingMore,
  error,
  loadFirst,
  loadNext,
  matchesCache,
  store,
} = list;
const detail = useRecordDetail(t, recordService);
const diagnostics = useRecordDiagnostics(t, recordService);
const payload = useRecordPayload(t, recordService);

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
  if (!parsed.invalidRecordTab) return;
  const query: LocationQueryRaw = { ...route.query };
  if (parsed.selectedRequestId) query.record_tab = "overview";
  else delete query.record_tab;
  await router.replace({ query });
};

const applyRouteState = async ({ forceListRefresh = false } = {}) => {
  const parsed = parseRecordRouteState(route.query);
  Object.assign(draftFilters, parsed.filters);
  const previousRequestId = selectedRequestId.value;
  selectedRequestId.value = parsed.selectedRequestId;
  activeRecordTab.value = parsed.recordTab;
  let detailRequest: Promise<void> | undefined;
  let diagnosticsRequest: Promise<void> | undefined;
  if (parsed.selectedRequestId && parsed.selectedRequestId !== previousRequestId) {
    diagnostics.reset();
    payload.reset();
    detailRequest = detail.load(parsed.selectedRequestId);
  } else if (!parsed.selectedRequestId && previousRequestId) {
    detail.reset();
    diagnostics.reset();
    payload.reset();
    await restoreScroll();
  }
  if (
    parsed.selectedRequestId &&
    recordTabRequiresDiagnostics(parsed.recordTab)
  ) {
    diagnosticsRequest = diagnostics.load(parsed.selectedRequestId);
  }

  const listRequest =
    forceListRefresh || !matchesCache(parsed.filters, parsed.cursor, parsed.limit)
      ? loadFirst(parsed.filters, parsed.cursor, parsed.limit)
      : undefined;
  await Promise.all([detailRequest, diagnosticsRequest, listRequest]);
};

const updateDraftFilter = (key: keyof RecordFilterState, value: string) => {
  draftFilters[key] = value as never;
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
  filterPanelOpen.value = false;
  await replaceListFilters();
};

const resetFilters = async () => {
  Object.assign(draftFilters, DEFAULT_RECORD_FILTERS);
  advancedFiltersOpen.value = false;
  filterPanelOpen.value = false;
  await replaceListFilters();
};

const openRecord = async (requestId: string) => {
  if (listScrollElement.value) {
    store.rememberScroll(listScrollElement.value.scrollTop);
  }
  const historyState = (globalThis.history?.state || {}) as Record<string, unknown>;
  await router.push(buildOpenRecordLocation(route.query, requestId, historyState));
};

const closeRecord = async () => {
  diagnostics.reset();
  payload.reset();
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
  await normalizeInvalidTab();
  await applyRouteState({ forceListRefresh: true });
  ready.value = true;
  await restoreScroll();
});

onBeforeUnmount(payload.reset);
</script>
