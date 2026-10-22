import test from "node:test";
import assert from "node:assert/strict";

import {
  createStatisticsQueryState,
  decodeStatisticsSelection,
  encodeStatisticsSelection,
} from "../src/composables/statisticsQueryState.ts";
import {
  formatIntegerString,
  formatPicoAmountString,
  formatRatioPercent,
  picosToChartNumber,
} from "../src/utils/exactAmounts.ts";
import {
  moneyDisplayState, moneyTrendSeries, requestTrendSeries, tokenTrendSeries,
  ttftTrendSeries, exactMoneyTooltip,
  formatAverageMs, tokenValueState,
} from "../src/utils/statisticsPresentation.ts";

const DAY = 86_400_000;
const settle = () => new Promise((resolve) => setImmediate(resolve));
const deferred = () => {
  let resolve;
  let reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
};
const page = (range, marker = "page") => ({
  page: "USAGE", timezone: "Asia/Shanghai", snapshot_ms: range.end_ms,
  current:{range,trend:[]}, granularity: "FIVE_MINUTE", models: {items:[{name:marker}]},
});

function fixture(overrides = {}) {
  let now = DAY - 2_000;
  let visible = true;
  let visibilityListener = null;
  let intervalListener = null;
  const calls = { context: 0, resolve: [], usage: [], home: 0, url: [], cleared: 0 };
  const deps = {
    now: () => now,
    isVisible: () => visible,
    subscribeVisibility(listener) { visibilityListener = listener; return () => { visibilityListener = null; }; },
    setInterval(listener, ms) { assert.equal(ms, 5_000); intervalListener = listener; return 1; },
    clearInterval(handle) { assert.equal(handle, 1); intervalListener = null; calls.cleared++; },
    async fetchContext() { calls.context++; return { timezone:"Asia/Shanghai",operations_definition:{statistics_epoch:3,quality_version:1,histogram_version:1} }; },
    async resolveRange(selection) {
      calls.resolve.push({ selection, now });
      const range = selection.kind === "CUSTOM"
        ? { start_ms: 1_000, end_ms: 2_000 }
        : { start_ms: Math.floor(now / DAY) * DAY, end_ms: now };
      return { timezone: "Asia/Shanghai", snapshot_ms: now, range, granularity: "FIVE_MINUTE", point_count: 1 };
    },
    async queryHome() { calls.home++; return page({ start_ms: 0, end_ms: now }); },
    async queryUsage(payload) { calls.usage.push(payload); return page(payload.range ?? {start_ms:Math.floor(now/DAY)*DAY,end_ms:now}, String(calls.usage.length)); },
    onAppliedChange(selection) { calls.url.push(encodeStatisticsSelection(selection, "USAGE").toString()); },
    ...overrides,
  };
  return {
    deps, calls,
    setNow(value) { now = value; },
    setVisible(value) { visible = value; visibilityListener?.(); },
    tick() { intervalListener?.(); },
    listenerCount() { return visibilityListener ? 1 : 0; },
  };
}

test("applied URL selection round-trips without browser timezone or draft values", () => {
  const selection = {
    time: {
      kind: "CUSTOM", start_local: "2026-11-01T01:30:00", end_local: "2026-11-01T02:00:00",
      start_offset_seconds: -14_400, end_offset_seconds: -18_000,
    },
    filters:{physical_model_id:"91",provider_id:"2",user_id:"7",api_key_id:"9223372036854775807",protocol:"ANTHROPIC"},
    includeUsageDetails:false,metric:"WALLET_DEBIT",view:"REQUEST",grouping:"LOGICAL",order:"MONEY",modelPage:{limit:50,offset:0},
  };
  const encoded = encodeStatisticsSelection(selection, "USAGE").toString();
  assert.deepEqual(decodeStatisticsSelection(encoded, "USAGE"), selection);
  assert.equal(encoded.includes("st_user=7"), true);
  assert.equal(decodeStatisticsSelection("st_api_key=7", "USAGE").filters.user_id, undefined);
  assert.equal(encoded.includes("timezone"), false);
  const invalid = decodeStatisticsSelection("st_model=0&st_provider=2&st_metric=WALLET_DEBIT&st_preset=INVALID", "HOME");
  assert.equal(invalid.metric, "VALUATION");
  assert.deepEqual(invalid.filters, {});
  assert.deepEqual(invalid.time, { kind: "PRESET", preset: "TODAY" });
  const exclusive = decodeStatisticsSelection("st_model=91&st_provider=2", "USAGE");
  assert.equal(exclusive.filters.physical_model_id,"91");
  assert.equal(exclusive.filters.provider_id,"2");
});

test("virtual ticks never reload; explicit refresh resolves the current application day", async () => {
  const f = fixture();
  const state = createStatisticsQueryState("USAGE", f.deps);
  state.start();
  await settle();
  assert.equal(f.calls.context, 1);
  assert.equal(f.calls.usage[0].preset,"TODAY");
  assert.equal(f.calls.usage[0].range,undefined);
  assert.deepEqual(state.snapshot().data.current.range,{start_ms:0,end_ms:DAY-2_000});
  f.setNow(DAY + 3_000);
  f.tick();
  await settle();
  assert.equal(f.calls.usage.length,1);
  await state.refresh();
  assert.equal(f.calls.usage[1].preset,"TODAY");
  assert.deepEqual(state.snapshot().data.current.range,{start_ms:DAY,end_ms:DAY+3_000});
  assert.equal(f.calls.resolve.length,0,"calendar presets are resolved once by the page API");
  assert.equal(state.snapshot().data.models.items[0].name, "2");
  state.stop();
  assert.equal(f.listenerCount(), 0);
  assert.equal(f.calls.cleared, 0);
});

test("hidden pages cancel reads and visibility restoration never refreshes business data", async () => {
  const f = fixture();
  const state = createStatisticsQueryState("USAGE", f.deps);
  state.start();
  await settle();
  f.setVisible(false);
  f.tick();
  await settle();
  assert.equal(f.calls.usage.length, 1);
  f.setVisible(true);
  await settle();
  assert.equal(f.calls.usage.length,1);
  await state.refresh();
  assert.equal(f.calls.usage.length, 2);
  state.stop();
  f.tick();
  await settle();
  assert.equal(f.calls.usage.length, 2);
  assert.equal(f.listenerCount(), 0);
});

test("identical in-flight home loads coalesce and visibility cancellation prevents stale publication", async () => {
  const pending = [];
  const f = fixture({
    queryHome(metric, signal) {
      const next = deferred();
      pending.push({ metric, signal, ...next });
      return next.promise;
    },
  });
  const state = createStatisticsQueryState("HOME", f.deps);
  state.start();
  await settle();
  void state.refresh();
  await settle();
  assert.equal(pending.length, 1);
  assert.equal(pending[0].metric.metric, "VALUATION");
  f.setVisible(false);
  assert.equal(pending[0].signal.aborted, true);
  pending[0].resolve(page({ start_ms: 0, end_ms: DAY }, "stale"));
  await settle();
  assert.equal(state.snapshot().data, null);
  f.setVisible(true);
  await settle();
  assert.equal(pending.length,1);
  void state.refresh();await settle();
  assert.equal(pending.length, 2);
  pending[1].resolve(page({ start_ms: 0, end_ms: DAY }, "fresh"));
  await settle();
  assert.equal(state.snapshot().data.models.items[0].name, "fresh");
  state.stop();
});

test("filter changes abort stale work and never apply the custom draft", async () => {
  const pending = [];
  const f = fixture({
    queryUsage(payload, signal) {
      const next = deferred();
      pending.push({ payload, signal, ...next });
      return next.promise;
    },
  });
  const state = createStatisticsQueryState("USAGE", f.deps);
  state.start();
  await settle();
  assert.equal(pending.length, 1);
  state.setCustomDraft({ start_local: "2026-01-01T00:00:00", end_local: "2026-01-02T00:00:00" });
  state.setFilters({ physical_model_id:"10" });
  await settle();
  assert.equal(pending.length, 2);
  assert.equal(pending[0].signal.aborted, true);
  assert.equal(pending[1].payload.filters.physical_model_id,"10");
  assert.deepEqual(state.snapshot().applied.time, { kind: "PRESET", preset: "TODAY" });
  pending[1].resolve(page({start_ms:0,end_ms:DAY},"new"));
  await settle();
  pending[0].resolve(page({start_ms:0,end_ms:DAY},"old"));
  await settle();
  assert.equal(state.snapshot().data.models.items[0].name, "new");
  assert.equal(f.calls.url.length, 1);
  assert.equal(f.calls.url[0].includes("st_start"), false);
  state.stop();
});

test("custom dates commit only after backend resolution, and fixed periods do not poll", async () => {
  const f = fixture();
  const state = createStatisticsQueryState("USAGE", f.deps);
  state.start();
  await settle();
  state.setCustomDraft({ start_local: "2026-01-01T00:00:00", end_local: "2026-01-02T00:00:00" });
  assert.equal(state.snapshot().applied.time.kind, "PRESET");
  assert.equal(f.calls.url.length, 0);
  assert.equal(await state.applyCustom(), true);
  assert.equal(state.snapshot().applied.time.kind, "CUSTOM");
  assert.equal(state.snapshot().data.current.range.end_ms, 2_000);
  assert.equal(f.calls.url.length, 1);
  const count = f.calls.usage.length;
  f.tick();
  await settle();
  assert.equal(f.calls.usage.length, count);
  state.setPreset("YESTERDAY");
  await settle();
  const previousCount = f.calls.usage.length;
  f.tick();
  await settle();
  assert.equal(f.calls.usage.length, previousCount);
  state.stop();
});

test("invalid custom time leaves the applied range in place and exposes DST offsets", async () => {
  const fieldError = { field: "start_local", reason: "AMBIGUOUS_LOCAL_DATETIME", allowed_offsets_seconds: [-14_400, -18_000] };
  const f = fixture({
    async resolveRange(selection) {
      if (selection.kind === "CUSTOM") {
        throw { response: { data: { fields: [fieldError] } } };
      }
      return { timezone: "UTC", snapshot_ms: DAY, range: { start_ms: 0, end_ms: DAY }, granularity: "FIVE_MINUTE", point_count: 1 };
    },
  });
  const state = createStatisticsQueryState("USAGE", f.deps);
  state.start();
  await settle();
  state.setCustomDraft({ start_local: "2026-11-01T01:30:00", end_local: "2026-11-01T02:00:00" });
  assert.equal(await state.applyCustom(), false);
  assert.deepEqual(state.snapshot().fieldErrors, [fieldError]);
  assert.equal(state.snapshot().applied.time.kind, "PRESET");
  assert.equal(f.calls.url.length, 0);
  state.stop();
});

test("exact money and ratio text retain values above Number safe integer; chart conversion is separate", () => {
  assert.equal(formatPicoAmountString("90071992547409931234567890", "USD"), "USD 90071992547409.93123456789");
  assert.equal(formatPicoAmountString("0", "EUR"), "EUR 0.00");
  assert.equal(formatIntegerString("9007199254740993", "en-US"), "9,007,199,254,740,993");
  assert.equal(formatRatioPercent("50", "100"), "50.0%");
  assert.equal(formatRatioPercent("0", "0"), null);
  assert.equal(picosToChartNumber(null), null);
  assert.equal(picosToChartNumber("1000000000000"), 1);
});

test("chart series leave unknown gaps and keep exact money for tooltips", () => {
  const unknown = { known_sum: "0", known_samples: 0, unknown_samples: 1 };
  const zero = { known_sum: "0", known_samples: "1", unknown_samples: "0" };
  const known = { known_sum: "9007199254740993", known_samples: 1, unknown_samples: 0 };
  const money={source_picos:{},known_usd_picos:"90071992547409931234567890",usd_value_picos:null,known_usd_components:0,complete:false};
  const trend=[
    {totals:{requests:{total:1,success:0,error:1,cancelled:0},usage:{input_tokens:unknown,cache_read_input_tokens:known,output_tokens:zero},valuation:money,quality:{ttft:{sum_ms:"0",valid_samples:0}}}},
    {totals:{requests:{total:0,success:0,error:0,cancelled:0},usage:{input_tokens:zero,cache_read_input_tokens:zero,output_tokens:zero},valuation:{...money,usd_value_picos:"0",complete:true},quality:{ttft:{sum_ms:"0",valid_samples:1}}}},
  ];
  assert.deepEqual(moneyTrendSeries(trend), [null, 0]);
  assert.deepEqual(tokenTrendSeries(trend).input, [null, 0]);
  assert.deepEqual(requestTrendSeries(trend).failure, [1, 0]);
  assert.deepEqual(ttftTrendSeries(trend), [null, 0]);
  assert.equal(exactMoneyTooltip(money), "USD 90071992547409.93123456789");
  assert.equal(moneyDisplayState(money), "UNKNOWN");
  assert.equal(moneyDisplayState({ ...money, known_usd_components: 1 }), "PARTIAL");
  assert.equal(moneyDisplayState({ ...money, complete: true }), "COMPLETE");
  assert.equal(formatAverageMs("1", 2), "0.5");
  assert.equal(formatAverageMs("0", 0), null);
});

test("token display keeps unknown-only and mixed samples distinct from zero", () => {
  const unknown = { known_sum: "0", known_samples: 0, unknown_samples: 1 };
  const known = { known_sum: "42", known_samples: 1, unknown_samples: 0 };
  const zero = { known_sum: "0", known_samples: 1, unknown_samples: 0 };
  assert.deepEqual(tokenValueState("0", [unknown]), { known: null, partial: false });
  assert.deepEqual(tokenValueState("42", [known, unknown]), { known: "42", partial: true });
  assert.deepEqual(tokenValueState("0", [zero]), { known: "0", partial: false });
  assert.deepEqual(tokenValueState("0", [unknown, zero]), { known: "0", partial: true });
});

test("view, model page and all historical identities remain conjunctive without number conversion", async () => {
  const f=fixture(); const state=createStatisticsQueryState("USAGE",f.deps);
  state.start(); await settle();
  state.setFilters({provider_id:"9223372036854775807",physical_model_id:"9007199254740993",primary_model_id:"6",api_key_id:"7",logical_model_id:"8",user_id:"9",source:"FORMAL_DIAGNOSTIC",response_mode:"STREAMING",failure_category:"UPSTREAM_TIMEOUT",channel_api:"chat_completions"});
  await settle();const filters={...state.snapshot().applied.filters};
  state.setModelPage({limit:100,offset:100});await settle();
  state.setGrouping("LOGICAL");await settle();assert.deepEqual(state.snapshot().applied.filters,filters);assert.equal(state.snapshot().applied.modelPage.offset,0);
  state.setView("COMPONENT");await settle();assert.deepEqual(state.snapshot().applied.filters,filters);
  state.setMetric("WALLET_DEBIT");await settle();assert.equal(state.snapshot().applied.metric,"WALLET_DEBIT");
  const selection=state.snapshot().applied;assert.deepEqual(decodeStatisticsSelection(encodeStatisticsSelection(selection,"USAGE").toString(),"USAGE"),selection);
  const payload=f.calls.usage.at(-1);assert.equal(payload.filters.physical_model_id,"9007199254740993");assert.equal(payload.filters.provider_id,"9223372036854775807");assert.equal(payload.view,"COMPONENT");assert.equal(payload.grouping,"LOGICAL");assert.deepEqual(payload.expected_definition,{statistics_epoch:3,quality_version:1,histogram_version:1});
  state.stop();
});

test("definition conflict invalidates only query metadata and an explicit refresh reloads it", async () => {
  let attempt=0;const f=fixture({async queryUsage(payload){if(++attempt===1)throw {response:{data:{symbol:"STATISTICS_DEFINITION_CONFLICT",definition:{statistics_epoch:3,quality_version:1,histogram_version:1}}}};return page({start_ms:0,end_ms:DAY},"fresh-definition");}});
  const state=createStatisticsQueryState("USAGE",f.deps);state.start();await settle();assert.equal(state.snapshot().phase,"ERROR");assert.equal(state.snapshot().context,null);assert.equal(f.calls.context,1);
  await state.refresh(true);assert.equal(f.calls.context,2);assert.equal(state.snapshot().data.models.items[0].name,"fresh-definition");assert.equal(state.snapshot().phase,"READY");state.stop();
});

test("a synchronous query failure releases the owner and allows an explicit retry",async()=>{
  let attempts=0;const f=fixture({queryUsage(){if(++attempts===2)throw new Error("local failure");return Promise.resolve(page({start_ms:0,end_ms:DAY}));}});
  const state=createStatisticsQueryState("USAGE",f.deps);state.start();await settle();
  await state.refresh();assert.equal(state.snapshot().phase,"ERROR");assert.equal(state.snapshot().refreshing,false);
  await state.refresh();assert.equal(attempts,3);assert.equal(state.snapshot().phase,"READY");state.stop();
});

test("page measurement links the real query and finishes after state publication", async () => {
  const phases=[];
  const f=fixture({
    beginMeasurement() { phases.push("begin"); return { parent_id:"operation-id",
      ready() { phases.push("processing"); }, finish(outcome) { phases.push(outcome); } }; },
    async queryUsage(input,signal,parent) { assert.equal(parent,"operation-id");
      assert.equal(signal.aborted,false); phases.push("http"); return page({start_ms:0,end_ms:DAY}); },
  });
  const state=createStatisticsQueryState("USAGE",f.deps);
  const unsubscribe=state.subscribe(next=> { if(next.phase==="READY" && !next.refreshing) phases.push("published"); });
  state.start(); await settle();
  assert.deepEqual(phases,["begin","http","processing","published","SUCCESS"]);
  unsubscribe();state.stop();
});
