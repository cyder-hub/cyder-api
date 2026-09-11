import test from "node:test";
import assert from "node:assert/strict";
import { createPinia, setActivePinia } from "pinia";

import { useRequestRecordStore } from "../src/store/requestRecordStore.ts";
import { DEFAULT_RECORD_FILTERS } from "../src/pages/record/composables/useRecordQuery.ts";

const item = (request_id) => ({ identity: { request_id } });

test("RequestRecord store moves between opaque cursor pages and retains scroll", () => {
  setActivePinia(createPinia());
  const store = useRequestRecordStore();
  store.startQuery(DEFAULT_RECORD_FILTERS, "", 50, "signature-a");
  store.acceptFirstPage({ items: [item("a")], next_cursor: "cursor-a" });
  store.rememberScroll(640);
  store.acceptNextPage(
    { items: [item("b")], next_cursor: "cursor-b" },
    "cursor-a",
  );

  assert.deepEqual(store.items.map((entry) => entry.identity.request_id), ["b"]);
  assert.deepEqual(store.cursorChain, [""]);
  assert.equal(store.nextCursor, "cursor-b");
  assert.equal(store.scrollPosition, 640);
  store.acceptPreviousPage({ items: [item("a")], next_cursor: "cursor-a" }, "");
  assert.deepEqual(store.items.map((entry) => entry.identity.request_id), ["a"]);
  assert.deepEqual(store.cursorChain, []);
});

test("filter changes clear the previous cursor chain and cached rows", () => {
  setActivePinia(createPinia());
  const store = useRequestRecordStore();
  store.startQuery(DEFAULT_RECORD_FILTERS, "cursor-old", 50, "old");
  store.acceptFirstPage({ items: [item("old")], next_cursor: "next-old" });

  const filters = { ...DEFAULT_RECORD_FILTERS, status: "ERROR" };
  store.startQuery(filters, "", 50, "new");
  assert.deepEqual(store.items, []);
  assert.deepEqual(store.cursorChain, []);
  assert.equal(store.nextCursor, null);
  assert.equal(store.scrollPosition, 0);
});
