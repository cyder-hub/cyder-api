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

    <RecordOverviewDrawer
      :open="Boolean(selectedRequestId)"
      :request-id="selectedRequestId"
      :loading="detail.loading.value"
      :error="detail.error.value"
      :record="detail.record.value"
      @close="closeRecord"
      @retry="detail.retry"
    />
  </div>
</template>

<script setup lang="ts">
import { nextTick, onMounted, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter, type LocationQueryRaw } from "vue-router";
import PageHeader from "@/components/PageHeader.vue";
import * as recordService from "@/services/records";
import RecordFilters from "./components/RecordFilters.vue";
import RecordOverviewDrawer from "./components/RecordOverviewDrawer.vue";
import RecordTable from "./components/RecordTable.vue";
import { useRecordDetail } from "./composables/useRecordDetail";
import { useRecordList } from "./composables/useRecordList";
import {
  DEFAULT_RECORD_FILTERS,
  buildClosedRecordQuery,
  buildOpenRecordLocation,
  mergeRecordFiltersIntoQuery,
  parseRecordRouteState,
} from "./composables/useRecordQuery";
import type { RecordFilters as RecordFilterState } from "./types";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const listScrollElement = ref<HTMLElement | null>(null);
const filterPanelOpen = ref(false);
const advancedFiltersOpen = ref(false);
const selectedRequestId = ref("");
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

const applyRouteState = async () => {
  const parsed = parseRecordRouteState(route.query);
  Object.assign(draftFilters, parsed.filters);
  const previousRequestId = selectedRequestId.value;
  selectedRequestId.value = parsed.selectedRequestId;
  let detailRequest: Promise<void> | undefined;
  if (parsed.selectedRequestId && parsed.selectedRequestId !== previousRequestId) {
    detailRequest = detail.load(parsed.selectedRequestId);
  } else if (!parsed.selectedRequestId && previousRequestId) {
    detail.reset();
    await restoreScroll();
  }

  const listRequest = !matchesCache(parsed.filters, parsed.cursor, parsed.limit)
    ? loadFirst(parsed.filters, parsed.cursor, parsed.limit)
    : undefined;
  await Promise.all([detailRequest, listRequest]);
};

const updateDraftFilter = (key: keyof RecordFilterState, value: string) => {
  draftFilters[key] = value as never;
};

const applyFilters = async () => {
  filterPanelOpen.value = false;
  const query = mergeRecordFiltersIntoQuery(route.query, draftFilters);
  await router.replace({ query });
};

const resetFilters = async () => {
  Object.assign(draftFilters, DEFAULT_RECORD_FILTERS);
  advancedFiltersOpen.value = false;
  filterPanelOpen.value = false;
  const query = mergeRecordFiltersIntoQuery(route.query, draftFilters);
  await router.replace({ query });
};

const openRecord = async (requestId: string) => {
  if (listScrollElement.value) {
    store.rememberScroll(listScrollElement.value.scrollTop);
  }
  const historyState = (globalThis.history?.state || {}) as Record<string, unknown>;
  await router.push(buildOpenRecordLocation(route.query, requestId, historyState));
};

const closeRecord = async () => {
  const historyState = (globalThis.history?.state || {}) as Record<string, unknown>;
  if (historyState.requestRecordDrawerFromList === true) {
    router.back();
    return;
  }
  await router.replace({ query: buildClosedRecordQuery(route.query) });
  await restoreScroll();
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

onMounted(async () => {
  await normalizeInvalidTab();
  await applyRouteState();
  ready.value = true;
  await restoreScroll();
});
</script>
