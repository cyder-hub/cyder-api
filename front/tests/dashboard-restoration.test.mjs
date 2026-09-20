import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildRecordTimingMetrics,
  buildRecordUsageMetrics,
  calculateRecordCacheRate,
  calculateRecordTokensPerSecond,
} from "../src/pages/record/composables/recordListPresentation.ts";

const ROOT = new URL("../", import.meta.url);
const read = (path) => readFile(new URL(path, ROOT), "utf8");

test("dashboard period view retains the historical controls, metrics, charts, rankings, and evidence", async () => {
  const [page, period, service, types] = await Promise.all([
    read("src/pages/dashboard/DashboardPage.vue"),
    read("src/pages/dashboard/components/DashboardPeriodOverview.vue"),
    read("src/services/costAnalysis.ts"),
    read("src/services/types/costAnalysis.ts"),
  ]);

  assert.match(page, /DashboardPeriodOverview/);
  assert.match(page, /DashboardFxRates/);
  for (const value of ["today", "yesterday", "last7", "last30", "month", "previousMonth"]) {
    assert.match(period, new RegExp(value));
  }
  assert.match(period, /provider_id/);
  assert.match(period, /api_key_id/);
  assert.match(period, /requestCount/);
  assert.match(period, /spendRows/);
  assert.match(period, /cacheRate/);
  for (const marker of [
    "data-dashboard-period-cost-chart",
    "data-dashboard-period-request-chart",
    "data-dashboard-period-token-chart",
    "data-dashboard-usage-evidence",
  ]) {
    assert.match(period, new RegExp(marker));
  }
  assert.match(period, /top\.cost/);
  assert.match(period, /top\.requests/);
  assert.match(period, /top\.tokens/);
  assert.match(period, /token_cache_write/);
  assert.match(period, /reasoning_output_tokens/);
  assert.match(service, /cost-analysis\/dashboard-period/);
  assert.match(types, /interface DashboardPeriodOverviewResponse/);
  assert.match(types, /usage_evidence: DashboardUsageEvidence/);
});

test("request rows expose API usage quantities and latency evidence", () => {
  const record = {
    known_input_tokens: 100,
    known_cache_read_input_tokens: 40,
    known_output_tokens: 25,
    known_input_images: null,
    known_output_images: 2,
    known_token_lower_bound: 125,
    first_response_body_after_ms: 80,
    first_token_after_ms: 200,
    total_duration_ms: 1_200,
  };
  assert.deepEqual(buildRecordUsageMetrics(record), [
    { key: "inputTokens", value: 100 },
    { key: "outputTokens", value: 25 },
    { key: "outputImages", value: 2 },
  ]);
  assert.equal(calculateRecordCacheRate(40, 100), 0.4);
  assert.equal(calculateRecordCacheRate(0, 100), null);
  assert.equal(calculateRecordTokensPerSecond(25, 200, 1_200), 25);
  assert.deepEqual(buildRecordTimingMetrics(record), [
    { key: "ttft", value: 200, unit: "ms" },
    { key: "tps", value: 25, unit: "tokensPerSecond" },
    { key: "total", value: 1_200, unit: "ms" },
  ]);
});
