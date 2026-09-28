import test from "node:test";
import assert from "node:assert/strict";
import { createPinia, setActivePinia } from "pinia";

import { useRequestRecordStore } from "../src/store/requestRecordStore.ts";
import { DEFAULT_RECORD_FILTERS, mergeRecordFiltersIntoQuery, parseRecordRouteState, recordListRouteMatches } from "../src/pages/record/composables/useRecordQuery.ts";
import { useRecordList } from "../src/pages/record/composables/useRecordList.ts";

const item = (request_id) => ({ identity: { request_id } });

test("legacy Key route state cannot become a User filter", () => {
  assert.equal(parseRecordRouteState({ api_key_id: "91" }).filters.user_id, "");
  assert.equal(parseRecordRouteState({ user_id: "11", api_key_id: "91" }).filters.user_id, "11");
  assert.equal(recordListRouteMatches({ api_key_id: "91" }, DEFAULT_RECORD_FILTERS), false);
  assert.equal(mergeRecordFiltersIntoQuery({ api_key_id: "91" }, DEFAULT_RECORD_FILTERS).api_key_id, undefined);
});

test("RequestRecord store accepts stable numbered pages and retains scroll", () => {
  setActivePinia(createPinia());
  const store = useRequestRecordStore();
  store.startQuery(DEFAULT_RECORD_FILTERS, "", 50, "signature-a");
  store.acceptNumberedPage({
    items: [item("a")],
    next_cursor: null,
    page: 1,
    page_size: 50,
    total: 120,
    snapshot_at: 1234,
  });
  store.rememberScroll(640);
  store.acceptNumberedPage({
    items: [item("b")],
    next_cursor: null,
    page: 2,
    page_size: 50,
    total: 120,
    snapshot_at: 1234,
  });

  assert.deepEqual(store.items.map((entry) => entry.identity.request_id), ["b"]);
  assert.equal(store.page, 2);
  assert.equal(store.total, 120);
  assert.equal(store.snapshotAt, 1234);
  assert.equal(store.scrollPosition, 640);
});

test("filter changes clear the previous numbered snapshot and cached rows", () => {
  setActivePinia(createPinia());
  const store = useRequestRecordStore();
  store.startQuery(DEFAULT_RECORD_FILTERS, "cursor-old", 50, "old");
  store.acceptNumberedPage({ items: [item("old")], next_cursor: null, page: 3, page_size: 50, total: 130, snapshot_at: 9000 });

  const filters = { ...DEFAULT_RECORD_FILTERS, status: "ERROR" };
  store.startQuery(filters, "", 50, "new");
  assert.deepEqual(store.items, []);
  assert.deepEqual(store.cursorChain, []);
  assert.equal(store.nextCursor, null);
  assert.equal(store.page, 1);
  assert.equal(store.total, 0);
  assert.equal(store.snapshotAt, null);
  assert.equal(store.scrollPosition, 0);
});

test("numbered page navigation reuses the server snapshot and active filters", async () => {
  setActivePinia(createPinia());
  const calls = [];
  const list = useRecordList((key) => key, {
    async getRequestRecordList(params) {
      calls.push(params);
      return {
        items: [item(`page-${params.page}`)],
        next_cursor: null,
        page: params.page,
        page_size: params.page_size,
        total: 75,
        snapshot_at: 5678,
      };
    },
  });
  const filters = { ...DEFAULT_RECORD_FILTERS, status: "ERROR", user_id: "9" };

  await list.loadFirst(filters, "", 50);
  await list.loadPage(2);

  assert.equal(calls.length, 2);
  assert.deepEqual(
    calls.map(({ page, page_size, snapshot_at, status, user_id }) => ({
      page,
      page_size,
      snapshot_at,
      status,
      user_id,
    })),
    [
      { page: 1, page_size: 50, snapshot_at: undefined, status: "ERROR", user_id: 9 },
      { page: 2, page_size: 50, snapshot_at: 5678, status: "ERROR", user_id: 9 },
    ],
  );
  assert.equal(list.currentPage.value, 2);
  assert.equal(list.total.value, 75);
});
