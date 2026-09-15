import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { navItems } from "../src/router/nav-items.ts";
import {
  COST_ANALYSIS_DEFAULT_RANGE_MS,
  applyCostRoutePatch,
  buildCostRouteQuery,
  costAnalysisQueryFromRoute,
  costAnalysisRequestsFromRoute,
  parseCostRouteState,
  resolveBrowserCostTimezone,
} from "../src/pages/cost/composables/useCostRouteState.ts";
import { parseCostAnalysisExportFilename } from "../src/services/costAnalysisDownload.ts";
import {
  formatCostDatetimeInput,
  parseCostDatetimeInput,
} from "../src/pages/cost/composables/costTimezone.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("Cost route defaults to the last 30 days and a valid browser IANA timezone", () => {
  const now = 1_800_000_000_123;
  const parsed = parseCostRouteState({}, now, "Asia/Shanghai");

  assert.deepEqual(parsed.state.range, {
    start_time: now - COST_ANALYSIS_DEFAULT_RANGE_MS,
    end_time: now,
  });
  assert.equal(parsed.state.timezone, "Asia/Shanghai");
  assert.equal(parsed.state.interval, "AUTO");
  assert.equal(parsed.state.top_n, 5);
  assert.equal(parsed.used_default_range, true);
  assert.deepEqual(parsed.query, {
    start_time: String(now - COST_ANALYSIS_DEFAULT_RANGE_MS),
    end_time: String(now),
    interval: "AUTO",
    top_n: "5",
    timezone: "Asia/Shanghai",
  });

  assert.equal(resolveBrowserCostTimezone("Mars/Olympus"), undefined);
  assert.equal(parseCostRouteState({}, now, "Mars/Olympus").state.timezone, undefined);
});

test("Cost datetime controls format and parse in the selected IANA timezone", () => {
  const timestamp = Date.UTC(2026, 7, 25, 4, 30, 15, 123);
  assert.equal(
    formatCostDatetimeInput(timestamp, "Asia/Shanghai"),
    "2026-08-25T12:30:15.123",
  );
  assert.equal(
    formatCostDatetimeInput(timestamp, "America/New_York"),
    "2026-08-25T00:30:15.123",
  );
  assert.equal(
    parseCostDatetimeInput("2026-08-25T12:30:15.123", "Asia/Shanghai"),
    timestamp,
  );
  assert.equal(
    parseCostDatetimeInput("2026-03-08T02:30:00.000", "America/New_York"),
    null,
    "a local time skipped by DST must not silently shift",
  );
  assert.equal(
    parseCostDatetimeInput("2026-11-01T01:30:00.000", "America/New_York"),
    Date.UTC(2026, 10, 1, 5, 30),
    "an overlapping local time resolves deterministically to the earlier instant",
  );
});

test("Cost URL codec rejects duplicates and invalid values, drops unknowns, and normalizes closed values", () => {
  const now = 1_800_000_000_123;
  const parsed = parseCostRouteState(
    {
      start_time: ["100", "200"],
      end_time: "300",
      timezone: "Mars/Olympus",
      api_key_id: ["1", "2"],
      provider_id: "0",
      currency: " usd ",
      interval: "day",
      top_n: "7",
      cursor: ["first", "second"],
      workspace_id: "9",
    },
    now,
    "Asia/Shanghai",
  );

  assert.equal(parsed.used_default_range, true);
  assert.equal(parsed.state.timezone, undefined);
  assert.deepEqual(parsed.state.filters, { currency_code: "USD" });
  assert.equal(parsed.state.interval, "DAY");
  assert.equal(parsed.state.top_n, 5);
  assert.equal(parsed.state.cursor, undefined);
  assert.deepEqual(parsed.issues.duplicate.sort(), ["api_key_id", "cursor", "start_time"]);
  assert.ok(parsed.issues.invalid.includes("range"));
  assert.ok(parsed.issues.invalid.includes("timezone"));
  assert.ok(parsed.issues.invalid.includes("provider_id"));
  assert.ok(parsed.issues.invalid.includes("top_n"));
  assert.deepEqual(parsed.issues.unknown, ["workspace_id"]);
  assert.deepEqual(parsed.issues.normalized.sort(), ["currency", "interval"]);
  assert.equal("workspace_id" in parsed.query, false);
});

test("Cost URL codec round-trips every single-value filter and keeps cursor detail-only", () => {
  const query = {
    start_time: "1700000000000",
    end_time: "1700086400000",
    timezone: "UTC",
    api_key_id: "1",
    provider_id: "2",
    model_id: "3",
    source_id: "4",
    logical_model_id: "41",
    requested_model_namespace: "LOGICAL",
    requested_model_variant: "SUFFIX",
    downstream_protocol: "OPENAI",
    upstream_protocol: "RESPONSES",
    model_kind: "CHAT",
    request_status: "SUCCESS",
    usage_completeness: "PARTIAL",
    usage_finality: "NON_FINAL",
    rating_status: "PARTIALLY_RATED",
    currency: "CNY",
    interval: "HOUR",
    top_n: "20",
    cursor: "opaque-cursor",
  };
  const parsed = parseCostRouteState(query, 1_800_000_000_123, "Asia/Shanghai");

  assert.deepEqual(buildCostRouteQuery(parsed.state), query);
  assert.equal(costAnalysisQueryFromRoute(parsed.state).interval, "HOUR");
  assert.equal("cursor" in costAnalysisQueryFromRoute(parsed.state), false);
  assert.equal(costAnalysisRequestsFromRoute(parsed.state).cursor, "opaque-cursor");

  const intervalOnly = applyCostRoutePatch(parsed.state, { interval: "DAY" });
  assert.equal(intervalOnly.cursor, "opaque-cursor");
  const filtered = applyCostRoutePatch(parsed.state, {
    filters: { model_id: 19 },
  });
  assert.equal(filtered.cursor, undefined);
  const ranged = applyCostRoutePatch(parsed.state, {
    range: { start_time: 1_700_000_001_000, end_time: 1_700_086_400_000 },
  });
  assert.equal(ranged.cursor, undefined);
});

test("legacy Cost route redirects to Dashboard and has no navigation entry", async () => {
  const [router, en, zh] = await Promise.all([
    readSource("src/router/index.ts"),
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);

  assert.match(router, /path: "cost"[\s\S]*name: "Cost"/);
  assert.match(router, /name: "Cost"[\s\S]*redirect: \{ name: "Dashboard", hash: "#cost" \}/);
  assert.equal(navItems.some((item) => item.path === "/cost"), false);
  for (const messages of [en, zh]) {
    assert.ok(messages.dashboard.period.cost);
  }
});

test("Cost service owns all twelve endpoints, AbortSignal, CSV transport, stable errors, and amount units", async () => {
  const [service, download, types, http] = await Promise.all([
    readSource("src/services/costAnalysis.ts"),
    readSource("src/services/costAnalysisDownload.ts"),
    readSource("src/services/types/costAnalysis.ts"),
    readSource("src/services/http.ts"),
  ]);

  for (const path of [
    "/status",
    "/facets",
    "/query",
    "/period-summary",
    "/requests",
    "/export/preview",
    "/export",
    "/reconciliation/preview",
    "/reconciliation/run",
    "/rebuild",
    "/usd-backfill",
  ]) {
    assert.match(service, new RegExp(path.replaceAll("/", "\\/")));
  }
  assert.match(service, /postRawManagerResponse<Blob>/);
  assert.match(service, /parseCostAnalysisExportFilename/);
  assert.match(download, /SAFE_EXPORT_FILENAME/);
  assert.match(service, /responseType: "blob"/);
  assert.match(service, /CostAnalysisDownloadError/);
  assert.match(service, /1517[\s\S]*1518[\s\S]*1519[\s\S]*1520[\s\S]*1521[\s\S]*1522[\s\S]*1523[\s\S]*1524/);
  assert.match(service, /signal\?: AbortSignal/g);
  assert.match(http, /export function postRawManagerResponse<T>/);
  assert.match(types, /amount_micros: CostAnalysisAmountMicros/);
  assert.match(types, /calculated_amount_picos: CostAnalysisAmountPicos/);
  assert.match(types, /difference_micros: CostAnalysisSignedAmountMicros/);
  assert.match(types, /difference_amount_picos: CostAnalysisSignedAmountPicos/);
  assert.match(types, /contains_sensitive_metadata: true/);
  assert.equal(types.includes("aggregate_amount_picos"), false);

  assert.equal(
    parseCostAnalysisExportFilename(
      'attachment; filename="cyder-cost-analysis-20260825T120000Z.csv"',
    ),
    "cyder-cost-analysis-20260825T120000Z.csv",
  );
  assert.equal(
    parseCostAnalysisExportFilename('attachment; filename="../../secret.csv"'),
    "cyder-cost-analysis.csv",
  );
});

test("Cost TypeScript contract keeps manual parity with the living OpenAPI", async () => {
  const [types, openapi] = await Promise.all([
    readSource("src/services/types/costAnalysis.ts"),
    readFile(new URL("../docs/openapi/manager-cost-analysis.openapi.yaml", ROOT), "utf8"),
  ]);

  for (const operation of [
    "getCostAnalysisStatus",
    "getCostAnalysisFacets",
    "queryCostAnalysis",
    "getCostAnalysisPeriodSummary",
    "listCostAnalysisRequests",
    "previewCostAnalysisExport",
    "exportCostAnalysisCsv",
    "previewCostAnalysisReconciliation",
    "runCostAnalysisReconciliation",
    "rebuildCostAnalysisProjection",
    "getCostAnalysisUsdBackfillStatus",
    "startCostAnalysisUsdBackfill",
  ]) {
    assert.match(openapi, new RegExp(`operationId: ${operation}`));
  }
  for (const filter of [
    "api_key_id",
    "provider_id",
    "model_id",
    "source_id",
    "logical_model_id",
    "requested_model_namespace",
    "requested_model_variant",
    "downstream_protocol",
    "upstream_protocol",
    "model_kind",
    "request_status",
    "usage_completeness",
    "usage_finality",
    "rating_status",
    "currency_code",
  ]) {
    assert.match(types, new RegExp(`${filter}\\?:`));
    assert.match(openapi, new RegExp(`\\n        ${filter}:`));
  }
  for (const value of [
    "READY",
    "REBUILDING",
    "REBUILD_FAILED",
    "OVERALL_COVERAGE",
    "SINGLE_CURRENCY",
    "COMPLETE_RATED",
    "PARTIALLY_RATED_KNOWN",
    "RATING_FAILED_KNOWN",
    "PROJECTION_INTEGRITY",
    "NOT_CONFIGURED",
    "NOT_COMPARABLE",
    "COMPARABLE",
  ]) {
    assert.ok(types.includes(`"${value}"`), `${value} exists in TypeScript`);
    assert.ok(openapi.includes(value), `${value} exists in OpenAPI`);
  }
  assert.match(openapi, /AmountMicros:[\s\S]*maximum: 9007199254740991/);
  assert.match(openapi, /AmountPicos:[\s\S]*10\^-12 currency units/);
  assert.match(types, /CostAnalysisAmountMicros = number/);
  assert.match(types, /CostAnalysisAmountPicos = number \| null/);
});
