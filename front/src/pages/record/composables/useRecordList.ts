import { computed, ref } from "vue";
import type { RequestRecordListPage } from "@/services/types";
import { useRequestRecordStore } from "../../../store/requestRecordStore.ts";
import { normalizeError } from "../../../utils/error.ts";
import type { RecordFilters } from "../types";
import { buildRecordListParams, recordFilterSignature } from "./useRecordQuery.ts";

export interface RequestRecordListApi {
  getRequestRecordList: (
    params: ReturnType<typeof buildRecordListParams>,
  ) => Promise<RequestRecordListPage>;
}

export const useRecordList = (
  translate: (key: string) => string,
  api: RequestRecordListApi,
) => {
  const store = useRequestRecordStore();
  const loading = ref(false);
  const loadingMore = ref(false);
  const error = ref<string | null>(null);
  let requestGeneration = 0;

  const loadFirst = async (
    filters: RecordFilters,
    initialCursor: string,
    limit: number,
  ) => {
    const generation = ++requestGeneration;
    const signature = recordFilterSignature(filters, initialCursor, limit);
    store.startQuery(filters, initialCursor, limit, signature);
    loading.value = true;
    loadingMore.value = false;
    error.value = null;
    try {
      const response = await api.getRequestRecordList(
        buildRecordListParams(filters, initialCursor, limit, 1),
      );
      if (generation === requestGeneration) store.acceptNumberedPage(response);
    } catch (cause: unknown) {
      if (generation === requestGeneration) {
        error.value = normalizeError(cause, translate("recordPage.fetchFailed")).message;
      }
    } finally {
      if (generation === requestGeneration) loading.value = false;
    }
  };

  const loadPage = async (targetPage: number) => {
    const pageCount = Math.max(1, Math.ceil(store.total / store.pageSize));
    if (
      loadingMore.value ||
      targetPage < 1 ||
      targetPage > pageCount ||
      targetPage === store.page
    ) return;
    const generation = requestGeneration;
    const signature = store.querySignature;
    loadingMore.value = true;
    error.value = null;
    try {
      const response = await api.getRequestRecordList(
        buildRecordListParams(
          store.filters,
          "",
          store.pageSize,
          targetPage,
          store.snapshotAt,
        ),
      );
      if (generation === requestGeneration && signature === store.querySignature) {
        store.acceptNumberedPage(response);
      }
    } catch (cause: unknown) {
      if (generation === requestGeneration) {
        error.value = normalizeError(cause, translate("recordPage.fetchFailed")).message;
      }
    } finally {
      if (generation === requestGeneration) loadingMore.value = false;
    }
  };

  const matchesCache = (
    filters: RecordFilters,
    initialCursor: string,
    limit: number,
  ) =>
    store.initialized &&
    store.querySignature === recordFilterSignature(filters, initialCursor, limit);

  return {
    records: computed(() => store.items),
    nextCursor: computed(() => store.nextCursor),
    cursorChain: computed(() => store.cursorChain),
    currentPage: computed(() => store.page),
    pageSize: computed(() => store.pageSize),
    total: computed(() => store.total),
    loading,
    loadingMore,
    error,
    loadFirst,
    loadNext: () => loadPage(store.page + 1),
    loadPrevious: () => loadPage(store.page - 1),
    loadPage,
    matchesCache,
    store,
  };
};
