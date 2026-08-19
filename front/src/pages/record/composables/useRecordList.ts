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
      const page = await api.getRequestRecordList(
        buildRecordListParams(filters, initialCursor, limit),
      );
      if (generation === requestGeneration) store.acceptFirstPage(page);
    } catch (cause: unknown) {
      if (generation === requestGeneration) {
        error.value = normalizeError(cause, translate("recordPage.fetchFailed")).message;
      }
    } finally {
      if (generation === requestGeneration) loading.value = false;
    }
  };

  const loadNext = async () => {
    const cursor = store.nextCursor;
    if (!cursor || loadingMore.value) return;
    const generation = requestGeneration;
    const signature = store.querySignature;
    const params = buildRecordListParams(store.filters, cursor, store.limit);
    loadingMore.value = true;
    error.value = null;
    try {
      const page = await api.getRequestRecordList(params);
      if (
        generation === requestGeneration &&
        signature === store.querySignature
      ) {
        store.appendPage(page, cursor);
      }
    } catch (cause: unknown) {
      if (generation === requestGeneration) {
        error.value = normalizeError(
          cause,
          translate("recordPage.fetchFailed"),
        ).message;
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
    loading,
    loadingMore,
    error,
    loadFirst,
    loadNext,
    matchesCache,
    store,
  };
};
