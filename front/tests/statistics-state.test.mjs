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
  range, granularity: "FIVE_MINUTE", trend: [], snapshot_revision: marker,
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
    async fetchContext() { calls.context++; return { timezone: "Asia/Shanghai", options: { items: [], next_offset: null } }; },
    async resolveRange(selection) {
      calls.resolve.push({ selection, now });
      const range = selection.kind === "CUSTOM"
        ? { start_ms: 1_000, end_ms: 2_000 }
        : { start_ms: Math.floor(now / DAY) * DAY, end_ms: now };
      return { timezone: "Asia/Shanghai", snapshot_ms: now, range, granularity: "FIVE_MINUTE", point_count: 1 };
    },
    async queryHome() { calls.home++; return page({ start_ms: 0, end_ms: now }); },
    async queryUsage(payload) { calls.usage.push(payload); return page(payload.range, String(calls.usage.length)); },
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
    filters: { model_id: 91, user_id: 7, protocol: "ANTHROPIC", wallet: "DEBIT", cost: "INCLUDED" },
    metric: "WALLET_DEBIT",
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
  assert.equal(exclusive.filters.model_id, 91);
  assert.equal(exclusive.filters.provider_id, undefined);
});

test("each visible live tick resolves the preset again and crosses the application day", async () => {
  const f = fixture();
  const state = createStatisticsQueryState("USAGE", f.deps);
  state.start();
  await settle();
  assert.equal(f.calls.context, 1);
  assert.deepEqual(f.calls.usage[0].range, { start_ms: 0, end_ms: DAY - 2_000 });
  f.setNow(DAY + 3_000);
  f.tick();
  await settle();
  assert.deepEqual(f.calls.usage[1].range, { start_ms: DAY, end_ms: DAY + 3_000 });
  assert.equal(state.snapshot().data.snapshot_revision, "2");
  state.stop();
  assert.equal(f.listenerCount(), 0);
  assert.equal(f.calls.cleared, 1);
});

test("hidden pages stop requests, restore refreshes immediately, and unmount removes the timer", async () => {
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
  assert.equal(pending[0].metric, "VALUATION");
  f.setVisible(false);
  assert.equal(pending[0].signal.aborted, true);
  pending[0].resolve(page({ start_ms: 0, end_ms: DAY }, "stale"));
  await settle();
  assert.equal(state.snapshot().data, null);
  f.setVisible(true);
  await settle();
  assert.equal(pending.length, 2);
  pending[1].resolve(page({ start_ms: 0, end_ms: DAY }, "fresh"));
  await settle();
  assert.equal(state.snapshot().data.snapshot_revision, "fresh");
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
  state.setFilters({ model_id: 10 });
  await settle();
  assert.equal(pending.length, 2);
  assert.equal(pending[0].signal.aborted, true);
  assert.equal(pending[1].payload.filters.model_id, 10);
  assert.deepEqual(state.snapshot().applied.time, { kind: "PRESET", preset: "TODAY" });
  pending[1].resolve(page(pending[1].payload.range, "new"));
  await settle();
  pending[0].resolve(page(pending[0].payload.range, "old"));
  await settle();
  assert.equal(state.snapshot().data.snapshot_revision, "new");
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
  assert.equal(state.snapshot().data.range.end_ms, 2_000);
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
  const zero = { known_sum: "0", known_samples: 0, unknown_samples: 0 };
  const known = { known_sum: "9007199254740993", known_samples: 1, unknown_samples: 0 };
  const money = { by_currency: {}, known_usd_picos: "90071992547409931234567890", usd_value_picos: null,
    usd_known_count: 0, unknown_amount_count: 1, missing_fx_count: 0, unclassified_count: 0, pending_projection_count: 0, complete: false };
  const trend = [
    { request: { total_count: 1, success_count: 0, failure_count: 1, ttft_ms: { sum: "0", count: 0 } },
      token: { uncached_input: unknown, cache_write_input: zero, cache_read_input: known, output: zero }, money },
    { request: { total_count: 0, success_count: 0, failure_count: 0, ttft_ms: { sum: "0", count: 1 } },
      token: { uncached_input: zero, cache_write_input: zero, cache_read_input: zero, output: zero },
      money: { ...money, usd_value_picos: "0", complete: true, unknown_amount_count: 0 } },
  ];
  assert.deepEqual(moneyTrendSeries(trend), [null, 0]);
  assert.deepEqual(tokenTrendSeries(trend).uncached, [null, 0]);
  assert.deepEqual(requestTrendSeries(trend).failure, [1, 0]);
  assert.deepEqual(ttftTrendSeries(trend), [null, 0]);
  assert.equal(exactMoneyTooltip(money), "USD 90071992547409.93123456789");
  assert.equal(moneyDisplayState(money, { mode: "READY" }), "UNKNOWN");
  assert.equal(moneyDisplayState({ ...money, usd_known_count: 1 }, { mode: "READY" }), "PARTIAL");
  assert.equal(moneyDisplayState(money, { mode: "BUILDING" }), "BUILDING");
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
