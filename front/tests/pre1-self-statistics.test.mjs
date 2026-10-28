import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { statisticsTimestamp, statisticsTrendTooltip } from "../src/pages/account-statistics/statisticsPresentation.ts";
import { recordFiltersFromQuery } from "../src/pages/account-record/recordState.ts";
import { createSelfAnalysisState } from "../src/pages/account-statistics/statisticsBlocks.ts";
import { defaultAnalysisQuery, encodeAnalysisQuery, parseAnalysisQuery, personalCustomDates } from "../src/pages/account-statistics/statisticsQuery.ts";
import { analysisComparison, analysisTrendSeries, analysisUtcOffset } from "../src/pages/account-statistics/analysisPresentation.ts";

const quantity = (sum = "0", known = 0, unknown = 0) => ({ known_sum: sum, known_samples: String(known), unknown_samples: String(unknown) });
function pending() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }

test("statistics timestamps use the query timezone and fixed calendar format without a zone suffix", () => {
  const instant = Date.parse("2026-10-26T16:04:09Z");
  assert.equal(statisticsTimestamp(instant, "UTC"), "2026-10-26 16:04:09");
  assert.equal(statisticsTimestamp(instant, "Asia/Shanghai"), "2026-10-27 00:04:09");
  assert.equal(statisticsTimestamp(instant, "Asia/Shanghai", true), "2026-10-27");
  assert.equal(statisticsTimestamp(instant, "UTC", true), "2026-10-26");
  assert.equal(statisticsTimestamp(Date.parse("2026-11-01T05:30:00Z"), "America/New_York"), "2026-11-01 01:30:00");
  assert.equal(statisticsTimestamp(Date.parse("2026-11-01T06:30:00Z"), "America/New_York"), "2026-11-01 01:30:00");
  assert.equal(statisticsTimestamp(NaN, "UTC"), "/");
});

test("trend tooltip escapes HTML while preserving one exact value and matching color per metric", () => {
  const tooltip = statisticsTrendTooltip("2026-10-27 00:04:09", [{ label: '<img src=x onerror="alert(1)"> & \'tokens\'', value: "9,007,199,254,740,993", color: "#2563eb" }, { label: "Output tokens", value: "0", color: 'red; background:url("<bad>")' }], "UTC+08:00 & <scope>");
  assert.ok(tooltip.includes("2026-10-27 00:04:09"));
  assert.equal(tooltip.split("9,007,199,254,740,993").length, 2);
  assert.ok(tooltip.includes('data-self-trend-color="#2563eb"'));
  assert.ok(tooltip.includes('data-self-trend-color="#6b7280"'));
  assert.ok(tooltip.includes("UTC+08:00 &amp; &lt;scope&gt;"));
  assert.ok(tooltip.includes("&lt;img src=x onerror=&quot;alert(1)&quot;&gt; &amp; &#39;tokens&#39;"));
  assert.ok(!tooltip.includes("<img")); assert.ok(!tooltip.includes("url("));
});

test("record URL boundary rejects ownership, malformed IDs, duplicate values and inverted time", () => {
  assert.deepEqual(recordFiltersFromQuery({ user_id: "9", owner: "9", api_key_id: "9223372036854775808", model_id: "01", logical_model_id: ["1", "2"], operation: "OTHER", received_at_from: "2000", received_at_to: "1000" }), {});
});

test("personal statistics route and services use the shared authenticated account boundary", async () => {
  const root = new URL("../", import.meta.url), read = (path) => readFile(new URL(path, root), "utf8");
  const [service, view, router, nav] = await Promise.all([read("src/services/selfStatistics.ts"), read("src/pages/account-statistics/SelfStatisticsPage.vue"), read("src/router/index.ts"), read("src/router/nav-items.ts")]);
  assert.match(service, /\/api\/me\/statistics\/current/); assert.match(service, /\/api\/me\/statistics\/context/); assert.doesNotMatch(service, /\/api\/admin|fetch\(/);
  assert.match(router, /path: "statistics"[\s\S]*?name: RouteName.SelfStatistics/); assert.match(nav, /RouteName.SelfStatistics/);
  assert.match(view, /onAccountScopeChange\(clearScope\)/); assert.match(view, /generation: currentAccountGeneration/); assert.match(view, /connectNulls: false/); assert.match(view, /<SelfStatisticsModels/);
  assert.doesNotMatch(view, /zeroFilledSeries|getSelfUsageStatistics|createInitialRead/);
  assert.doesNotMatch(view, /<button|<select|type="date"|type="datetime-local"|user_id/);
});


const settleBlocks = () => new Promise(resolve => setImmediate(resolve));
const resolvedTime = (as_of_ms = 10000, previous = { start_ms: 1000, end_ms: 2000 }) => ({ time: { kind: "PRESET", preset: "LAST_SEVEN_DAYS" }, timezone: "UTC", as_of_ms, current: { start_ms: 2000, end_ms: as_of_ms }, previous, previous_unavailable: previous ? null : "BEFORE_EPOCH", granularity: "HOUR", adjustments: {} });
function analysisHarness(raw = {}) {
  let generation = 1, blocked = false, active = 0, maximum = 0;
  const calls = [], measurements = [], urls = [];
  const data = kind => (input, signal, parent) => {
    const work = pending();
    if (kind !== "resolve") { active++; maximum = Math.max(maximum, active); }
    calls.push({ kind, input, signal, parent, work });
    return work.promise.finally(() => { if (kind !== "resolve") active--; });
  };
  const controller = createSelfAnalysisState({ generation: () => generation, blocked: () => blocked,
    resolve: data("resolve"), current: data("current"), previous: data("previous"), models: data("models"), keys: data("keys"),
    modelOptions: (search, offset, signal, parent) => data("options")({ search, offset }, signal, parent),
    writeUrl: (query, mode) => urls.push({ query, mode }),
    beginMeasurement: () => { const events = [], parent_id = `round-${measurements.length}`; measurements.push({ events, parent_id }); return { parent_id, ready: () => events.push("ready"), finish: outcome => events.push(outcome) }; },
  });
  controller.restoreUrl(raw, true);
  return { controller, calls, measurements, urls, of: kind => calls.filter(call => call.kind === kind), max: () => maximum, active: () => active,
    generation: () => ++generation, block: value => { blocked = value; } };
}
async function resolveAnalysis(h, value = resolvedTime()) { h.of("resolve").at(-1).work.resolve(value); await settleBlocks(); }
async function finishAnalysis(h) {
  h.of("current").at(-1).work.resolve({ id: "current" });
  h.of("models").at(-1).work.resolve({ id: "models" }); await settleBlocks();
  if (h.of("previous").at(-1)) h.of("previous").at(-1).work.resolve({ id: "previous" });
  await settleBlocks();
}

test("personal URL whitelist round trips controls, defaults unsafe values and rejects long/invalid calendars", () => {
  const full = { preset: "CUSTOM", from: "2026-10-01", to: "2026-10-31", model_kind: "LOGICAL", model_id: "9223372036854775807", api_key_id: "9007199254740993", operation: "EMBEDDING", group: "LOGICAL", sort: "TOTAL_TOKENS", page: "8" };
  assert.deepEqual(encodeAnalysisQuery(parseAnalysisQuery(full)), full);
  assert.deepEqual(encodeAnalysisQuery(parseAnalysisQuery({ ...full, preset: ["TODAY"], model_kind: ["LOGICAL"], model_id: "-1", api_key_id: "9223372036854775808", operation: "SQL", chart: ["WALLET"], group: ["LOGICAL"], sort: ["TOTAL_TOKENS"], page: "99999999999999999", as_of_ms: "1", user_id: "4", provider_id: "5", token: "secret" })), {});
  assert.deepEqual(parseAnalysisQuery({}), defaultAnalysisQuery());
  assert.deepEqual(encodeAnalysisQuery(parseAnalysisQuery({ chart: "WALLET" })), {}, "all charts are shown, so retired chart URL state is ignored");
  for (const [from, to] of [["2026-02-29", "2026-03-01"], ["2026-10-01", "2026-11-01"], ["2026-10-02", "2026-10-01"], ["1969-12-31", "1970-01-01"], [["2026-10-01"], "2026-10-31"]]) {
    assert.equal(personalCustomDates(from, to), null);
    assert.deepEqual(encodeAnalysisQuery(parseAnalysisQuery({ preset: "CUSTOM", from, to })), {});
  }
  assert.equal(personalCustomDates("2024-02-29", "2024-03-01").kind, "CUSTOM");
});

test("analysis resolves once, starts current and models together, then previous under two slots and one PAGE", async () => {
  const h = analysisHarness();
  assert.deepEqual(h.calls.map(call => call.kind), ["resolve"]);
  await resolveAnalysis(h);
  assert.deepEqual(h.calls.map(call => call.kind), ["resolve", "current", "models"]);
  h.of("current")[0].work.resolve({ id: "core" }); await settleBlocks();
  assert.deepEqual(h.calls.map(call => call.kind), ["resolve", "current", "models", "previous"]);
  assert.deepEqual(h.measurements[0].events, [], "core rendering alone cannot complete PAGE");
  h.of("previous")[0].work.resolve({ id: "comparison" }); await settleBlocks();
  assert.deepEqual(h.measurements[0].events, []);
  h.of("models")[0].work.resolve({ id: "table" }); await settleBlocks();
  assert.deepEqual(h.measurements[0].events, ["ready", "SUCCESS"]);
  assert.equal(h.max(), 2);
  assert.ok(h.calls.every(call => call.parent === "round-0"));
  assert.ok(h.calls.slice(1).every(call => call.input.as_of_ms === 10000));
  h.controller.resume(); await settleBlocks(); assert.equal(h.calls.length, 4, "completed reads never refresh on focus");
});

test("current failure completes PAGE after models and local recovery adds previous at the same anchor", async () => {
  const h = analysisHarness(); await resolveAnalysis(h);
  h.of("current")[0].work.reject({ code: 1427 }); await settleBlocks();
  assert.equal(h.controller.state.current.reason, "TIMEOUT");
  assert.equal(h.controller.state.previous.status, "dependency"); assert.equal(h.of("previous").length, 0);
  assert.deepEqual(h.measurements[0].events, []);
  h.of("models")[0].work.resolve({ id: "usable" }); await settleBlocks();
  assert.deepEqual(h.measurements[0].events, ["ready", "FAILURE"]);
  h.controller.resume(); await settleBlocks(); assert.equal(h.of("current").length, 1, "failure waits for explicit recovery");
  h.controller.retry("current"); assert.equal(h.of("models").length, 1);
  h.of("current")[1].work.resolve({ id: "recovered" }); await settleBlocks();
  assert.equal(h.of("previous")[0].input.as_of_ms, 10000);
  h.of("previous")[0].work.reject({ code: 1426 }); await settleBlocks();
  assert.equal(h.controller.state.current.data.id, "recovered");
  assert.equal(h.controller.state.models.data.id, "usable");
  h.controller.retry("previous"); h.of("previous")[1].work.resolve({ id: "recovered comparison" }); await settleBlocks();
  assert.equal(h.of("resolve").length, 1); assert.equal(h.measurements.length, 1);
  assert.deepEqual(h.measurements[0].events, ["ready", "FAILURE"]);
  assert.ok(h.calls.every(call => call.parent === "round-0"));
});

test("no comparison range makes no previous read; models failure keeps current and retries alone", async () => {
  const h = analysisHarness(); await resolveAnalysis(h, resolvedTime(10000, null));
  h.of("current")[0].work.resolve({ id: "retained core" }); h.of("models")[0].work.reject(new Error("table")); await settleBlocks();
  assert.equal(h.controller.state.previous.status, "unavailable"); assert.equal(h.of("previous").length, 0);
  assert.deepEqual(h.measurements[0].events, ["ready", "FAILURE"]);
  h.controller.retry("models"); h.of("models")[1].work.resolve({ id: "recovered table" }); await settleBlocks();
  assert.equal(h.of("current").length, 1); assert.equal(h.controller.state.current.data.id, "retained core");
});

test("URL table history preserves anchor while business history starts a new server round and page one", async () => {
  const h = analysisHarness({ api_key_id: "7", page: "3" }); await resolveAnalysis(h); await finishAnalysis(h);
  assert.equal(h.of("models")[0].input.page.offset, 100);
  h.controller.table("LOGICAL", "WALLET_DEBIT", 2);
  assert.equal(h.urls.at(-1).mode, "push");
  assert.equal(h.of("models").length, 2); assert.equal(h.controller.state.models.data, null);
  assert.equal(h.controller.state.current.data.id, "current");
  assert.equal(h.of("models")[1].input.as_of_ms, 10000);
  assert.deepEqual(h.of("models")[1].input.filters, { api_key_id: "7" });
  h.of("models")[1].work.resolve({ id: "logical" }); await settleBlocks();
  h.controller.restoreUrl({ api_key_id: "7", chart: "TOKENS", page: "3" });
  assert.equal(h.of("models").length, 3); assert.equal(h.of("current").length, 1); assert.equal(h.of("resolve").length, 1);
  h.of("models")[2].work.resolve({ id: "back" }); await settleBlocks();
  h.controller.restoreUrl({ api_key_id: "7", page: "3" }); assert.equal(h.of("models").length, 3, "retired chart state has no effect on data reads");
  h.controller.restoreUrl({ preset: "TODAY", api_key_id: "8", page: "9" });
  assert.equal(h.controller.query().page, 1); assert.equal(h.controller.state.current.data, null); assert.equal(h.controller.state.previous.data, null);
  assert.equal(h.controller.state.models.data, null); assert.equal(h.of("resolve").length, 2);
  assert.equal(h.urls.at(-1).query.page, undefined);
  await resolveAnalysis(h, resolvedTime(20000));
  assert.equal(h.of("current")[1].input.as_of_ms, 20000); assert.equal(h.of("models")[3].input.page.offset, 0);
  assert.equal(h.measurements.length, 2); assert.ok(!JSON.stringify(h.urls).includes("as_of_ms"));
  h.controller.pause();
  h.of("current")[1].work.resolve({}); h.of("models")[3].work.resolve({}); await settleBlocks();
});

test("new business filters clear all fact results immediately and reject late responses without exceeding two live reads", async () => {
  const h = analysisHarness(); await resolveAnalysis(h);
  const old = h.calls.slice(1);
  h.controller.business({ kind: "PRESET", preset: "TODAY" }, { model: { kind: "LOGICAL", id: "9" }, api_key_id: "7" });
  assert.ok(old.every(call => call.signal.aborted));
  await resolveAnalysis(h, resolvedTime(20000));
  assert.equal(h.of("current").length, 1, "aborted transports still settling keep their slots");
  old.forEach(call => call.work.resolve({ id: "late private data" })); await settleBlocks();
  assert.equal(h.controller.state.current.data, null); assert.equal(h.controller.state.models.data, null);
  assert.equal(h.of("current")[1].input.filters.model.id, "9");
  await finishAnalysis(h); assert.equal(h.max(), 2);
  assert.deepEqual(h.measurements[0].events, ["CANCELLED"]); assert.deepEqual(h.measurements[1].events, ["ready", "SUCCESS"]);
});

test("hidden or unverified analysis resumes interrupted blocks, retains successful and failed terminal blocks", async () => {
  const h = analysisHarness(); await resolveAnalysis(h);
  h.of("current")[0].work.resolve({ id: "done" }); await settleBlocks();
  h.of("models")[0].work.reject({ code: 1427 }); await settleBlocks();
  const oldPrevious = h.of("previous")[0];
  h.block(true); h.controller.pause(); h.controller.resume();
  assert.equal(oldPrevious.signal.aborted, true); assert.equal(h.of("previous").length, 1);
  oldPrevious.work.resolve({ id: "discarded" }); await settleBlocks();
  assert.equal(h.controller.state.previous.data, null);
  h.block(false); h.controller.resume();
  assert.equal(h.of("resolve").length, 1); assert.equal(h.of("current").length, 1); assert.equal(h.of("models").length, 1);
  assert.equal(h.of("previous").length, 2); assert.equal(h.of("previous")[1].input.as_of_ms, 10000);
  h.of("previous")[1].work.resolve({ id: "resumed" }); await settleBlocks();
  assert.deepEqual(h.measurements[0].events, ["CANCELLED"]); assert.equal(h.measurements.length, 1);
  assert.equal(h.controller.state.models.status, "failure");
});

test("same-account interrupted initial resolve resumes and account generation clears every owned value and condition", async () => {
  const h = analysisHarness({ api_key_id: "7", chart: "TOKENS" });
  h.block(true); h.controller.pause(); h.of("resolve")[0].work.resolve(resolvedTime()); await settleBlocks();
  assert.equal(h.of("current").length, 0);
  h.block(false); h.controller.resume(); assert.equal(h.of("resolve").length, 2);
  await resolveAnalysis(h); h.controller.options("keys", "private");
  const old = h.calls.filter(call => call.kind !== "resolve");
  h.generation(); h.controller.clear();
  old.forEach(call => call.work.resolve({ id: "old user" })); await settleBlocks();
  assert.deepEqual(h.controller.query(), defaultAnalysisQuery());
  for (const block of Object.values(h.controller.state)) { assert.equal(block.data, null); assert.equal(block.status, "idle"); }
  assert.equal(h.controller.parent(), undefined);
});

test("generation guard discards data before scope notification, and current does not trigger previous", async () => {
  const h = analysisHarness(); await resolveAnalysis(h); h.generation();
  h.of("current")[0].work.resolve({ id: "old" }); h.of("models")[0].work.resolve({ id: "old" }); await settleBlocks();
  assert.equal(h.controller.state.current.data, null); assert.equal(h.controller.state.models.data, null);
  assert.equal(h.of("previous").length, 0); h.controller.clear();
});

test("date-independent Key and model options share slots, preserve raw paging and cancel on closing/search changes", async () => {
  const h = analysisHarness(); await resolveAnalysis(h, resolvedTime(10000, null));
  h.controller.options("keys", " old "); h.controller.options("models", "m");
  assert.equal(h.of("keys").length, 0); assert.equal(h.of("options").length, 0);
  h.controller.closeOptions("keys"); h.controller.options("keys", " newer ");
  h.of("current")[0].work.resolve({}); await settleBlocks();
  assert.equal(h.of("options").length, 1); assert.equal(h.of("keys").length, 0);
  h.of("models")[0].work.resolve({}); await settleBlocks();
  assert.deepEqual(h.of("keys")[0].input, { kind: "API_KEY", search: "newer", limit: 20, offset: 0 });
  const model = { kind: "PHYSICAL", id: "1", name: "same", provider_id: "2", provider_name: "p" };
  h.of("options")[0].work.resolve({ current_items: [model], items: [{ ...model, name: "historical label" }], total: 2, offset: 0 });
  h.of("keys")[0].work.resolve({ options: { items: [{ kind: "API_KEY", id: "7", name: "revoked retained Key" }], total: 2 } }); await settleBlocks();
  assert.equal(h.controller.state.modelOptions.data.items[0].name, "same", "current directory labels take precedence");
  h.controller.options("models", "m", true); h.controller.options("keys", "newer", true);
  assert.equal(h.of("options")[1].input.offset, 1, "deduplication cannot change historical offset");
  assert.equal(h.of("keys")[1].input.offset, 1); assert.equal(h.controller.state.keys.data.items.length, 1);
  h.of("options")[1].work.resolve({ current_items: [model], items: [{ ...model, id: "3" }], total: 2, offset: 1 });
  h.of("keys")[1].work.reject({ code: 1427 }); await settleBlocks();
  assert.equal(h.controller.state.modelOptions.data.items.length, 2);
  h.controller.retry("keys"); h.of("keys")[2].work.resolve({ options: { items: [{ kind: "API_KEY", id: "8", name: "next" }], total: 2 } }); await settleBlocks();
  assert.equal(h.controller.state.keys.data.items.length, 2); assert.equal(h.max(), 2);
  h.controller.options("models", "stale"); const stale = h.of("options").at(-1);
  h.controller.options("models", "fresh"); const fresh = h.of("options").at(-1);
  assert.equal(stale.signal.aborted, true); fresh.work.resolve({ current_items: [], items: [{ ...model, name: "fresh" }], total: 1 });
  stale.work.resolve({ current_items: [], items: [{ ...model, name: "stale" }], total: 1 }); await settleBlocks();
  assert.equal(h.controller.state.modelOptions.data.items[0].name, "fresh");
});

test("invalid future URL dates normalize through server resolve; custom draft validation never writes a URL", async () => {
  const h = analysisHarness({ preset: "CUSTOM", from: "2099-01-01", to: "2099-01-02" });
  assert.equal(h.of("resolve")[0].input.kind, "CUSTOM");
  h.of("resolve")[0].work.reject({ code: 1400 }); await settleBlocks();
  assert.deepEqual(h.of("resolve")[1].input, { kind: "PRESET", preset: "LAST_SEVEN_DAYS" });
  assert.deepEqual(h.urls.at(-1), { mode: "replace", query: {} });
  assert.deepEqual(h.measurements[0].events, []);
  await resolveAnalysis(h, resolvedTime(10000, null)); await finishAnalysis(h);
  assert.deepEqual(h.measurements[0].events, ["ready", "SUCCESS"]);
  const before = h.urls.length;
  personalCustomDates("2026-10-01", "2026-10-15"); assert.equal(h.urls.length, before);
  h.controller.business({ kind: "CUSTOM", start_date: "2099-01-01", end_date: "2099-01-02" }, {});
  h.of("resolve").at(-1).work.reject({ code: 1400 }); await settleBlocks();
  assert.equal(h.controller.state.resolution.status, "failure", "explicitly applied dates report validation failure");
  assert.equal(h.of("resolve").length, 3);
});

test("picker pagination keeps the applied search across draft edits, closing, retry and a new submitted search", async () => {
  for (const [kind, callKind] of [["keys", "keys"], ["models", "options"]]) {
    const h = analysisHarness(); await resolveAnalysis(h, resolvedTime(10000, null)); await finishAnalysis(h);
    const item = id => kind === "keys" ? { kind: "API_KEY", id, name: id } : { kind: "PHYSICAL", id, name: id, provider_id: "9", provider_name: "Provider" };
    const result = (id, total = 3) => kind === "keys" ? { options: { items: [item(id)], total } } : { items: [item(id)], current_items: [], total };
    h.controller.options(kind, " applied "); h.of(callKind)[0].work.resolve(result("1")); await settleBlocks();
    h.controller.closeOptions(kind);
    h.controller.options(kind, "unsubmitted draft", true);
    assert.equal(h.of(callKind)[1].input.search, "applied"); assert.equal(h.of(callKind)[1].input.offset, 1);
    h.of(callKind)[1].work.reject({ code: 1427 }); await settleBlocks();
    h.controller.retry(kind === "keys" ? "keys" : "modelOptions");
    assert.equal(h.of(callKind)[2].input.search, "applied"); assert.equal(h.of(callKind)[2].input.offset, 1);
    h.of(callKind)[2].work.resolve(result("2")); await settleBlocks();
    const block = kind === "keys" ? h.controller.state.keys : h.controller.state.modelOptions;
    assert.deepEqual(block.data.items.map(row => row.id), ["1", "2"]);
    h.controller.options(kind, "new submitted search");
    assert.equal(h.of(callKind)[3].input.search, "new submitted search"); assert.equal(h.of(callKind)[3].input.offset, 0);
    assert.equal(block.data, null, "a submitted search clears the previous result set");
    h.of(callKind)[3].work.resolve(result("3", 1)); await settleBlocks();
    assert.deepEqual(block.data.items.map(row => row.id), ["3"]);
  }
});

test("fresh calendar time shares page slots without replacing the anchor, results, URL or PAGE measurement", async () => {
  const h = analysisHarness(); await resolveAnalysis(h, resolvedTime(10000, null));
  const beforeUrls = h.urls.length, beforePlan = h.controller.state.resolution.data;
  const request = new AbortController(), fresh = h.controller.resolveToday(request.signal);
  assert.equal(h.of("resolve").length, 1, "calendar waits while both page slots are occupied");
  h.of("current")[0].work.resolve({ id: "retained current" }); await settleBlocks();
  const clock = h.of("resolve")[1];
  assert.deepEqual(clock.input, { kind: "PRESET", preset: "TODAY" }); assert.equal(clock.parent, "round-0");
  clock.work.resolve(resolvedTime(20000));
  assert.equal((await fresh).as_of_ms, 20000);
  assert.equal(h.controller.state.resolution.data, beforePlan); assert.equal(h.controller.state.current.data.id, "retained current");
  assert.equal(h.of("current").length, 1); assert.equal(h.of("models").length, 1); assert.equal(h.urls.length, beforeUrls);
  assert.deepEqual(h.measurements[0].events, [], "calendar metadata does not complete PAGE before models");
  h.of("models")[0].work.resolve({}); await settleBlocks(); assert.deepEqual(h.measurements[0].events, ["ready", "SUCCESS"]);
});

test("calendar reads cancel before starting and reject responses from a changed account generation", async () => {
  const h = analysisHarness(); await resolveAnalysis(h, resolvedTime(10000, null));
  const queued = new AbortController(), cancelled = assert.rejects(h.controller.resolveToday(queued.signal), { name: "AbortError" });
  queued.abort(); await cancelled; assert.equal(h.of("resolve").length, 1);
  await finishAnalysis(h);
  const fresh = h.controller.resolveToday(new AbortController().signal), rejected = assert.rejects(fresh, { name: "AbortError" });
  h.generation(); h.of("resolve")[1].work.resolve(resolvedTime(20000)); await rejected;
  assert.equal(h.controller.state.resolution.data.as_of_ms, 10000);
  h.block(true); await assert.rejects(h.controller.resolveToday(new AbortController().signal), { name: "AbortError" });
  assert.equal(h.of("resolve").length, 2);
});


function chunkSummary(requests = "2", success = "1", total = "9007199254740993", amount = "1", currency = "CNY") {
  return { request_count: requests, success_count: success, total_tokens: { known_sum: total, known_samples: requests, unknown_samples: "0", partial_samples: "0" }, wallet: { currency, known_debit_picos: amount, complete_debit_picos: amount, state: requests === "0" ? "NO_REQUESTS" : "KNOWN", known_requests: requests, unknown_requests: "0", partial_requests: "0" } };
}
test("analysis comparisons use exact relative percentages, posted picos and explicit zero baselines", () => {
  const before = chunkSummary("4", "1", "9007199254740993", "1"), after = chunkSummary("8", "6", "18014398509481986", "2");
  assert.deepEqual(analysisComparison(after, before, true, true), { requests: "+100%", tokens: "+100%", wallet: "+100%", success: "+200%" });
  assert.equal(analysisComparison(before, after, true, true).success, "-66.67%");
  const zero = chunkSummary("0", "0", "0", "0");
  assert.deepEqual(analysisComparison(zero, zero, true, true), { requests: "+0%", tokens: "+0%", wallet: "+0%", success: "+0%" });
  assert.deepEqual(analysisComparison(after, zero, true, true), { requests: "+100%", tokens: "+100%", wallet: "+100%", success: "+100%" });
  assert.deepEqual(analysisComparison(zero, after, true, true), { requests: "-100%", tokens: "-100%", wallet: "-100%", success: "-100%" });
  assert.equal(analysisComparison(chunkSummary("100", "68"), chunkSummary("100", "50"), true, true).success, "+36%");
  assert.equal(analysisComparison(chunkSummary("100", "45"), chunkSummary("100", "50"), true, true).success, "-10%");
  assert.equal(analysisComparison(chunkSummary("3", "0"), zero, true, true).success, "+0%");
  for (const patch of [{ unknown_samples: "1" }, { partial_samples: "1" }]) assert.equal(analysisComparison({ ...after, total_tokens: { ...after.total_tokens, ...patch } }, before, true, true).tokens, "+100%", "known saved totals remain comparable with partial coverage");
  assert.equal(analysisComparison({ ...after, total_tokens: { ...after.total_tokens, known_samples: "0" } }, before, true, true).tokens, null, "entirely missing usage remains unavailable");
  assert.equal(analysisComparison({ ...after, wallet: { ...after.wallet, state: "PARTIAL", partial_requests: "1", complete_debit_picos: null } }, before, true, true).wallet, "+100%", "actual posted amounts remain comparable independently of settlement coverage");
  assert.equal(analysisComparison({ ...after, wallet: { ...after.wallet, state: "PARTIAL", known_requests: "7", unknown_requests: "1", complete_debit_picos: null } }, before, true, true).wallet, null);
  assert.equal(analysisComparison({ ...after, wallet: { ...after.wallet, currency: "USD" } }, before, true, true).wallet, null);
  assert.deepEqual(analysisComparison(after, before, false, true), { requests: null, tokens: null, wallet: null, success: null });
});

test("trend data separates error and cancellation and renders missing quantities as zero without changing facts", () => {
  const summary = chunkSummary(), point = { requests: { total: "2", success: "0", error: "1", cancelled: "1" }, input_tokens: quantity("9007199254740993", 1), output_tokens: quantity("7", 1), wallet: summary.wallet };
  const empty = { requests: { total: "0", success: "0", error: "0", cancelled: "0" }, input_tokens: quantity(), output_tokens: quantity(), wallet: chunkSummary("0", "0", "0", "0").wallet };
  const page = { query_complete: true, trend: [point, empty] };
  assert.deepEqual(analysisTrendSeries(page, "REQUESTS"), [2, 0]);
  assert.deepEqual(analysisTrendSeries(page, "ERROR"), [1, 0]); assert.deepEqual(analysisTrendSeries(page, "CANCELLED"), [1, 0]);
  assert.deepEqual(analysisTrendSeries(page, "INPUT_TOKENS"), [Number("9007199254740993"), 0]);
  assert.deepEqual(analysisTrendSeries(page, "OUTPUT_TOKENS"), [7, 0]);
  assert.deepEqual(analysisTrendSeries(page, "WALLET"), [0.000000000001, 0]);
  point.input_tokens.unknown_samples = "1"; point.wallet.complete_debit_picos = null;
  assert.deepEqual(analysisTrendSeries(page, "INPUT_TOKENS"), [Number("9007199254740993"), 0]); assert.deepEqual(analysisTrendSeries(page, "WALLET"), [0.000000000001, 0]);
  assert.equal(point.input_tokens.known_sum, "9007199254740993", "geometry conversion cannot change exact tooltip evidence");
  point.input_tokens = quantity("0", 1, 1); point.wallet = { ...point.wallet, state: "PARTIAL", known_debit_picos: "0", partial_requests: "1" };
  assert.deepEqual(analysisTrendSeries(page, "INPUT_TOKENS"), [0, 0], "known zero is plotted even with missing samples");
  assert.deepEqual(analysisTrendSeries(page, "WALLET"), [0, 0], "posted zero is plotted even with incomplete settlement");
  point.input_tokens = quantity("0", 0, 1); point.wallet.state = "UNKNOWN";
  const saved = structuredClone(page);
  assert.deepEqual(analysisTrendSeries(page, "INPUT_TOKENS"), [0, 0]); assert.deepEqual(analysisTrendSeries(page, "WALLET"), [0, 0]);
  assert.deepEqual(page, saved, "rendering zeroes preserves saved unknown coverage");
  const known = { ...point, input_tokens: quantity("7", 1) };
  assert.deepEqual(analysisTrendSeries({ query_complete: true, trend: [known, point, known] }, "INPUT_TOKENS"), [7, 0, 7], "an unknown between known points connects through zero");
  assert.deepEqual(analysisTrendSeries({ query_complete: true, trend: [] }, "INPUT_TOKENS"), [], "no synthetic intervals for an empty range");
  page.query_complete = false;
  for (const metric of ["REQUESTS", "SUCCESS", "ERROR", "CANCELLED", "INPUT_TOKENS", "OUTPUT_TOKENS", "WALLET"]) assert.deepEqual(analysisTrendSeries(page, metric), [0, 0]);
  assert.equal(analysisUtcOffset(-14400), "UTC−04:00"); assert.equal(analysisUtcOffset(19800), "UTC+05:30");
});


test("restored page beyond the owned model extent falls back before PAGE completes, without rereading current", async () => {
  const h=analysisHarness({page:"99"});await resolveAnalysis(h,resolvedTime(10000,null));
  h.of("current")[0].work.resolve({id:"current"});
  h.of("models")[0].work.resolve({models:{items:[],total:2,limit:50,offset:4900}});await settleBlocks();
  assert.equal(h.controller.query().page,1);assert.equal(h.controller.state.models.data,null);
  assert.equal(h.of("models")[1].input.page.offset,0);assert.equal(h.of("current").length,1);assert.equal(h.of("resolve").length,1);
  assert.deepEqual(h.measurements[0].events,[]);assert.equal(h.urls.at(-1).mode,"replace");assert.equal(h.urls.at(-1).query.page,undefined);
  h.of("models")[1].work.resolve({models:{items:[{id:"owned"}],total:2,limit:50,offset:0}});await settleBlocks();
  assert.deepEqual(h.measurements[0].events,["ready","SUCCESS"]);assert.equal(h.max(),2);
});
