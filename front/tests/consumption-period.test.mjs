import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFile } from "node:fs/promises";

import {
  buildConsumptionPeriodRange,
  consumptionPeriodScope,
  createConsumptionLoadGate,
} from "../src/composables/useConsumptionPeriod.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("consumption periods use local calendar boundaries and half-open ranges", () => {
  const now = new Date(2026, 8, 15, 13, 45, 12, 345);

  const today = buildConsumptionPeriodRange("today", now);
  assert.equal(today.interval, "hour");
  assert.equal(today.start.getHours(), 0);
  assert.equal(today.start.getMinutes(), 0);
  assert.equal(today.end.getTime(), now.getTime());

  const yesterday = buildConsumptionPeriodRange("yesterday", now);
  assert.equal(yesterday.end.getTime(), today.start.getTime());
  assert.equal(yesterday.start.getDate(), 14);
  assert.equal(yesterday.interval, "hour");

  const last7 = buildConsumptionPeriodRange("last7", now);
  assert.equal(last7.interval, "day");
  assert.equal(last7.end.getTime(), now.getTime());
  assert.equal(last7.start.getDate(), 9);

  const previousMonth = buildConsumptionPeriodRange("previousMonth", now);
  assert.equal(previousMonth.start.getTime(), new Date(2026, 7, 1).getTime());
  assert.equal(previousMonth.end.getTime(), new Date(2026, 8, 1).getTime());
  assert.ok(previousMonth.start < previousMonth.end);
});

test("consumption period boundaries retain DST transitions in local time", () => {
  const moduleUrl = new URL("../src/composables/useConsumptionPeriod.ts", import.meta.url).href;
  const script = `
    import { buildConsumptionPeriodRange } from ${JSON.stringify(moduleUrl)};
    const now = new Date(2026, 10, 2, 12, 0, 0, 0);
    const range = buildConsumptionPeriodRange("yesterday", now);
    console.log(JSON.stringify({
      start: range.start.toISOString(),
      end: range.end.toISOString(),
      startHour: range.start.getHours(),
      endHour: range.end.getHours(),
      duration: range.end.getTime() - range.start.getTime(),
    }));
  `;
  const result = spawnSync(process.execPath, ["--input-type=module", "-e", script], {
    env: { ...process.env, TZ: "America/New_York" },
    encoding: "utf8",
  });
  assert.equal(result.status, 0, result.stderr);
  const parsed = JSON.parse(result.stdout);
  assert.equal(parsed.startHour, 0);
  assert.equal(parsed.endHour, 0);
  assert.equal(parsed.duration, 25 * 60 * 60 * 1000);
});

test("period summary scope preserves exact bounds and independent filters", () => {
  const range = buildConsumptionPeriodRange("last30", new Date(2026, 8, 15, 13, 45, 12, 345));
  assert.deepEqual(
    consumptionPeriodScope(range, "Asia/Shanghai", { provider_id: 7, api_key_id: 91 }),
    {
      range: {
        start_time: range.start.getTime(),
        end_time: range.end.getTime(),
      },
      timezone: "Asia/Shanghai",
      filters: { provider_id: 7, api_key_id: 91 },
    },
  );
});

test("a later consumption load invalidates an older response", () => {
  const gate = createConsumptionLoadGate();
  const first = gate.begin();
  const second = gate.begin();
  assert.equal(gate.isCurrent(first), false);
  assert.equal(gate.isCurrent(second), true);
});

test("Dashboard period view keeps original money and uses USD only for cost ordering", async () => {
  const [component, service, types] = await Promise.all([
    readSource("src/pages/dashboard/components/DashboardPeriodOverview.vue"),
    readSource("src/services/costAnalysis.ts"),
    readSource("src/services/types/costAnalysis.ts"),
  ]);

  assert.match(component, /getCostAnalysisPeriodSummary\(\{[\s\S]*scope,/);
  assert.match(component, /getCostAnalysisStatus\(\)/);
  assert.match(component, /status\?\.mode === "REBUILDING"/);
  assert.match(component, /scheduleProjectionRetry\(\)/);
  assert.match(component, /onBeforeUnmount\(clearProjectionRetry\)/);
  assert.match(component, /provider_id/);
  assert.match(component, /api_key_id/);
  assert.match(component, /cacheWrite/);
  assert.match(component, /top\.cost/);
  assert.match(component, /point\.original_costs/);
  assert.match(component, /costCurrencies/);
  assert.doesNotMatch(component, /usdAmountPicos|dashboard\.period\.usdSpend|top\.usd_cost/);
  assert.match(component, /loadGate/);
  assert.match(component, /formatPicoAmount/);
  assert.match(component, /dataBasis/);
  assert.doesNotMatch(component, /<Badge/);
  assert.doesNotMatch(component, /evidenceCount/);
  assert.doesNotMatch(component, /coverageValue/);
  assert.match(service, /post\(`\$\{COST_ANALYSIS_BASE\}\/period-summary`/);
  const periodContract = types.slice(
    types.indexOf("export interface CostAnalysisPeriodMoney"),
    types.indexOf("export interface CostAnalysisRequestUsageMeterValue"),
  );
  assert.match(periodContract, /original_costs: CostAnalysisPeriodMoney\[\]/);
  assert.match(periodContract, /metric: "COST"; original_costs: CostAnalysisPeriodMoney\[\]/);
  assert.doesNotMatch(periodContract, /usd_amount_picos|usd_request_count|USD_COST|usd_cost/);
});
