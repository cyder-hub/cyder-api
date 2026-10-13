import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { acceptAccountSubject, clearAccountSubject, currentAccountSubject } from "../src/services/accountScope.ts";
import { mayEnterManagementRoute } from "../src/router/management-permissions.ts";
import { RouteName } from "../src/router/route-names.ts";
import { createOperationsEventsState } from "../src/pages/operations/operationsEventsState.ts";
import { operationsDeliveryMeaning, operationsEventMilestones, operationsEvidenceLocation, operationsScopeLabel } from "../src/pages/operations/operationsEventsPresentation.ts";
import { OPERATIONS_LIFECYCLES, OPERATIONS_OBSERVATIONS, OPERATIONS_DELIVERY_CODES, OPERATIONS_DELIVERY_STATES, OPERATIONS_DELIVERY_PHASES, OPERATIONS_DELIVERY_OUTCOMES, OPERATIONS_REASONS } from "../src/services/types/operations.ts";
const subject = (role = "manager", user_id = 42) => ({ role, user_id, username: "fixture", nickname: "Fixture", is_enabled: true });
const setup = (role = "manager") => { clearAccountSubject(); acceptAccountSubject(subject(role)); };
const event = (id = "9223372036854775700", row_revision = 2) => ({ id, row_revision, version: 1, rule: "OWNER_FAILURE", scope: { type: "OWNER", owner: "REQUEST_EVIDENCE_PERSISTENCE" }, lifecycle: "ACTIVE", observation: "UNAVAILABLE", occurred_at_ms: 100, last_seen_ms: 200, terminal_at_ms: null, occurrences: "3", evidence: { affected_count: 3, window_start_ms: 100, window_end_ms: 200, sample_requests: [] }, silence: null, console_path: `/app/operations/events/${id}` });
const delivery = (patch = {}) => ({ id: "9001", event_id: event().id, channel: "SMTP", state: "PENDING", admission: { notification_id: "9001", queued: true, reason: null }, last_outcome: null, attempts: [], ...patch });
const empty = () => ({ items: [], next_cursor: null });
const deps = (patch = {}) => ({ subject: currentAccountSubject, list: async () => ({ items: [event()], next_cursor: null }), detail: async id => event(id), deliveries: async () => empty(), delivery: async () => delivery(), command: async (id, _action, input) => ({ event: event(id, input.expected_revision + 1), sequence: null, admissions: [] }), now: () => 1000, ...patch });
const deferred = () => { let resolve, reject; const promise = new Promise((a,b) => { resolve=a; reject=b; }); return { promise, resolve, reject }; };
const failure = (status, code) => ({ response: { status, data: { code } } });

test("events and direct incident links admit admin/manager and exclude User or disabled identities", async () => {
  for (const role of ["admin", "manager", "user"]) {
    setup(role); let calls = 0; const state = createOperationsEventsState(deps({ list: async () => { calls++; return empty(); } }));
    await state.loadList(); assert.equal(calls, role === "user" ? 0 : 1); assert.equal(state.canManage.value, role !== "user");
    for (const route of [RouteName.OperationsEvents, RouteName.OperationsEventDetail]) { assert.equal(mayEnterManagementRoute(subject(role), true, route), role !== "user"); assert.equal(mayEnterManagementRoute({ ...subject(role), is_enabled: false }, true, route), false); }
    state.dispose();
  }
});
test("stable cursors survive paging, retain filters and reset only when filters change", async () => {
  setup(); const queries = []; const state = createOperationsEventsState(deps({ list: async q => { queries.push(q); return { items: [event(q.cursor ? "8001" : "8002")], next_cursor: q.cursor ? null : "200:8002" }; } }));
  await state.applyFilters({ rule: "OWNER_FAILURE", lifecycle: "ACTIVE" }); await state.turnPage(1); assert.equal(state.pageIndex.value, 1); await state.turnPage(1); assert.equal(queries.length, 2);
  await state.turnPage(-1); assert.equal(queries[2].cursor, undefined); assert.equal(queries[1].cursor, "200:8002"); assert.ok(queries.every(q => q.limit === 50 && q.rule === "OWNER_FAILURE" && q.lifecycle === "ACTIVE"));
  await state.applyFilters({ rule: "COST_COMPLETENESS" }); assert.equal(state.pageIndex.value, 0); assert.equal(queries.at(-1).cursor, undefined); state.dispose();
});
test("destination cursor paging always binds to the selected incident", async () => {
  setup(); const queries = []; const state = createOperationsEventsState(deps({ deliveries: async q => { queries.push(q); return { items: [], next_cursor: q.cursor ? null : "100:1" }; } }));
  await state.openDetail(event().id); await state.turnPage(1,true); assert.equal(state.deliveryPageIndex.value, 1); await state.openDetail("8002"); assert.equal(state.deliveryPageIndex.value,0);
  assert.equal(queries[1].event_id,event().id); assert.equal(queries[1].cursor,"100:1"); assert.equal(queries[2].event_id,"8002"); assert.equal(queries[2].cursor,undefined); state.dispose();
});
test("late list, detail and delivery responses cannot overwrite a new selection", async () => {
  setup(); const first=deferred(), oldDelivery=deferred(); let signal; const state=createOperationsEventsState(deps({ detail: (id,s) => { if(id==="8001") { signal=s; return first.promise; } return Promise.resolve(event(id)); }, delivery: () => oldDelivery.promise }));
  const old=state.openDetail("8001"); await state.openDetail("8002"); first.resolve(event("8001")); await old; assert.equal(signal.aborted,true); assert.equal(state.detail.value.id,"8002");
  const request=state.openDelivery("9001"); await state.openDetail("8003"); oldDelivery.resolve(delivery({ event_id:"8002" })); await request; assert.equal(state.deliveryDetail.value,null); state.dispose();
});
test("silence freezes string identity and CAS, applies to all targets and preserves lifecycle", async () => {
  setup(); const writes=[]; const state=createOperationsEventsState(deps({ command:async(id,action,input) => { writes.push({id,action,input}); return { event:{...event(id,3),silence:{until_ms:input.until_ms,reason:input.reason}},sequence:null,admissions:[] }; } }));
  await state.openDetail(event().id); await state.command("silence","INVESTIGATION",3600000);
  assert.deepEqual(writes,[{id:event().id,action:"silence",input:{expected_revision:2,reason:"INVESTIGATION",until_ms:3601000}}]); assert.equal(state.detail.value.lifecycle,"ACTIVE"); assert.equal(state.detail.value.observation,"UNAVAILABLE"); state.dispose();
});
test("silenced resend displays suppressed admissions without claiming delivery or recovery", async () => {
  setup(); const current={...event(),silence:{until_ms:900000,reason:"INVESTIGATION"}}; const state=createOperationsEventsState(deps({detail:async()=>current,command:async()=>({event:current,sequence:"9",admissions:[{notification_id:"10",queued:false,reason:"SILENCED"}]})}));
  await state.openDetail(event().id); await state.command("resend","RECEIVER_REPAIR"); assert.equal(state.receipt.value.admissions[0].queued,false); assert.equal(state.detail.value.lifecycle,"ACTIVE"); state.dispose();
});
test("closed events reject manual actions; invalid reasons and unbounded silence never dispatch", async () => {
  setup(); let writes=0; const state=createOperationsEventsState(deps({ command:async()=>{writes++;return{};} })); await state.openDetail(event().id);
  for(const duration of [0,-1,86400001,1.5]) await state.command("silence","INVESTIGATION",duration);
  await state.command("resend","INVENTED"); await state.command("unsilence"); state.detail.value.lifecycle="CLOSED_BY_CONFIGURATION"; await state.command("resend","INVESTIGATION"); assert.equal(writes,0); state.dispose();
});
test("CAS conflict blocks commands and only a deliberate read can unblock", async () => {
  setup(); let writes=0; const state=createOperationsEventsState(deps({ command:async()=>{writes++;throw failure(409,1750);} })); await state.openDetail(event().id); await state.command("resend","INVESTIGATION"); await state.command("resend","INVESTIGATION"); await state.loadDetail();
  assert.equal(writes,1); assert.equal(state.blocked.value,true); assert.equal(state.commandError.value,"conflict"); await state.loadDetail(true); assert.equal(writes,1); assert.equal(state.blocked.value,false); state.dispose();
});
test("lost and unknown write responses never retry or replay through polling or read-back", async () => {
  for(const cause of [new Error("private body"),failure(503,1752),failure(500,0)]) {setup();let writes=0;const state=createOperationsEventsState(deps({command:async()=>{writes++;throw cause;}}));await state.openDetail(event().id);await state.command("resend","INVESTIGATION");await state.command("resend","INVESTIGATION");await state.loadDetail();assert.equal(state.blocked.value,true);assert.equal(state.commandError.value,"writeUnknown");await state.loadDetail(true);assert.equal(writes,1);state.dispose();}
});
test("known unavailable and audit denial stay distinct from uncertain writes", async () => {
  for(const [cause,label] of [[failure(503,1751),"unavailable"],[failure(403,102),"denied"]]) {setup();const state=createOperationsEventsState(deps({command:async()=>{throw cause;}}));await state.openDetail(event().id);await state.command("resend","INVESTIGATION");assert.equal(state.commandError.value,label);assert.equal(state.blocked.value,false);state.dispose();}
});
test("commands are mutually exclusive and pending account results cannot restore old data", async () => {
  setup();const result=deferred();let writes=0,signal;const state=createOperationsEventsState(deps({command:(_id,_action,_input,s)=>{writes++;signal=s;return result.promise;}}));await state.openDetail(event().id);const pending=state.command("resend","INVESTIGATION");await state.command("silence","INVESTIGATION",1000);await state.openDetail("8002");assert.equal(writes,1);assert.equal(state.selectedId.value,event().id);
  acceptAccountSubject(subject("manager",77));assert.equal(signal.aborted,true);result.resolve({event:event(),sequence:"9",admissions:[]});await pending;assert.equal(state.detail.value,null);assert.equal(state.receipt.value,null);assert.equal(state.writing.value,false);state.dispose();
});
test("same-subject Access refresh preserves reads; role change aborts and clears them", async () => {
  setup();const result=deferred();let signal;const state=createOperationsEventsState(deps({list:(_q,s)=>{signal=s;return result.promise;}}));const pending=state.loadList();acceptAccountSubject({...subject(),nickname:"updated"});assert.equal(signal.aborted,false);acceptAccountSubject(subject("user"));assert.equal(signal.aborted,true);result.resolve({items:[event()],next_cursor:null});await pending;assert.deepEqual(state.page.value.items,[]);state.dispose();
});
test("manual reads prevent reentry and virtual time never schedules business polling", async (t) => {
  setup();const scheduled=new Map();let seq=0,reads=0,writes=0;const read=deferred();const state=createOperationsEventsState(deps({list:()=>{reads++;return read.promise;},command:async()=>{writes++;return{};},schedule:(cb,ms)=>{assert.equal(ms,15000);scheduled.set(++seq,cb);return seq;},cancel:id=>scheduled.delete(id)}));
  t.mock.timers.enable({apis:["setTimeout","setInterval"]});
  const pending=state.loadList();await state.loadList();assert.equal(reads,1);
  t.mock.timers.tick(60000);assert.equal(reads,1);assert.equal(scheduled.size,0);
  read.resolve(empty());await pending;t.mock.timers.tick(60000);assert.equal(reads,1);assert.equal(writes,0);
  await state.loadList();assert.equal(reads,2);state.dispose();assert.equal(scheduled.size,0);t.mock.timers.reset();
});

test("detail refresh waits for both reads and duplicates cannot add a second round",async()=>{
  setup();let detailPending=null,deliveryPending=null,detailReads=0,deliveryReads=0;
  const state=createOperationsEventsState(deps({detail:async()=>{detailReads++;return detailPending?detailPending.promise:event();},deliveries:async()=>{deliveryReads++;return deliveryPending?deliveryPending.promise:empty();}}));
  await state.openDetail(event().id);detailPending=deferred();deliveryPending=deferred();
  const refreshing=state.refreshDetail();await state.refreshDetail();assert.equal(detailReads,2);assert.equal(deliveryReads,2);
  detailPending.resolve(event());await Promise.resolve();assert.equal(state.deliveriesLoading.value,true);
  deliveryPending.resolve(empty());await refreshing;assert.equal(state.detailLoading.value,false);assert.equal(state.deliveriesLoading.value,false);state.dispose();
});
test("incident timeline preserves unknown observation, recovery and configuration closure facts", () => {
  const current=event();assert.deepEqual(operationsEventMilestones(current).map(m=>m.kind),["occurred","lastSeen"]);assert.equal(current.lifecycle,"ACTIVE");assert.equal(current.observation,"UNAVAILABLE");
  for(const [lifecycle,kind] of [["RECOVERED","recovered"],["CLOSED_BY_CONFIGURATION","closed"]])assert.deepEqual(operationsEventMilestones({...current,lifecycle,terminal_at_ms:300}).at(-1),{kind,at:300});
});
test("delivery meaning distinguishes relay acceptance, rejection and possible duplicates", () => {
  assert.equal(operationsDeliveryMeaning(delivery({state:"ACCEPTED"})),"relayAccepted");assert.equal(operationsDeliveryMeaning(delivery({state:"ACCEPTED",channel:"WEBHOOK"})),"webhookAccepted");
  assert.equal(operationsDeliveryMeaning(delivery({state:"ACCEPTED",attempts:[{result:{outcome:"UNKNOWN"}}]})),"possiblyDuplicate");assert.equal(operationsDeliveryMeaning(delivery({state:"RETRY_PENDING",last_outcome:"UNKNOWN"})),"possiblyDuplicate");assert.equal(operationsDeliveryMeaning(delivery({state:"FAILED"})),"failed");assert.equal(operationsDeliveryMeaning(delivery({admission:{queued:false,reason:"SILENCED"}})),"notQueued");
});
test("request evidence links remain permission-bound; scope labels use business names", () => {
  const uuid="11111111-1111-4111-8111-111111111111";assert.deepEqual(operationsEvidenceLocation(uuid,subject()),{name:RouteName.Record,query:{request_id:uuid,record_tab:"overview"}});assert.equal(operationsEvidenceLocation(uuid,subject("user")),null);assert.equal(operationsEvidenceLocation("arbitrary/private/path",subject()),null);
  const labels=k=>k;assert.match(operationsScopeLabel({type:"SERVICE",provider_id:"8001",channel_api:"responses",operation:"CONVERSATION",response_mode:"STREAMING"},labels,{"8001":"Named provider"}),/^Named provider/);assert.equal(operationsScopeLabel({type:"CREDENTIAL",credential_id:"8002"},labels),"operationsEvents.savedCredential");
});
test("both languages label every fixed lifecycle, observation, reason and delivery code", () => {
  for(const locale of ["en","zh"]) {const m=JSON.parse(readFileSync(new URL(`../src/i18n/locales/${locale}/messages.json`,import.meta.url))).operationsEvents;for(const [group,values] of [["lifecycles",OPERATIONS_LIFECYCLES],["observations",OPERATIONS_OBSERVATIONS],["reasons",OPERATIONS_REASONS],["deliveryStates",OPERATIONS_DELIVERY_STATES],["phases",OPERATIONS_DELIVERY_PHASES],["outcomes",OPERATIONS_DELIVERY_OUTCOMES],["codes",OPERATIONS_DELIVERY_CODES]])for(const value of values)assert.equal(typeof m[group][value],"string",`${locale}/${group}/${value}`);assert.ok(m.meanings.relayAccepted);assert.ok(m.meanings.possiblyDuplicate);assert.ok(m.errors.denied);}
});
