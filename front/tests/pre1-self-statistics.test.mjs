import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createSelfStatisticsState } from "../src/pages/account-statistics/statisticsState.ts";
import { SELF_STATISTICS_PRESETS } from "../src/services/types/selfStatistics.ts";
import { statisticsTokenMetric, statisticsTokenTotal, statisticsTokenText, statisticsWalletText, statisticsCacheRatio, statisticsTrendSeries, statisticsTimestamp, statisticsTrendTooltip } from "../src/pages/account-statistics/statisticsPresentation.ts";
import { recordFiltersFromQuery } from "../src/pages/account-record/recordState.ts";

const quantity = (sum = "0", known = 0, unknown = 0) => ({ known_sum: sum, known_samples: String(known), unknown_samples: String(unknown) });
function totals() {
  return { requests: { total: 1, success: 0, failed: 1, error: 0, cancelled: 1 },
    tokens: { known_token_lower_bound: quantity("9007199254741000",1), input: quantity("9007199254740993", 1), output: quantity("7", 1), uncached_input: quantity("100", 1), cache_write_input: quantity("200", 1), cache_read_input: quantity("300", 1), cache_ratio: { read_tokens: "300", total_input_tokens: "600", valid_samples: "1" } },
    wallet: { currency: "CNY", known_debit_picos: "1", complete_debit_picos: "1", known_requests: "1", unknown_requests: "0", partial_requests: "0", state: "KNOWN" } };
}
function page(id = "one") {
  return { totals: totals(), filters: {}, range: { start_ms: 1001, end_ms: 2003 }, query_complete: true, trend: [{ start_ms: 1001, end_ms: 2003, totals: totals() }], physical: { total: 90, limit: 50, offset: 0, items: [{ kind: "PHYSICAL", id: "4", name: id, totals: totals() }] }, logical: { total: 1, limit: 50, offset: 0, items: [{ kind: "PHYSICAL_DIRECT", name: null, totals: totals() }] } };
}
function pending() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }
function harness() {
  let generation = 1, blocked = false;
  const calls = [], contexts = [];
  const controller = createSelfStatisticsState({ generation: () => generation, blocked: () => blocked,
    usage: (input, signal) => { const work = pending(); calls.push({ input, signal, work }); return work.promise; },
    context: (input, signal) => { const work = pending(); contexts.push({ input, signal, work }); return work.promise; } });
  return { controller, calls, contexts, generation: () => ++generation, block: (value) => { blocked = value; } };
}

test("statistics timestamps use the query timezone and fixed calendar format without a zone suffix", () => {
  const instant = Date.parse("2026-10-26T16:04:09Z");
  assert.equal(statisticsTimestamp(instant, "UTC"), "2026-10-26 16:04:09");
  assert.equal(statisticsTimestamp(instant, "Asia/Shanghai"), "2026-10-27 00:04:09");
  assert.equal(statisticsTimestamp(Date.parse("2026-11-01T05:30:00Z"), "America/New_York"), "2026-11-01 01:30:00");
  assert.equal(statisticsTimestamp(Date.parse("2026-11-01T06:30:00Z"), "America/New_York"), "2026-11-01 01:30:00");
  assert.equal(statisticsTimestamp(NaN, "UTC"), "/");
});

test("trend tooltip escapes HTML while preserving exact quantities", () => {
  const tooltip = statisticsTrendTooltip("2026-10-27 00:04:09", [{ label: '<img src=x onerror="alert(1)"> & \'tokens\'', value: "9.01 B", detail: "≥9,007,199,254,740,993" }, { label: "Output tokens", value: "0.00" }]);
  assert.ok(tooltip.includes("2026-10-27 00:04:09"));
  assert.ok(tooltip.includes("≥9,007,199,254,740,993"));
  assert.ok(tooltip.includes("&lt;img src=x onerror=&quot;alert(1)&quot;&gt; &amp; &#39;tokens&#39;"));
  assert.ok(!tooltip.includes("<img"));
});

test("manual statistics refresh rejects duplicate reads while changed filters cancel old work",async()=>{
  const h=harness(),first=h.controller.load();await h.controller.load();
  assert.equal(h.calls.length,1);assert.equal(h.controller.state.loading,true);
  const changed=h.controller.filters({api_key_id:"7"});assert.equal(h.calls.length,2);assert.equal(h.calls[0].signal.aborted,true);
  h.calls[1].work.resolve(page("fresh"));await changed;h.calls[0].work.resolve(page("old"));await first;
  assert.equal(h.controller.state.filters.api_key_id,"7");
  const refresh=h.controller.load();await h.controller.load();assert.equal(h.calls.length,3);assert.equal(h.controller.state.loading,true);
  h.calls[2].work.resolve(page());await refresh;assert.equal(h.controller.state.loading,false);
});

test("statistics offers exactly the six fixed presets, Today and physical defaults", () => {
  assert.deepEqual(SELF_STATISTICS_PRESETS, ["TODAY", "YESTERDAY", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS", "THIS_MONTH", "LAST_MONTH"]);
  const h = harness(); assert.equal(h.controller.state.preset, "TODAY"); assert.equal(h.controller.state.grouping, "PHYSICAL");
});

test("grouping switches the same response locally without a fetch or totals recomputation", async () => {
  const h = harness(), request = h.controller.load(), result = page();
  h.calls[0].work.resolve(result); await request;
  h.controller.grouping("LOGICAL");
  assert.equal(h.calls.length, 1); assert.equal(h.controller.state.value, result);
  assert.equal(h.controller.state.value.totals, result.totals);
  assert.equal(h.controller.state.value.trend, result.trend);
  assert.equal(h.controller.state.value.logical.items[0].kind, "PHYSICAL_DIRECT");
});

test("logical model filter stays independent of physical display and survives switches", async () => {
  const h = harness();
  const input = { model: { kind: "LOGICAL", id: "9223372036854775807" }, api_key_id: "9007199254740993", operation: "CONVERSATION" };
  const request = h.controller.filters(input);
  assert.deepEqual(h.calls[0].input.filters, input);
  input.model.id = "1";
  assert.equal(h.calls[0].input.filters.model.id, "9223372036854775807");
  h.calls[0].work.resolve(page()); await request;
  h.controller.grouping("LOGICAL"); h.controller.grouping("PHYSICAL");
  assert.equal(h.calls.length, 1); assert.equal(h.controller.state.filters.api_key_id, "9007199254740993");
});

test("SQL paging changes only the active page and keeps returned full totals", async () => {
  const h = harness(), first = h.controller.load(), result = page(); h.calls[0].work.resolve(result); await first;
  const next = h.controller.page(2);
  assert.deepEqual(h.calls[1].input.physical_page, { limit: 50, offset: 50 });
  assert.deepEqual(h.calls[1].input.logical_page, { limit: 50, offset: 0 });
  assert.equal(h.controller.state.value.totals, result.totals);
  const response = page("next"); response.physical.offset = 50; response.physical.items = [];
  h.calls[1].work.resolve(response); await next;
  assert.equal(h.controller.state.value.totals.requests.total, 1);
});

test("a preset change retains filters and resets both page offsets", async () => {
  const h = harness(); h.controller.state.filters = { api_key_id: "7" }; h.controller.state.physicalPage.offset = 50; h.controller.state.logicalPage.offset = 50;
  const next = h.controller.preset("LAST_MONTH");
  assert.equal(h.calls[0].input.preset, "LAST_MONTH"); assert.equal(h.calls[0].input.filters.api_key_id, "7");
  assert.equal(h.calls[0].input.physical_page.offset, 0); assert.equal(h.calls[0].input.logical_page.offset, 0);
  h.calls[0].work.resolve(page()); await next;
});

test("superseded reads cannot replace a newer filter result even if abort is ignored", async () => {
  const h = harness(), old = h.controller.load(), next = h.controller.filters({ operation: "EMBEDDING" });
  assert.equal(h.calls[0].signal.aborted, true); h.calls[1].work.resolve(page("new")); await next;
  h.calls[0].work.resolve(page("old")); await old;
  assert.equal(h.controller.state.value.physical.items[0].name, "new");
});

test("actor changes clear totals, options and filters and discard old results", async () => {
  const h = harness(), old = h.controller.load(), context = h.controller.optionKind("API_KEY");
  h.controller.state.filters = { api_key_id: "7" }; h.controller.state.options = [{ kind: "API_KEY", id: "7", name: "private-old" }];
  h.generation(); h.controller.clear();
  assert.equal(h.calls[0].signal.aborted, true); assert.equal(h.contexts[0].signal.aborted, true);
  h.calls[0].work.resolve(page("private-old")); h.contexts[0].work.resolve({ options: { items: [{ kind: "API_KEY", id: "7", name: "private-old" }], total: 1 } }); await Promise.all([old, context]);
  assert.equal(h.controller.state.value, null); assert.deepEqual(h.controller.state.options, []); assert.deepEqual(h.controller.state.filters, {}); assert.equal(h.controller.state.optionKind, "PHYSICAL");
});

test("generation protects reads even before the scope notification clears them", async () => {
  const h = harness(), request = h.controller.load(); h.generation(); h.calls[0].work.resolve(page("old")); await request; assert.equal(h.controller.state.value, null);
});

test("verification and hidden-tab pauses abort work and prevent new reads", async () => {
  const h = harness(), request = h.controller.load(); h.block(true); h.controller.pause();
  await h.controller.load(); await h.controller.options(); assert.equal(h.calls.length, 1); assert.equal(h.contexts.length, 0);
  h.calls[0].work.resolve(page()); await request; assert.equal(h.controller.state.value, null);
  h.block(false); const resume = h.controller.load(); h.calls[1].work.resolve(page("verified")); await resume; assert.equal(h.controller.state.value.physical.items[0].name, "verified");
});

test("same-account refresh preserves valid data during a transient read failure", async () => {
  const h = harness(), initial = h.controller.load(); h.calls[0].work.resolve(page()); await initial;
  const refresh = h.controller.load(); h.calls[1].work.reject(new Error("timeout")); await refresh;
  assert.equal(h.controller.state.failed, true); assert.equal(h.controller.state.value.physical.items[0].name, "one");
});

test("historical option kind/search races discard stale responses", async () => {
  const h = harness(), old = h.controller.optionKind("PHYSICAL"); h.controller.state.optionSearch = "old!%_";
  const next = h.controller.optionKind("API_KEY"); assert.equal(h.contexts[0].signal.aborted, true);
  assert.equal(h.contexts[1].input.search, ""); h.contexts[1].work.resolve({ options: { items: [{ kind: "API_KEY", id: "7", name: "revoked key" }], total: 1 } }); await next;
  h.contexts[0].work.resolve({ options: { items: [{ kind: "PHYSICAL", id: "1", name: "old" }], total: 1 } }); await old;
  assert.equal(h.controller.state.options[0].name, "revoked key");
});

test("historical options use bounded 20-row pages and preserve search on next page", async () => {
  const h = harness(); h.controller.state.optionSearch = " name "; const first = h.controller.options();
  assert.deepEqual(h.contexts[0].input, { preset: "TODAY", kind: "PHYSICAL", search: "name", limit: 20, offset: 0 });
  h.contexts[0].work.resolve({ options: { items: Array.from({ length: 20 }, (_, n) => ({ kind: "PHYSICAL", id: String(n + 1), name: String(n) })), total: 21 } }); await first;
  const second = h.controller.options(false); assert.equal(h.contexts[1].input.offset, 20); assert.equal(h.contexts[1].input.search, "name");
  h.contexts[1].work.resolve({ options: { items: [{ kind: "PHYSICAL", id: "21", name: "retained old model" }], total: 21 } }); await second;
  assert.equal(h.controller.state.options.length, 21);
});

test("whole-request Token total is exact and excludes duplicate cache components", () => {
  const value = totals(); assert.equal(statisticsTokenTotal(value).known_sum, "9007199254741000");
  assert.equal(statisticsTokenText(statisticsTokenTotal(value), 1, true, "unknown", "en-US"), "9,007.199 T");
  assert.equal(statisticsCacheRatio(value), "50.0%");
  value.tokens.cache_ratio.valid_samples = "0"; assert.equal(statisticsCacheRatio(value), null);
});

test("token evidence distinguishes unknown, known zero and partial lower bounds", () => {
  assert.equal(statisticsTokenText(quantity(), 1, true, "unknown"), "unknown");
  assert.equal(statisticsTokenText(quantity("0", 1), 1, true, "unknown"), "0");
  assert.equal(statisticsTokenText(quantity("7", 1, 1), 1, true, "unknown"), "≥7");
  assert.equal(statisticsTokenText(quantity(), 0, false, "unknown"), "unknown");
});

test("wallet precision preserves one pico, very large values and User currency", () => {
  const value = totals(); assert.equal(statisticsWalletText(value, true, "unknown"), "CNY 0.000");
  value.wallet.complete_debit_picos = "12000000000000000000";
  assert.equal(statisticsWalletText(value, true, "unknown"), "CNY 12000000.000");
  value.wallet.complete_debit_picos = "1";
  assert.equal(statisticsWalletText(value, true, "unknown", false), "CNY 0.000000000001", "per-model totals preserve every posted pico");
});

test("wallet unknown amounts remain unknown while posted debits stay exact despite incomplete settlement", () => {
  const value = totals(); value.wallet.complete_debit_picos = null; value.wallet.known_requests = 0;
  assert.equal(statisticsWalletText(value, true, "unknown"), "CNY unknown");
  value.wallet.known_requests = "1"; value.wallet.partial_requests = "1"; assert.equal(statisticsWalletText(value, true, "unknown"), "CNY 0.000");
  value.wallet.complete_debit_picos = "0"; assert.equal(statisticsWalletText(value, true, "unknown"), "CNY 0.000");
  assert.equal(statisticsWalletText(value, false, "unknown"), "≥CNY 0.000");
});

test("token trend series keep input, output and request totals independent and exact", () => {
  const value = page();
  const point = value.trend[0].totals;
  point.tokens.input = quantity("2000000000", 1);
  point.tokens.output = quantity("3000000000", 1);
  point.tokens.known_token_lower_bound = quantity("5000000000", 1);
  assert.equal(statisticsTokenMetric(point, "INPUT_TOKENS"), point.tokens.input);
  assert.equal(statisticsTokenMetric(point, "OUTPUT_TOKENS"), point.tokens.output);
  assert.equal(statisticsTokenMetric(point, "TOKENS"), point.tokens.known_token_lower_bound);
  assert.equal(statisticsTokenMetric(point, "WALLET"), null);
  assert.deepEqual(statisticsTrendSeries(value, "INPUT_TOKENS"), [2000000000]);
  assert.deepEqual(statisticsTrendSeries(value, "OUTPUT_TOKENS"), [3000000000]);
  assert.deepEqual(statisticsTrendSeries(value, "TOKENS"), [5000000000]);
  point.tokens.output.unknown_samples = "1";
  assert.deepEqual(statisticsTrendSeries(value, "OUTPUT_TOKENS"), [null]);
  assert.deepEqual(statisticsTrendSeries(value, "INPUT_TOKENS"), [2000000000]);
  point.wallet.complete_debit_picos = null;
  point.wallet.known_debit_picos = "1234567890123";
  assert.deepEqual(statisticsTrendSeries(value, "WALLET"), [1.234567890123]);
});

test("unknown quantities stay gaps and failed fact queries never render data", () => {
  const value = page(); value.trend[0].totals.wallet.complete_debit_picos = null; value.trend[0].totals.wallet.unknown_requests = "1";
  assert.deepEqual(statisticsTrendSeries(value, "WALLET"), [null]);
  value.trend[0].totals.tokens.known_token_lower_bound.unknown_samples = "1"; assert.deepEqual(statisticsTrendSeries(value, "TOKENS"), [null]);
  assert.deepEqual(statisticsTrendSeries(value, "FAILED"), [1]);
  value.query_complete = false;
  for (const metric of ["REQUESTS", "SUCCESS", "FAILED", "INPUT_TOKENS", "OUTPUT_TOKENS", "TOKENS", "WALLET"]) assert.deepEqual(statisticsTrendSeries(value, metric), [null]);
});

test("record URL boundary rejects ownership, malformed IDs, duplicate values and inverted time", () => {
  assert.deepEqual(recordFiltersFromQuery({ user_id: "9", owner: "9", api_key_id: "9223372036854775808", model_id: "01", logical_model_id: ["1", "2"], operation: "OTHER", received_at_from: "2000", received_at_to: "1000" }), {});
});

test("personal statistics route and services use the shared authenticated account boundary", async () => {
  const root = new URL("../", import.meta.url), read = (path) => readFile(new URL(path, root), "utf8");
  const [service, view, router, nav] = await Promise.all([read("src/services/selfStatistics.ts"), read("src/pages/account-statistics/SelfStatisticsPage.vue"), read("src/router/index.ts"), read("src/router/nav-items.ts")]);
  assert.match(service, /\/api\/me\/statistics\/usage/); assert.match(service, /\/api\/me\/statistics\/context/); assert.doesNotMatch(service, /\/api\/admin|fetch\(/);
  assert.match(router, /path: "statistics"[\s\S]*?name: RouteName.SelfStatistics/); assert.match(nav, /RouteName.SelfStatistics/);
  assert.match(view, /onAccountScopeChange\(clearScope\)/); assert.match(view, /generation: currentAccountGeneration/); assert.match(view, /connectNulls: false/); assert.match(view, /<Pagination/);
  assert.doesNotMatch(view, /<button|<select|type="date"|type="datetime-local"|user_id/);
});
