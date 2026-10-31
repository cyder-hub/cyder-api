import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { buildHomeMetrics } from "../src/pages/dashboard/composables/homePresentation.ts";
const quantity = (sum = "0", known = "1", unknown = "0") => ({ known_sum: sum, known_samples: known, unknown_samples: unknown });
export const summary = () => ({ requests: { total: "2", success: "1", error: "1", cancelled: "0" }, success_rate: { numerator: "1", denominator: "2" }, usage: {
  total: quantity("9007199254740993"), input: quantity("100"), output: quantity("20"), uncached_input: quantity("10"), cache_read_input: quantity("50"), cache_write_input: quantity("40"), input_images: quantity("0", "0"), output_images: quantity("0", "0"),
  cache_ratio: { read_tokens: "50", total_input_tokens: "100", valid_samples: "1" },
}, money: { pricing: [{ currency: "CNY", amount_picos: "14", usd_amount_picos: "2" }], cost: [{ currency: "USD", amount_picos: "2", usd_amount_picos: "2" }], wallet: [{ currency: "CNY", amount_picos: "1", usd_amount_picos: "0" }] } });
test("home resources retain User and enabled counts without Key resources or navigation", async () => {
  const source = await readFile(new URL("../src/pages/dashboard/components/DashboardHomeOverview.vue", import.meta.url), "utf8");
  assert.match(source, /overview.resources.enabled_users/); assert.match(source, /"users","user_groups"/);
  assert.doesNotMatch(source, /api_keys|RouterLink|RouteName|PageHeader|OperationsChartGroup|OperationsModelTable|OperationsStatisticsControls|OperationsStatisticsEvidence|refresh\(/);
});
test("today uses reconciled wide totals and fixed cache categories while retained history stays concise", () => {
  const value = summary(), today = buildHomeMetrics(value), lifetime = buildHomeMetrics(value, true);
  const by = (rows, key) => rows.find(row => row.key === key);
  assert.equal(by(today, "requests").value, "2"); assert.equal(by(today, "success").value, "50.0%");
  assert.equal(by(today, "total").value, "9007199254740993");
  assert.equal(by(today, "input").value, "100"); assert.equal(by(today, "output").value, "20");
  assert.equal(by(today, "cache_read_input").value, "50"); assert.equal(by(today, "cache_write_input").value, "40");
  assert.equal(by(today, "uncached_input").value, "10"); assert.equal(by(today, "cacheRatio").value, "50.0%");
  assert.deepEqual(lifetime.map(row => row.key), ["requests", "total", "input", "output", "cacheRatio"]);
  assert.deepEqual(value.money.wallet, [{ currency: "CNY", amount_picos: "1", usd_amount_picos: "0" }]);
});
test("home has no fabricated success rate, token coverage or cache denominator", () => {
  const value = summary(); value.requests.total = "0"; value.success_rate = null;
  value.usage.input = quantity("0", "0", "1"); value.usage.output = quantity("5", "1", "1");
  value.usage.cache_ratio = { read_tokens: "0", total_input_tokens: "0", valid_samples: "0" };
  const rows = buildHomeMetrics(value), by = key => rows.find(row => row.key === key);
  assert.equal(by("success").value, null); assert.equal(by("success").textKey, "adminStatistics.noRequests");
  assert.equal(by("input").value, null); assert.equal(by("input").partial, false);
  assert.equal(by("output").value, "5"); assert.equal(by("output").partial, true);
  assert.equal(by("cacheRatio"), undefined);
});
