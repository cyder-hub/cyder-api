import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const read = (path) => readFile(new URL(path, ROOT), "utf8");

test("V24 request projection exposes primary facts, multiple tools and request totals", async () => {
  const [types, billing, panel, cost, table, diagnostics, saved] = await Promise.all([
    read("src/services/types/records.ts"), read("src/services/types/recordBilling.ts"), read("src/pages/record/components/RecordUsageCostPanel.vue"), read("src/pages/record/composables/recordUsageCost.ts"), read("src/pages/record/components/RecordTable.vue"), read("src/pages/record/components/RecordDiagnosticsPanel.vue"), read("src/pages/record/components/SavedUsageTable.vue"),
  ]);
  for (const retired of ["ModelKind", "model_kind", "UsageMeter", "UsageAggregate", "usage_fact", "usage_quantities", "image_results", "cost_components", "cost_lines", "credit_settlement"]) assert.doesNotMatch(types, new RegExp(retired));
  for (const field of ["record_format_version", "billing", "primary_amount_picos", "primary_usd_amount_picos", "wallet_amount_picos", "wallet_settlement_status", "tools: RequestToolDetail", "totals:"]) assert.match(types, new RegExp(field));
  assert.match(billing, /unit_amount_picos: string; amount_picos: string/);
  assert.match(cost, /owner\.usage/);
  assert.match(cost, /owner\.images/);
  assert.doesNotMatch(cost, /subtotal_after_picos|500_000n/);
  assert.doesNotMatch(cost, /cost_lines|pricing_quantity|parseFloat/);
  assert.match(panel, /requestFinancialPresentation/);
  assert.match(panel, /data-billing-owner/);
  assert.match(panel, /data-record-money/);
  assert.match(saved, /downstream_materialized/);
  assert.match(saved, /image\.spec\.dimensions/);
  assert.match(table, /requestMoney\(record, props\.moneyMetric\)/);
  assert.doesNotMatch(table, /record\.upstream_reported_model/);
  assert.match(table, /record\.user_name/);
  assert.match(table, /known_cache_read_input_tokens/);
  assert.match(table, /usageItems\(record\)/);
  assert.match(table, /timingSummary\(record\)/);
  assert.match(diagnostics, /facts\.detail/);
  assert.doesNotMatch(diagnostics, /billing/);
  assert.match(panel, /record\.billing\.fx/);
  assert.match(panel, /recordV22\.fxOverflow/);
  for (const source of [panel, saved]) assert.doesNotMatch(source, /<img\b|https?:\/\/|fetch\(/i);
});

test("request list stays request-cardinal with current filters, stable numbered pages, and keyboard or touch entry", async () => {
  const [service, query, list, table, store] = await Promise.all([
    read("src/services/records.ts"),
    read("src/pages/record/composables/useRecordQuery.ts"),
    read("src/pages/record/composables/useRecordList.ts"),
    read("src/pages/record/components/RecordTable.vue"),
    read("src/store/requestRecordStore.ts"),
  ]);
  assert.match(service, /buildRecordListQuery/);
  assert.match(query, /request_id: filters\.request_id/);
  for (const current of ["page_size", "snapshot_at", "provider_id", "model_id", "user_id", "money_metric"]) {
    assert.match(query, new RegExp(current));
  }
  assert.match(list, /acceptNumberedPage/);
  assert.match(list, /loadPage/);
  assert.match(store, /snapshotAt/);
  assert.match(table, /<Pagination/);
  assert.match(table, /recordPage\.pagination\.total/);
  assert.match(table, /:key="record\.request_id"/);
  assert.match(table, /@keydown\.enter/);
  assert.match(table, /@keydown\.space\.self\.prevent/);
  assert.match(table, /md:hidden/);
  assert.match(table, /hidden md:block/);
  assert.doesNotMatch(table, /component_ordinal.*v-for/s);
});

test("retired cost maintenance surfaces do not leak into Settings or FX", async () => {
  const [settings, fx] = await Promise.all([read("src/pages/settings/SettingsPage.vue"), read("src/pages/fx-rate/FxRatePage.vue")]);
  assert.doesNotMatch(settings, /SettingsCostAnalysisSection|CostAnalysisMaintenance/);
  assert.doesNotMatch(fx, /FxUsdBackfillPanel/);
});

test("Dashboard uses the unified statistics home while provider runtime remains available", async () => {
  const [dashboard, home, group, statisticsService, runtimeTypes, runtime] = await Promise.all([
    read("src/pages/dashboard/DashboardPage.vue"),
    read("src/pages/dashboard/components/DashboardHomeOverview.vue"),
    read("src/components/OperationsChartGroup.vue"),
    read("src/services/statistics.ts"),
    read("src/services/types/providerRuntime.ts"),
    read("src/components/ProviderRuntimeOverview.vue"),
  ]);
  assert.match(dashboard, /DashboardHomeOverview/);
  assert.doesNotMatch(dashboard, /DashboardPeriodOverview/);
  assert.match(home, /DashboardFxRates/);
  assert.match(home, /data-admin-home-block/);
  assert.match(group, /props\.current\.trend/);
  assert.doesNotMatch(group,/combination_ttft/);
  assert.match(statisticsService, /getStatisticsToday/);
  assert.match(statisticsService, /getStatisticsLifetime/);
  assert.doesNotMatch(statisticsService, /getHomeStatistics|getUsageStatistics/);
  assert.match(runtimeTypes, /cancelled_count/);
  assert.match(runtime, /item\.cancelled_count/);
  assert.doesNotMatch(runtimeTypes, /UsageAggregate|runtime_level|channel_api/);
});

test("raw payload bytes remain transient and remote images are never loaded", async () => {
  const [page, payload, worker, store, usage] = await Promise.all([
    read("src/pages/record/RecordPage.vue"),
    read("src/pages/record/composables/useRecordPayload.ts"),
    read("src/pages/record/payload-analysis/workerClient.ts"),
    read("src/store/requestRecordStore.ts"),
    read("src/pages/record/components/RecordUsageCostPanel.vue"),
  ]);
  for (const source of [page, payload, worker, store, usage]) {
    assert.doesNotMatch(source, /localStorage|sessionStorage|indexedDB/);
  }
  assert.doesNotMatch(store, /ArrayBuffer|Blob|artifact|payload|sha256/i);
  assert.match(page, /downloadPayloadArtifact/);
  assert.match(worker, /expectedApplicationBytes/);
  assert.doesNotMatch(usage, /<img\b|fetch\(|new Image\(/);
});

test("Patch contract knows Images identities while keeping image bodies outside patch scope", async () => {
  const [types, manager] = await Promise.all([
    read("src/services/types/requestPatch.ts"),
    read("src/components/request-patch/RequestPatchVariantManager.vue"),
  ]);
  assert.match(types, /"IMAGES_GENERATIONS"/);
  assert.match(types, /"IMAGES_EDITS"/);
  const patchCapable = types.slice(types.indexOf("export type PatchCapableRequestContract"), types.indexOf("export type RequestPatchPlacement"));
  assert.doesNotMatch(patchCapable, /IMAGES_GENERATIONS|IMAGES_EDITS/);
  assert.match(manager, /api\.operations\.includes\("CONVERSATION"\)/);
});
