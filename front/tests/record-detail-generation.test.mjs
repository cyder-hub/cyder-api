import test from "node:test";
import assert from "node:assert/strict";
import { effectScope } from "vue";
import { useRecordDiagnostics } from "../src/pages/record/composables/useRecordDiagnostics.ts";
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


test("detail scope disposal aborts the actual request and fences late receipts", async () => {
  const scope=effectScope();const pending=deferred();let signal,calls=0;
  const state=scope.run(()=>useRecordDetail(key=>key,{getRequestRecordDetail:(_id, input)=>{signal=input;++calls;return pending.promise;}}));
  const work=state.load("old-user-request");scope.stop();assert.equal(signal.aborted,true);
  pending.resolve({request_id:"old-user-request"});await work;
  assert.equal(state.record.value,null);assert.equal(state.error.value,null);assert.equal(state.loading.value,false);
  await state.load("after-disposal");assert.equal(calls,1);
});

test("diagnostic switch and cancellation keep old success and errors outside the current request", async () => {
  const queue=new Map();const signals=new Map();
  const state=useRecordDiagnostics(key=>key,{getRequestRecordDiagnostics:(id,signal)=>{const item=deferred();queue.set(id,item);signals.set(id,signal);return item.promise;}});
  const old=state.load("old");const fresh=state.load("new");assert.equal(signals.get("old").aborted,true);
  const current={request_id:"new",transform:{request:{events:[]},response:{events:[]}}};
  queue.get("new").resolve(current);await fresh;queue.get("old").resolve({request_id:"old"});await old;
  assert.deepEqual(state.facts.value,current);
  state.cancel();assert.deepEqual(state.facts.value,current,"leaving the tab preserves an already delivered fact");
  const late=state.load("late");state.cancel();assert.equal(signals.get("late").aborted,true);
  queue.get("late").reject(new Error("old failure"));await late;
  assert.equal(state.error.value,null);assert.equal(state.loading.value,false);
});

test("diagnostic component disposal and new identity scope cannot share facts or dispatch again", async () => {
  const scope=effectScope();const pending=deferred();let signal,calls=0;
  const old=scope.run(()=>useRecordDiagnostics(key=>key,{getRequestRecordDiagnostics:(_id,input)=>{++calls;signal=input;return pending.promise;}}));
  const work=old.load("old-user");scope.stop();assert.equal(signal.aborted,true);
  const nextScope=effectScope();const next=nextScope.run(()=>useRecordDiagnostics(key=>key,{getRequestRecordDiagnostics:async(id)=>({request_id:id})}));
  assert.equal(next.facts.value,null);await next.load("new-user");
  pending.resolve({request_id:"old-user"});await work;await old.load("forbidden-after-unmount");
  assert.equal(calls,1);assert.equal(old.facts.value,null);assert.equal(old.activeRequestId.value,"");assert.equal(next.facts.value.request_id,"new-user");nextScope.stop();
});

test("active diagnostic failure remains retryable and reset never presents it as a historical gap", async () => {
  let calls=0;
  const state=useRecordDiagnostics(key=>key,{getRequestRecordDiagnostics:async(id)=>{if(++calls===1)throw new Error("read unavailable");return {request_id:id,transform:{request:{availability:"UNAVAILABLE",unavailable_reason:"MISSING_SAVED_DIAGNOSTIC",events:[]}}};}});
  await state.load("saved22");assert.equal(state.facts.value,null);assert.equal(state.error.value,"read unavailable");
  await state.retry();assert.equal(state.error.value,null);assert.equal(state.facts.value.transform.request.availability,"UNAVAILABLE");
  state.reset();assert.equal(state.facts.value,null);assert.equal(state.activeRequestId.value,"");assert.equal(state.loading.value,false);
});
