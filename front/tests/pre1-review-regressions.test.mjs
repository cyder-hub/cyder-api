import test from "node:test";
import assert from "node:assert/strict";
import { createLatestRequest } from "../src/composables/latestRequest.ts";
import { createOperationsHistoryOptionsState } from "../src/composables/operationsHistoryOptionsState.ts";
import { synchronizeMaintenanceRange } from "../src/composables/costMaintenanceRange.ts";
const deferred = () => { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; };
const flush = async () => { await Promise.resolve(); await Promise.resolve(); };
const scope = end => ({kind:"PROVIDER",range:{start_ms:1,end_ms:end},filters:{},view:"REQUEST",grouping:"PHYSICAL",metric:"COST"});

test("request generations reject old successes, failures and finalizers even if transport ignores abort", async () => {
  const requests = createLatestRequest(); let value, error, loading;
  async function load(work) {
    const request = requests.begin(); loading = true;
    try { const result = await work.promise; if (request.current()) value = result; }
    catch (cause) { if (request.current()) error = cause; }
    finally { if (request.current()) loading = false; }
    return request.signal;
  }
  const old = deferred(), latest = deferred();
  const a = load(old), b = load(latest);
  old.resolve("old window"); assert.equal((await a).aborted, true); assert.equal(value, undefined); assert.equal(loading, true);
  latest.resolve("latest window"); await b; assert.equal(value, "latest window"); assert.equal(loading, false);
  const failure = deferred(), pending = deferred(); const c = load(failure), d = load(pending);
  failure.reject(new Error("stale failure")); await c; assert.equal(error, undefined); assert.equal(loading, true);
  requests.dispose(); pending.resolve("unmounted"); await d; assert.equal(value, "latest window");
  assert.equal(requests.begin().signal.aborted, true);
});

test("history options retain names and pagination through refresh and moving snapshot ends", async () => {
  const calls = [];
  const state = createOperationsHistoryOptionsState(async request => { calls.push(request); return {items:[{id:String(calls.length),name:"retained name"}],offset:request.page.offset,total:100}; }, () => "failed");
  state.updateScope(scope(10), "TODAY", false); await flush();
  await state.load(false); assert.equal(calls.length, 2); assert.equal(state.items.value.length, 2);
  const next = state.next.value;
  state.updateScope(scope(11), "TODAY", true); state.updateScope(scope(12), "TODAY", false); await flush();
  assert.equal(calls.length, 2); assert.equal(state.items.value[0].name, "retained name"); assert.equal(state.next.value, next);
  state.updateScope(scope(20), "OTHER_RANGE", true); assert.deepEqual(state.items.value, []); assert.equal(calls.length, 2);
  state.updateScope(scope(21), "OTHER_RANGE", false); await flush();
  assert.equal(calls.length, 3); assert.equal(calls.at(-1).range.end_ms, 21); state.dispose();
});

test("history scope replacement and unmount discard late option pages", async () => {
  const a = deferred(), b = deferred(); let count = 0;
  const state = createOperationsHistoryOptionsState(() => ++count === 1 ? a.promise : b.promise, () => "failed");
  state.updateScope(scope(10), "old", false); state.updateScope(scope(20), "new", false);
  a.resolve({items:[{id:"old",name:"old"}],offset:0,total:1}); await flush(); assert.deepEqual(state.items.value, []); assert.equal(state.loading.value, true);
  state.dispose(); b.resolve({items:[{id:"new",name:"new"}],offset:0,total:1}); await flush(); assert.deepEqual(state.items.value, []);
});

test("maintenance follows the statistics range until the operator edits either endpoint", () => {
  const initial = {start:"initial start",end:"initial end"}, next = {start:"next start",end:"next end"};
  assert.deepEqual(synchronizeMaintenanceRange({...initial},initial,next),next);
  const edited = {start:"operator start",end:initial.end};
  assert.deepEqual(synchronizeMaintenanceRange(edited,initial,next),edited);
  assert.deepEqual(synchronizeMaintenanceRange(edited,next,{start:"later",end:"later end"}),edited);
});
