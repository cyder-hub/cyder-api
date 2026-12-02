import test from "node:test";
import assert from "node:assert/strict";
import { createAdminStatisticsState } from "../src/composables/adminStatisticsBlocks.ts";
import { defaultAdminQuery, encodeAdminQuery, parseAdminQuery, adminCustomTime } from "../src/composables/adminStatisticsQuery.ts";

const tick = () => new Promise(resolve => setImmediate(resolve));
function pending() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }
const plan = (anchor = 10000, previous = { start_ms: 0, end_ms: 2000 }) => ({ selection: { kind: "PRESET", preset: "LAST_SEVEN_DAYS" }, timezone: "UTC", as_of_ms: anchor, current: { start_ms: 2000, end_ms: anchor }, previous, current_buckets: [], granularity: "HOUR", adjustments: {} });
function harness(raw = {}) {
  let generation = 1, blocked = false, active = 0, maximum = 0;
  const calls = [], urls = [], measurements = [];
  const read = kind => (input, signal, parent) => {
    const work = pending(); active++; maximum = Math.max(maximum, active);
    calls.push({ kind, input, signal, parent, work });
    return work.promise.finally(() => active--);
  };
  const controller = createAdminStatisticsState({ generation: () => generation, blocked: () => blocked,
    context: (signal, parent) => read("context")({}, signal, parent), resolve: read("resolve"),
    current: read("current"), previous: read("previous"), models: read("models"), analysis: read("analysis"), options: read("options"),
    writeUrl: (query, mode) => urls.push({ query, mode }),
    beginMeasurement: () => { const events = [], parent_id = `round-${measurements.length}`; measurements.push({ events, parent_id }); return { parent_id, ready: () => events.push("ready"), finish: value => events.push(value) }; },
  });
  controller.restoreUrl(raw, true);
  return { controller, calls, urls, measurements, of: kind => calls.filter(call => call.kind === kind), max: () => maximum, block: value => { blocked = value; }, generation: () => ++generation };
}
async function resolve(h, value = plan()) {
  h.of("context").at(-1).work.resolve({ timezone: "UTC", server_time_ms: value.as_of_ms }); await tick();
  h.of("resolve").at(-1).work.resolve(value); await tick();
}
async function finish(h) {
  h.of("current").at(-1).work.resolve({ id: "current" });
  h.of("models").at(-1).work.resolve({ total: "1", items: [] }); await tick();
  h.of("previous").at(-1)?.work.resolve({ id: "previous" }); await tick();
}

test("closed management URLs retain relative type and exact IDs without retired controls or anchors", () => {
  const full = { st_time: "CUSTOM", st_start: "2026-11-01T01:30:00", st_end: "2026-11-01T01:30:00", st_start_offset: "-14400", st_end_offset: "-18000", st_user: "9223372036854775807", st_api_key: "9007199254740993", st_provider: "1", st_model: "2", st_primary: "3", st_logical: "4", st_view: "COMPONENT", st_grouping: "LOGICAL", st_order: "WALLET", st_direction: "ASC", st_limit: "20", st_offset: "40", st_operation: "CONVERSATION", st_source: "UNKNOWN", st_response_mode: "STREAMING", st_protocol: "RESPONSES", st_status: "ERROR", st_channel_api: "responses", st_failure: "NETWORK" };
  assert.deepEqual(encodeAdminQuery(parseAdminQuery(full)), full);
  assert.deepEqual(parseAdminQuery({ st_preset: "THIS_WEEK", st_user: "01", st_model: "9223372036854775808", st_view: ["COMPONENT"], st_limit: "5", st_order: "MONEY", st_time: "ABSOLUTE", st_from_ms: "0", st_to_ms: "1000", st_metric: "COST", st_usage_details: "true", as_of_ms: "9" }), defaultAdminQuery());
  assert.deepEqual(encodeAdminQuery(parseAdminQuery("?st_user=1&st_user=2&st_time=PRESET&st_preset=LAST_YEAR")), { st_time: "PRESET", st_preset: "LAST_YEAR" });
  assert.equal(adminCustomTime({ kind: "CUSTOM", start_local: "2026-02-30T00:00:00", end_local: "2026-03-01T00:00:00" }), null);
  assert.equal(adminCustomTime({ kind: "CUSTOM", start_local: "2026-01-01T00:00:00.001", end_local: "2026-01-02T00:00:00" }), null);
});
test("blocks use two slots and independent results; table and analysis reads keep the round anchor", async () => {
  const h = harness(); assert.deepEqual(h.calls.map(c => c.kind), ["context"]);
  await resolve(h);
  assert.deepEqual(h.calls.map(c => c.kind), ["context", "resolve", "current", "models"]);
  h.of("current")[0].work.reject({ response: { status: 503, data: { code: 1002 } } }); await tick();
  assert.equal(h.of("previous").length, 1, "previous is independent of current failure");
  h.of("models")[0].work.resolve({ total: "1", items: [] }); h.of("previous")[0].work.resolve({ id: "previous" }); await tick();
  assert.equal(h.controller.state.current.issue.reason, "BUSY");
  assert.deepEqual(h.measurements[0].events, ["ready", "FAILURE"]);
  h.controller.resume(); await tick(); assert.equal(h.of("current").length, 1, "terminal failure does not retry on visibility");
  h.controller.retry("current"); assert.equal(h.of("current").at(-1).input.as_of_ms, 10000);
  h.of("current").at(-1).work.resolve({ id: "retry" }); await tick();
  h.controller.table({ grouping: "PHYSICAL", direction: "ASC", page: { limit: 20, offset: 20 } });
  assert.equal(h.of("resolve").length, 1); assert.equal(h.of("current").length, 2);
  assert.equal(h.of("models").at(-1).input.as_of_ms, 10000);
  h.of("models").at(-1).work.resolve({ total: "50", items: [] }); await tick();
  h.controller.expand(true); assert.equal(h.of("analysis").length, 1);
  h.of("analysis")[0].work.resolve({ quality: {} }); await tick();
  h.controller.expand(false); h.controller.expand(true); assert.equal(h.of("analysis").length, 1);
  assert.equal(h.max(), 2);
});
test("custom has no previous and discrete controls never submit a custom draft", async () => {
  const h = harness({ st_time: "CUSTOM", st_start: "2026-01-01T00:00:00", st_end: "2026-01-02T00:00:00" });
  await resolve(h, plan(10000, null)); await finish(h);
  assert.equal(h.of("previous").length, 0); assert.equal(h.controller.state.previous.status, "unavailable");
  h.controller.customDraft({ start_local: "2026-02-01T00:00:00", end_local: "draft" });
  h.controller.business({ filters: { operation: "IMAGE_GENERATION" } }); await tick();
  assert.equal(h.of("resolve").at(-1).input.time.start_local, "2026-01-01T00:00:00");
  assert.equal(await h.controller.applyCustom(), false);
  h.controller.clear();
});
test("hidden cancels only unfinished reads, resume retains successful data and fixed anchor", async () => {
  const h = harness(); await resolve(h);
  h.of("current")[0].work.resolve({ id: "complete" }); await tick();
  const oldModels = h.of("models")[0], oldPrevious = h.of("previous")[0];
  h.block(true); h.controller.pause(); assert.ok(oldModels.signal.aborted && oldPrevious.signal.aborted);
  h.block(false); h.controller.resume();
  assert.equal(h.of("models").length, 1, "aborting a transport does not release its slot early");
  oldModels.work.resolve({ total: "1", id: "late" }); oldPrevious.work.resolve({ id: "late" }); await tick();
  assert.equal(h.of("current").length, 1); assert.equal(h.of("resolve").length, 1);
  assert.equal(h.controller.state.current.data.id, "complete"); assert.equal(h.controller.state.models.data, null);
  h.of("models").at(-1).work.resolve({ total: "1", id: "resumed" }); h.of("previous").at(-1).work.resolve({ id: "resumed" }); await tick();
  h.controller.pause(); h.controller.resume(); await tick();
  assert.equal(h.of("models").length, 2); assert.equal(h.max(), 2);
});
test("business changes clear old values, reject late responses, and retain the two-slot fence", async () => {
  const h = harness(); await resolve(h);
  h.controller.business({ filters: { user_id: "9007199254740993" }, view: "COMPONENT" }); await tick();
  assert.equal(h.controller.state.current.data, null); assert.ok(h.of("current")[0].signal.aborted);
  h.of("current")[0].work.resolve({ id: "wrong-user" }); h.of("models")[0].work.resolve({ total: "999" }); await tick();
  h.of("resolve").at(-1).work.resolve(plan(20000)); await tick();
  const current = h.of("current").at(-1);
  assert.equal(current.input.as_of_ms, 20000); assert.equal(current.input.filters.user_id, "9007199254740993");
  assert.equal(current.input.view, "COMPONENT"); assert.equal(h.controller.state.current.data, null);
  h.generation(); h.controller.clear(); current.work.resolve({ id: "old-account" }); h.of("models").at(-1).work.resolve({ total: "0" }); await tick();
  assert.equal(h.controller.state.current.data, null); assert.deepEqual(h.controller.query(), defaultAdminQuery());
  assert.equal(h.max(), 2);
});
test("option pagination uses the submitted search and invalidates with business conditions", async () => {
  const h = harness(); await resolve(h); await finish(h);
  h.controller.openOptions("KEY", "  submitted  ");
  h.of("options")[0].work.resolve({ total: "50", items: [{ id: "1", name: "one" }, { id: "2", name: "two" }] }); await tick();
  h.controller.openOptions("KEY", "unsubmitted draft", true);
  const more = h.of("options").at(-1);
  assert.equal(more.input.search, "submitted"); assert.equal(more.input.page.offset, 2); assert.equal(more.input.as_of_ms, 10000);
  more.work.resolve({ total: "50", items: [{ id: "2", name: "two" }, { id: "3", name: "three" }] }); await tick();
  assert.deepEqual(h.controller.state.options.KEY.data.items.map(v => v.id), ["1", "2", "3"]);
  h.controller.business({ filters: { provider_id: "4" } });
  assert.equal(h.controller.state.options.KEY.data, null);
  h.controller.closeOptions("KEY"); h.controller.clear();
});
test("ordinary context failure allows explicit retry and a native response without format metadata", async () => {
  const h = harness(); h.of("context")[0].work.reject({ response: { status: 409, data: { msg: "request conflict" } } }); await tick();
  assert.equal(h.controller.state.context.issue.reason, "UNAVAILABLE");
  h.controller.resume(); await tick(); assert.equal(h.of("context").length, 1);
  h.controller.retry("context"); assert.equal(h.of("context").length, 2);
  await resolve(h); await finish(h);
  assert.equal(h.controller.state.current.status, "success");
  assert.equal(h.of("resolve").length, 1);
});
test("custom submission waits for server validation and leaves invalid DST selections correctable", async () => {
  const h=harness();await resolve(h);await finish(h);
  h.controller.customDraft({start_local:"2026-11-01T01:30:00",end_local:"2026-11-01T02:30:00"});
  let completed=false;const submitted=h.controller.applyCustom().then(value=>{completed=true;return value;});await tick();
  assert.equal(completed,false);
  h.of("resolve").at(-1).work.reject({response:{status:400,data:{fields:[{field:"start_local",reason:"AMBIGUOUS_LOCAL_TIME",allowed_offsets_seconds:[-14400,-18000]}]}}});
  assert.equal(await submitted,false);assert.equal(h.controller.state.resolution.issue.fields[0].allowed_offsets_seconds[1],-18000);
  assert.equal(h.of("current").length,1,"invalid resolution starts no fact reads");
  h.controller.customDraft({start_offset_seconds:-18000});const corrected=h.controller.applyCustom();await tick();
  assert.equal(h.of("resolve").at(-1).input.time.start_offset_seconds,-18000);
  h.of("resolve").at(-1).work.resolve(plan(20000,null));assert.equal(await corrected,true);await tick();
  assert.equal(h.of("previous").length,1,"custom never starts an additional previous read");h.controller.clear();
});
test("provider child preview is scoped without changing the applied filters and survives pagination", async () => {
  const h=harness({st_provider:"1",st_model:"2"});await resolve(h);await finish(h);
  h.controller.openOptions("PHYSICAL","child",false,{provider_id:"3",physical_model_id:undefined});
  const first=h.of("options").at(-1);assert.equal(first.input.filters.provider_id,"3");assert.equal(first.input.filters.physical_model_id,undefined);
  assert.equal(h.controller.query().filters.provider_id,"1");assert.equal(h.of("current").length,1);
  first.work.resolve({total:"21",items:[{id:"4",name:"four"}]});await tick();
  h.controller.openOptions("PHYSICAL","unsubmitted",true,{provider_id:"99"});
  const more=h.of("options").at(-1);assert.equal(more.input.filters.provider_id,"3");assert.equal(more.input.search,"child");
  h.controller.openOptions("PHYSICAL","",false,{provider_id:"5",physical_model_id:undefined});assert.equal(more.signal.aborted,true);
  more.work.resolve({total:"21",items:[{id:"100",name:"stale"}]});await tick();assert.equal(h.controller.state.options.PHYSICAL.data,null);
  h.of("options").at(-1).work.resolve({total:"1",items:[{id:"6",name:"six"}]});await tick();assert.equal(h.controller.state.options.PHYSICAL.data.items[0].id,"6");h.controller.clear();
});
test("an out-of-range model page corrects only that block and preserves the anchor", async () => {
  const h = harness({ st_offset: "1000" }); await resolve(h);
  h.of("models")[0].work.resolve({ total: "2", items: [] }); await tick();
  assert.equal(h.controller.query().page.offset, 0);
  assert.equal(h.of("models")[1].input.page.offset, 0);
  assert.equal(h.of("models")[1].input.as_of_ms, 10000);
  assert.equal(h.of("current").length, 1); assert.equal(h.of("resolve").length, 1);
  h.of("models")[1].work.resolve({ total: "2", items: [] }); h.of("current")[0].work.resolve({}); await tick();
  h.of("previous")[0].work.resolve({}); await tick();
  assert.equal(h.controller.state.models.status, "success");
  assert.equal(h.urls.at(-1).mode, "replace");
});


test("native statistics block inputs retain one anchor, exact IDs and independent request shapes", async () => {
  const h = harness({st_user:"9007199254740993"}); await resolve(h); await finish(h);
  h.controller.expand(true); h.controller.openOptions("KEY", "current");
  const analysis = h.of("analysis").at(-1), options = h.of("options").at(-1);
  for (const kind of ["current", "previous", "models", "analysis", "options"]) {
    const request = h.of(kind).at(-1).input;
    assert.equal(request.as_of_ms,10000);assert.equal(request.filters.user_id,"9007199254740993");
    assert.equal(request.time.preset,"LAST_SEVEN_DAYS");
  }
  assert.deepEqual(Object.keys(h.of("current")[0].input).sort(),["as_of_ms","filters","time","view"]);
  assert.equal(h.of("models")[0].input.grouping,"PROVIDER");assert.equal(options.input.kind,"KEY");
  analysis.work.resolve({quality:{}});options.work.resolve({total:"0",items:[]});await tick();h.controller.clear();
});
