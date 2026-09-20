import { computed, ref } from "vue";
import type { RequestRecordListPage, RequestRecordListParams } from "../../../services/types/index.ts";
import { useRequestRecordStore } from "../../../store/requestRecordStore.ts";
import { normalizeError } from "../../../utils/error.ts";
import type { RecordFilters } from "../types.ts";
import { buildRecordListParams, recordFilterSignature } from "./useRecordQuery.ts";

export interface RecordListApi {
  getRequestRecordList: (params: RequestRecordListParams) => Promise<RequestRecordListPage>;
}

export const useRecordList = (
  translate: (key: string) => string,
  api: RecordListApi,
) => {
  const store = useRequestRecordStore();
  const loading = ref(false);
  const loadingMore = ref(false);
  const error = ref<string | null>(null);
  let generation = 0;

  const loadFirst = async (filters: RecordFilters, cursor: string, limit: number) => {
    store.startQuery(filters, cursor, limit, recordFilterSignature(filters, cursor, limit));
    const current = ++generation;
    loading.value = true;
    loadingMore.value = false;
    error.value = null;
    try {
      const response = await api.getRequestRecordList(
        buildRecordListParams(filters, cursor, limit, 1),
      );
      if (current === generation) store.acceptNumberedPage(response);
    } catch (cause) {
      if (current === generation) {
        error.value = normalizeError(cause, translate("recordPage.fetchFailed")).message;
      }
    } finally {
      if (current === generation) loading.value = false;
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
    const current = generation;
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
      if (current === generation && signature === store.querySignature) {
        store.acceptNumberedPage(response);
      }
    } catch (cause) {
      if (current === generation) {
        error.value = normalizeError(cause, translate("recordPage.fetchFailed")).message;
      }
    } finally {
      if (current === generation) loadingMore.value = false;
    }
  };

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
    matchesCache: (filters: RecordFilters, cursor: string, limit: number) =>
      store.initialized && store.querySignature === recordFilterSignature(filters, cursor, limit),
    store,
  };
};
