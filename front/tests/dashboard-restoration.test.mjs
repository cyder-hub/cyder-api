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

test("dashboard home uses one statistics response for four simultaneous groups and keeps current FX separate", async () => {
  const [page, home, group, fx, service, types] = await Promise.all([
    read("src/pages/dashboard/DashboardPage.vue"),
    read("src/pages/dashboard/components/DashboardHomeOverview.vue"),
    read("src/components/OperationsChartGroup.vue"),
    read("src/pages/dashboard/components/DashboardFxRates.vue"),
    read("src/services/statistics.ts"),
    read("src/services/types/statistics.ts"),
  ]);
  assert.match(page, /DashboardHomeOverview/);
  assert.doesNotMatch(page, /DashboardPeriodOverview/);
  assert.match(home, /useStatisticsQuery\("HOME"\)/);
  assert.match(home, /data-home-resources/);
  assert.match(home, /data\.resources\.users/);
  assert.match(home, /data\.resources\.enabled_users/);
  assert.doesNotMatch(home, /data\.resources\.api_keys/);
  assert.match(home, /data-home-cards/);
  assert.match(home, /data-home-chart-groups/);
  assert.match(home, /\["token", "request", "money", "ttft"\]/);
  assert.match(home, /DashboardFxRates/);
  assert.match(group, /data-home-group/);
  assert.match(group, /row\.current\.quality\.ttft/);
  assert.doesNotMatch(group,/combination_ttft/);
  assert.match(group, /props\.page\.models\.items/);
  assert.match(group,/selectedMoney\(row\.current/);
  assert.doesNotMatch(fx, /setInterval|setTimeout|visibilitychange/);
  assert.doesNotMatch(fx, /data-fx-refresh|common\.refresh/);
  assert.match(service, /const BASE = "\/api\/admin\/statistics"/);
  assert.match(service, /request\.post\(`\$\{BASE\}\/home`/);
  assert.match(types,/type StatisticsPage = import\("\.\/operationsStatistics"\)\.OperationsStatisticsPage/);
});

test("request rows expose API usage quantities and latency evidence", () => {
  const record = {
    primary_output_tokens: "25",
    upstream_request_sent_after_ms: 100,
    actual_response_mode: "STREAMING",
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
  assert.equal(calculateRecordCacheRate(0, 100), 0);
  assert.deepEqual(calculateRecordTokensPerSecond(record), { value: 24, approximate: false });
  assert.deepEqual(buildRecordTimingMetrics(record), [
    { key: "ttft", value: 200, unit: "ms" },
    { key: "tps", value: 24, unit: "tokensPerSecond" },
    { key: "total", value: 1_200, unit: "ms" },
  ]);
});
