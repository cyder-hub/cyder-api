import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { buildHomeMetrics } from "../src/pages/dashboard/composables/homePresentation.ts";

test("home resource display uses User roots rather than Key count", async () => {
  const source = await readFile(new URL("../src/pages/dashboard/components/DashboardHomeOverview.vue", import.meta.url), "utf8");
  assert.match(source, /data\.resources\.users/);
  assert.match(source, /data\.resources\.enabled_users/);
  assert.doesNotMatch(source, /data\.resources\.api_keys/);
});

const quantity = (known_sum, known_samples = 1, unknown_samples = 0) => ({
  known_sum, known_samples, unknown_samples,
});
const token = (uncached, write, read, output) => ({
  uncached_input: uncached,
  cache_write_input: write,
  cache_read_input: read,
  output,
  input_known_lower_bound: String(BigInt(uncached.known_sum) + BigInt(write.known_sum) + BigInt(read.known_sum)),
  total_known_lower_bound: String(BigInt(uncached.known_sum) + BigInt(write.known_sum) + BigInt(read.known_sum) + BigInt(output.known_sum)),
  cache_ratio: { read_tokens: read.known_sum, total_input_tokens: String(BigInt(uncached.known_sum) + BigInt(write.known_sum) + BigInt(read.known_sum)), valid_components: 1 },
});

function page() {
  const tokens = token(quantity("10"), quantity("40"), quantity("50"), quantity("20"));
  const money = {
    by_currency: {
      USD: { source_known_picos: "1000000000000", source_known_count: 1 },
      EUR: { source_known_picos: "0", source_known_count: 0, unknown_amount_count: 1 },
    },
    known_usd_picos: "1000000000000", usd_value_picos: "1000000000000",
    usd_known_count: 1, unknown_amount_count: 1, missing_fx_count: 0,
    unclassified_count: 0, pending_projection_count: 0, complete: false,
  };
  return {
    request: { total_count: 2, ttft_ms: { sum: "100", count: 2 } },
    token: tokens,
    lifetime: {
      request_count: 100,
      uncached_input_sum: "9007199254740993", cache_write_input_sum: "40", cache_read_input_sum: "50",
      output_sum: "20", cache_ratio_read_sum: "200", cache_ratio_input_sum: "400",
    },
    money: { metric: "VALUATION", totals: money },
    projection: { mode: "READY" },
    trend: [
      { request: { total_count: 2 }, token: tokens, money },
      { request: { total_count: 0 }, token: token(quantity("0", 0, 1), quantity("0", 0, 1), quantity("0", 0, 1), quantity("0", 0, 1)), money: { ...money, usd_value_picos: null } },
    ],
  };
}

test("home cards use one additive token denominator, retained lifetime, and partial money", () => {
  const values = buildHomeMetrics(page());
  assert.equal(values.todayRequests, 2);
  assert.equal(values.lifetimeRequests, 100);
  assert.equal(values.todayKnownInput, "100");
  assert.equal(values.todayKnownTotal, "120");
  assert.equal(values.todayCacheHit, "50.0%");
  assert.equal(values.lifetimeCacheHit, "50.0%");
  assert.equal(values.lifetimeInput, "9007199254741083");
  assert.equal(values.knownUsd, "1000000000000");
  assert.equal(values.moneyState, "PARTIAL");
  assert.deepEqual(values.sourceAmounts, [{ currency: "USD", picos: "1000000000000" }]);
  assert.deepEqual(values.requestSpark, [2, 0]);
  assert.deepEqual(values.tokenSpark, [120, null]);
  assert.deepEqual(values.moneySpark, [1, null]);
  assert.deepEqual(values.cacheSpark, [50, null]);
});

test("switching amount metric changes only amount presentation inputs", () => {
  const valuation = page();
  const cost = structuredClone(valuation);
  cost.money.metric = "COST";
  cost.money.totals.known_usd_picos = "0";
  cost.money.totals.usd_known_count = 0;
  cost.money.totals.complete = false;
  cost.money.totals.by_currency = {};
  const before = buildHomeMetrics(valuation);
  const after = buildHomeMetrics(cost);
  assert.equal(after.knownUsd, null);
  assert.deepEqual(after.sourceAmounts, []);
  for (const field of ["todayRequests", "todayKnownInput", "todayKnownTotal", "todayCacheHit", "lifetimeInput", "lifetimeCacheHit", "requestSpark", "tokenSpark", "cacheSpark"]) {
    assert.deepEqual(after[field], before[field], field);
  }
});

test("home token card input and output use their own sample coverage", () => {
  const data = page();
  data.token = token(quantity("0", 0, 1), quantity("0", 0, 0), quantity("0", 0, 0), quantity("5"));
  const unavailableInput = buildHomeMetrics(data);
  assert.equal(unavailableInput.todayKnownInput, null);
  assert.equal(unavailableInput.todayKnownOutput, "5");
  assert.equal(unavailableInput.todayKnownTotal, "5");
  assert.equal(unavailableInput.tokenPartial, true);

  data.token = token(quantity("3", 1, 1), quantity("0", 0, 0), quantity("0", 0, 0), quantity("0", 0, 1));
  const partialInput = buildHomeMetrics(data);
  assert.equal(partialInput.todayKnownInput, "3");
  assert.equal(partialInput.todayInputPartial, true);
  assert.equal(partialInput.todayKnownOutput, null);
  assert.equal(partialInput.todayOutputPartial, false);
});
