import { defineStore } from "pinia";
import { ref } from "vue";
import type { RequestRecordListItem, RequestRecordListPage } from "@/services/types";
import { DEFAULT_RECORD_FILTERS } from "../pages/record/composables/useRecordQuery.ts";
import type { RecordFilters } from "@/pages/record/types";

export const useRequestRecordStore = defineStore("request-record", () => {
  const filters = ref<RecordFilters>({ ...DEFAULT_RECORD_FILTERS });
  const items = ref<RequestRecordListItem[]>([]);
  const cursorChain = ref<string[]>([]);
  const initialCursor = ref("");
  const nextCursor = ref<string | null>(null);
  const limit = ref(50);
  const scrollPosition = ref(0);
  const querySignature = ref("");
  const initialized = ref(false);

  const startQuery = (
    nextFilters: RecordFilters,
    cursor: string,
    nextLimit: number,
    signature: string,
  ) => {
    filters.value = { ...nextFilters };
    items.value = [];
    cursorChain.value = cursor ? [cursor] : [];
    initialCursor.value = cursor;
    nextCursor.value = null;
    limit.value = nextLimit;
    scrollPosition.value = 0;
    querySignature.value = signature;
    initialized.value = false;
  };

  const acceptFirstPage = (page: RequestRecordListPage) => {
    items.value = page.items;
    nextCursor.value = page.next_cursor;
    initialized.value = true;
  };

  const appendPage = (page: RequestRecordListPage, usedCursor: string) => {
    const seen = new Set(items.value.map((item) => item.identity.request_id));
    items.value.push(
      ...page.items.filter((item) => !seen.has(item.identity.request_id)),
    );
    cursorChain.value.push(usedCursor);
    nextCursor.value = page.next_cursor;
  };

  const rememberScroll = (position: number) => {
    scrollPosition.value = Math.max(0, position);
  };

  return {
    filters,
    items,
    cursorChain,
    initialCursor,
    nextCursor,
    limit,
    scrollPosition,
    querySignature,
    initialized,
    startQuery,
    acceptFirstPage,
    appendPage,
    rememberScroll,
  };
});
