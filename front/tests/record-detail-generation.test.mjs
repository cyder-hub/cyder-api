import test from "node:test";
import assert from "node:assert/strict";
import { useRecordDetail } from "../src/pages/record/composables/useRecordDetail.ts";

const deferred = () => { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; };
test("record switch and reset fence late history identity and errors", async () => {
  const pending = new Map();
  const state = useRecordDetail(key => key, { getRequestRecordDetail: id => { const item = deferred(); pending.set(id, item); return item.promise; } });
  const first = state.load("old"); const second = state.load("new");
  const current = { request_id: "new", api_key_mask: "captured-new" };
  pending.get("new").resolve(current); await second;
  pending.get("old").resolve({ request_id: "old", api_key_mask: "captured-old" }); await first;
  assert.deepEqual(state.record.value, current); assert.equal(state.loading.value, false);
  const third = state.load("late"); state.reset(); pending.get("late").reject(new Error("late failure")); await third;
  assert.equal(state.record.value, null); assert.equal(state.error.value, null); assert.equal(state.activeRequestId.value, "");
});
