import test from "node:test";
import assert from "node:assert/strict";
import { createLatestRequest } from "../src/composables/latestRequest.ts";
import { createRecordHistoryOptions } from "../src/pages/record/composables/recordHistoryOptions.ts";
import {DEFAULT_RECORD_FILTERS} from "../src/pages/record/composables/useRecordQuery.ts";
import { synchronizeMaintenanceRange } from "../src/composables/costMaintenanceRange.ts";
const deferred = () => { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; };
const flush = () => new Promise(resolve=>setImmediate(resolve));
const scope = end => ({...DEFAULT_RECORD_FILTERS,received_at_from:"1000",received_at_to:String(end)});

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

test("User and Key options share context and two slots; more uses the submitted search and cutoff",async()=>{
  const calls=[],context=deferred();let active=0,maximum=0;
  const controller=createRecordHistoryOptions({generation:()=>1,blocked:()=>false,context:()=>{active++;maximum=Math.max(maximum,active);return context.promise.finally(()=>active--);},
    options:(input,signal)=>{const work=deferred();active++;maximum=Math.max(maximum,active);calls.push({input,signal,work});return work.promise.finally(()=>active--);}});
  controller.scope(scope(10000));controller.open("USER","  saved  ");controller.open("KEY");assert.equal(active,1);
  context.resolve({timezone:"Asia/Shanghai",server_time_ms:10000});await flush();assert.equal(calls.length,2);assert.equal(maximum,2);
  calls[0].work.resolve({total:"100",items:[{id:"9007199254740993",name:"retained name"}]});calls[1].work.resolve({total:"1",items:[]});await flush();
  controller.open("USER","unsubmitted",true);await flush();assert.equal(calls[2].input.search,"saved");assert.equal(calls[2].input.page.offset,1);assert.equal(calls[2].input.as_of_ms,10000);
  assert.equal(calls[2].input.time.start_offset_seconds,28800);assert.equal(calls[2].input.kind,"USER");
  calls[2].work.resolve({total:"100",items:[{id:"9007199254740993",name:"retained name"},{id:"2",name:"two"}]});await flush();assert.equal(controller.state.USER.data.items.length,2);
  controller.pause();controller.resume();await flush();assert.equal(calls.length,3,"completed option pages are not refreshed");controller.clear();
});
test("history scope replacement and account changes reject uncancellable option pages",async()=>{
  let generation=1;const calls=[];
  const controller=createRecordHistoryOptions({generation:()=>generation,blocked:()=>false,context:async()=>({timezone:"UTC",server_time_ms:20000}),options:(input,signal)=>{const work=deferred();calls.push({input,signal,work});return work.promise;}});
  controller.scope(scope(10000));controller.open("KEY");await flush();controller.scope(scope(20000));controller.open("KEY");await flush();
  assert.equal(calls[0].signal.aborted,true);calls[0].work.resolve({total:"1",items:[{id:"1",name:"old scope"}]});await flush();assert.equal(controller.state.KEY.data,null);
  generation++;controller.clear();calls[1].work.resolve({total:"1",items:[{id:"2",name:"old account"}]});await flush();assert.equal(controller.state.KEY.data,null);assert.equal(controller.state.KEY.status,"idle");
});

test("maintenance follows the statistics range until the operator edits either endpoint", () => {
  const initial = {start:"initial start",end:"initial end"}, next = {start:"next start",end:"next end"};
  assert.deepEqual(synchronizeMaintenanceRange({...initial},initial,next),next);
  const edited = {start:"operator start",end:initial.end};
  assert.deepEqual(synchronizeMaintenanceRange(edited,initial,next),edited);
  assert.deepEqual(synchronizeMaintenanceRange(edited,next,{start:"later",end:"later end"}),edited);
});


test("record selector retries an ordinary context failure with its current Key scope", async () => {
  let contexts=0;const reads=[];
  const controller=createRecordHistoryOptions({generation:()=>1,blocked:()=>false,
    context:async()=>{if(++contexts===1)throw {response:{status:409,data:{msg:"read conflict"}}};return {timezone:"UTC",server_time_ms:20000};},
    options:async input=>{reads.push(input);return {total:"1",items:[{id:"9007199254740993",name:"current Key"}]};}});
  controller.scope(scope(10000));controller.open("KEY");await flush();
  assert.equal(controller.state.KEY.status,"failure");assert.equal(controller.state.KEY.issue.reason,"UNAVAILABLE");
  controller.retry("KEY");await flush();assert.equal(contexts,2);assert.equal(reads.length,1);
  assert.equal(reads[0].kind,"KEY");assert.equal(controller.state.KEY.data.items[0].id,"9007199254740993");
  controller.clear();
});
