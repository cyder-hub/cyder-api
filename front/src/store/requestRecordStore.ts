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
  const currentCursor = ref("");
  const nextCursor = ref<string | null>(null);
  const limit = ref(50);
  const page = ref(1);
  const pageSize = ref(50);
  const total = ref(0);
  const snapshotAt = ref<number | null>(null);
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
    cursorChain.value = [];
    initialCursor.value = cursor;
    currentCursor.value = cursor;
    nextCursor.value = null;
    limit.value = nextLimit;
    page.value = 1;
    pageSize.value = nextLimit;
    total.value = 0;
    snapshotAt.value = null;
    scrollPosition.value = 0;
    querySignature.value = signature;
    initialized.value = false;
  };

  const acceptFirstPage = (page: RequestRecordListPage) => {
    items.value = page.items;
    nextCursor.value = page.next_cursor;
    initialized.value = true;
  };

  const acceptNumberedPage = (response: RequestRecordListPage) => {
    items.value = response.items;
    nextCursor.value = null;
    page.value = response.page ?? page.value;
    pageSize.value = response.page_size ?? pageSize.value;
    total.value = response.total ?? response.items.length;
    snapshotAt.value = response.snapshot_at ?? snapshotAt.value;
    initialized.value = true;
  };

  const acceptNextPage = (page: RequestRecordListPage, usedCursor: string) => {
    cursorChain.value.push(currentCursor.value);
    currentCursor.value = usedCursor;
    items.value = page.items;
    nextCursor.value = page.next_cursor;
  };

  const acceptPreviousPage = (page: RequestRecordListPage, cursor: string) => {
    cursorChain.value.pop();
    currentCursor.value = cursor;
    items.value = page.items;
    nextCursor.value = page.next_cursor;
  };

  const rememberScroll = (position: number) => {
    scrollPosition.value = Math.max(0, position);
  };

  const clearSession = () => {
    filters.value = { ...DEFAULT_RECORD_FILTERS };
    items.value = [];
    cursorChain.value = [];
    initialCursor.value = "";
    currentCursor.value = "";
    nextCursor.value = null;
    limit.value = 50;
    page.value = 1;
    pageSize.value = 50;
    total.value = 0;
    snapshotAt.value = null;
    scrollPosition.value = 0;
    querySignature.value = "";
    initialized.value = false;
  };

  return {
    filters,
    items,
    cursorChain,
    initialCursor,
    currentCursor,
    nextCursor,
    limit,
    page,
    pageSize,
    total,
    snapshotAt,
    scrollPosition,
    querySignature,
    initialized,
    startQuery,
    acceptFirstPage,
    acceptNextPage,
    acceptPreviousPage,
    acceptNumberedPage,
    rememberScroll,
    clearSession,
  };
});
