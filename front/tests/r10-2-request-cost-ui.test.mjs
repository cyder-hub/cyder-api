import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const read = (path) => readFile(new URL(path, ROOT), "utf8");

test("V17 request projection expands typed component evidence without legacy DTOs", async () => {
  const [types, usage, cost, table, diagnostics] = await Promise.all([
    read("src/services/types/records.ts"),
    read("src/pages/record/components/RecordUsageCostPanel.vue"),
    read("src/pages/record/composables/recordUsageCost.ts"),
    read("src/pages/record/components/RecordTable.vue"),
    read("src/pages/record/components/RecordDiagnosticsPanel.vue"),
  ]);
  for (const retired of ["ModelKind", "model_kind", "UsageMeter", "UsageAggregate", "usage_fact"]) {
    assert.doesNotMatch(types, new RegExp(retired));
  }
  for (const field of [
    "usage_quantities",
    "image_results",
    "cost_components",
    "cost_lines",
    "unit_amount_picos",
    "credit_settlement",
    "diagnostics",
  ]) {
    assert.match(types, new RegExp(field));
  }
  assert.match(cost, /record\.usage_quantities/);
  assert.match(cost, /record\.cost_lines/);
  assert.match(cost, /line\.unit_amount_picos/);
  assert.match(cost, /line\.amount_picos/);
  assert.match(cost, /summary\.known_source_amount_picos/);
  assert.match(cost, /summary\.usd_amount_picos/);
  assert.match(cost, /rating_status === "FREE"/);
  assert.doesNotMatch(cost, /reduce\(|amount_picos\s*\+/);
  assert.match(usage, /record\.image_results/);
  assert.match(usage, /recordV2\.produced/);
  assert.match(usage, /recordV2\.materialized/);
  assert.match(usage, /recordV2\.delivery/);
  assert.match(usage, /recordV2\.unknownComponents/);
  assert.match(usage, /record\.credit_settlement/);
  assert.doesNotMatch(usage, /<img\b|https?:\/\//i);
  assert.match(table, /single_source_currency/);
  assert.match(table, /mixedCurrencies/);
  assert.match(table, /unknown_component_count === 0/);
  assert.match(table, /record\.api_key_name/);
  assert.match(table, /known_cache_read_input_tokens/);
  assert.match(table, /usageSummary\(record\)/);
  assert.match(table, /timingSummary\(record\)/);
  assert.match(diagnostics, /component_ordinal/);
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
  for (const current of ["page_size", "snapshot_at", "provider_id", "model_id", "api_key_id", "transform_outcome"]) {
    assert.match(query, new RegExp(current));
  }
  assert.match(list, /acceptNumberedPage/);
  assert.match(list, /loadPage/);
  assert.match(store, /snapshotAt/);
  assert.match(table, /<Pagination/);
  assert.match(table, /recordPage\.pagination\.total/);
  assert.match(table, /:key="record\.request_id"/);
  assert.match(table, /@keydown\.enter/);
  assert.match(table, /@keydown\.space\.prevent/);
  assert.match(table, /md:hidden/);
  assert.match(table, /hidden md:block/);
  assert.doesNotMatch(table, /component_ordinal.*v-for/s);
});

test("cost operations use only current status, dashboard, reconciliation, and USD backfill endpoints", async () => {
  const [service, page, types] = await Promise.all([
    read("src/services/costAnalysis.ts"),
    read("src/pages/cost/CostPage.vue"),
    read("src/services/types/costAnalysis.ts"),
  ]);
  for (const endpoint of ["/status", "/dashboard-period", "/reconciliation/run", "/usd-backfill"]) {
    assert.match(service, new RegExp(endpoint.replace("/", "\\/")));
  }
  for (const retired of ["/query", "/facets", "/period-summary", "/requests", "/export", "/rebuild", "/preview"]) {
    assert.doesNotMatch(service, new RegExp(retired.replace("/", "\\/")));
  }
  assert.match(page, /runCostAnalysisReconciliation/);
  assert.match(page, /startCostAnalysisUsdBackfill/);
  assert.match(types, /projection_mode/);
  assert.match(types, /accepting_background_work/);
  assert.doesNotMatch(types, /ModelKind|model_kind|local_cost|calculated_amount_picos/);
});

test("Dashboard restores the historical period operations on current typed evidence", async () => {
  const [dashboard, period, costTypes, runtimeTypes, runtime] = await Promise.all([
    read("src/pages/dashboard/DashboardPage.vue"),
    read("src/pages/dashboard/components/DashboardPeriodOverview.vue"),
    read("src/services/types/costAnalysis.ts"),
    read("src/services/types/providerRuntime.ts"),
    read("src/pages/provider-runtime/ProviderRuntimePage.vue"),
  ]);
  assert.match(dashboard, /DashboardPeriodOverview/);
  assert.match(dashboard, /DashboardFxRates/);
  for (const contract of ["provider_id", "api_key_id", "original_costs", "usage_evidence"]) {
    assert.match(costTypes, new RegExp(contract));
  }
  assert.match(period, /data-dashboard-period-cost-chart/);
  assert.match(period, /data-dashboard-period-request-chart/);
  assert.match(period, /data-dashboard-period-token-chart/);
  assert.match(period, /data-dashboard-usage-evidence/);
  assert.match(period, /top\.cost/);
  assert.match(period, /top\.requests/);
  assert.match(period, /top\.tokens/);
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
