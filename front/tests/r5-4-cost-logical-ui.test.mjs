import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  applyCostRoutePatch,
  buildCostRouteQuery,
  parseCostRouteState,
} from "../src/pages/cost/composables/useCostRouteState.ts";
import {
  costLogicalBucketKey,
  costTopRowKey,
} from "../src/pages/cost/composables/costLogicalIdentity.ts";
import {
  buildCostExplorerViewModel,
  normalizeCostAnalysisError,
} from "../src/pages/cost/composables/costViewModel.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

const range = { start_time: 1_700_000_000_000, end_time: 1_700_086_400_000 };

function freshness() {
  return {
    source_watermark_at: range.end_time - 2_000,
    projected_watermark_at: range.end_time - 3_000,
    freshness_lag_ms: 1_000,
    generated_at: range.end_time,
  };
}

function status(overrides = {}) {
  return {
    mode: "READY",
    health: "HEALTHY",
    active_epoch: 2,
    last_success_at: range.end_time,
    last_reconciliation_at: null,
    last_rebuild_started_at: null,
    last_rebuild_completed_at: null,
    last_observed_pending: 0,
    last_observed_scanned: 0,
    last_observed_repaired: 0,
    last_observed_failed: 0,
    consecutive_failures: 0,
    last_safe_error_code: null,
    freshness: freshness(),
    ...overrides,
  };
}

function query() {
  return {
    scope: {
      range,
      effective_timezone: "UTC",
      filters: { currency_code: "USD" },
      currency_scope: "SINGLE_CURRENCY",
    },
    scan_count: 1,
    freshness: freshness(),
    request_coverage: {
      total_request_count: 1,
      dispatched_billable_request_count: 1,
      non_billable_request_count: 0,
      not_dispatched_request_count: 0,
      assigned_currency_request_count: 1,
      unassigned_currency_request_count: 0,
    },
    rating_coverage: {
      rated_request_count: 1,
      partially_rated_request_count: 0,
      unrated_request_count: 0,
      rating_failed_request_count: 0,
      rating_evidence_missing_request_count: 0,
    },
    reported_coverage: {
      configured_request_count: 0,
      valid_reported_request_count: 0,
      missing_reported_request_count: 0,
      invalid_reported_request_count: 0,
      comparable_request_count: 0,
    },
    by_currency: [
      {
        currency_code: "USD",
        request_count: 1,
        rated_request_count: 1,
        known_cost_micros: 25,
      },
    ],
    money: {
      currency_code: "USD",
      contributions: [
        { kind: "COMPLETE_RATED", request_count: 1, amount_micros: 25 },
      ],
      complete_cost_micros: 25,
      known_cost_micros: 25,
      average_rated_cost_micros: 25,
      known_cost_per_billable_request_micros: 25,
    },
    usage_meters: [],
    usage_details: [],
    trend: [],
    top: [],
    gaps: [],
    reported_comparison: null,
  };
}

test("Cost Logical filters round-trip with physical filters and scope changes reset cursor", () => {
  const route = {
    start_time: String(range.start_time),
    end_time: String(range.end_time),
    timezone: "UTC",
    provider_id: "7",
    model_id: "8",
    source_id: "9",
    logical_model_id: "41",
    requested_model_namespace: "LOGICAL",
    requested_model_variant: "SUFFIX",
    interval: "HOUR",
    top_n: "10",
    cursor: "opaque",
  };
  const parsed = parseCostRouteState(route, range.end_time, "UTC");
  assert.deepEqual(buildCostRouteQuery(parsed.state), route);
  assert.equal(parsed.state.filters.provider_id, 7);
  assert.equal(parsed.state.filters.logical_model_id, 41);
  assert.equal(parsed.state.filters.requested_model_namespace, "LOGICAL");
  assert.equal(parsed.state.filters.requested_model_variant, "SUFFIX");

  const crossFiltered = applyCostRoutePatch(parsed.state, {
    filters: { model_id: 88 },
  });
  assert.equal(crossFiltered.cursor, undefined);
  assert.equal(crossFiltered.filters.logical_model_id, 41);
  assert.equal(crossFiltered.filters.model_id, 88);
});

test("Logical Top rows use tagged stable keys without sentinel IDs", () => {
  const logical = {
    kind: "LOGICAL_MODEL",
    logical_model_id: 41,
    snapshot_label: "renamed-at-request-time",
    exists: false,
  };
  assert.equal(costLogicalBucketKey(logical), "LOGICAL_MODEL:41");
  assert.equal(costLogicalBucketKey({ kind: "DIRECT" }), "DIRECT");
  assert.equal(
    costLogicalBucketKey({ kind: "UNRESOLVED_LOGICAL" }),
    "UNRESOLVED_LOGICAL",
  );
  assert.equal(costLogicalBucketKey({ kind: "UNKNOWN" }), "UNKNOWN");
  assert.equal(
    costTopRowKey({
      dimension: "LOGICAL_MODEL",
      bucket: logical,
      request_count: 2,
      rated_request_count: 2,
      known_cost_micros: 10,
    }),
    "LOGICAL_MODEL:LOGICAL_MODEL:41",
  );
  assert.equal(
    costTopRowKey({
      dimension: "MODEL",
      id: 8,
      snapshot_label: "physical",
      request_count: 1,
      rated_request_count: 1,
      known_cost_micros: 5,
    }),
    "MODEL:8",
  );
});

test("Cost Top, facets, request drawer, and export preview keep identity layers explicit", async () => {
  const [types, filters, overview, list, drawer, exportDialog, page] = await Promise.all([
    readSource("src/services/types/costAnalysis.ts"),
    readSource("src/pages/cost/components/CostFilterPanel.vue"),
    readSource("src/pages/cost/components/CostAnalysisOverview.vue"),
    readSource("src/pages/cost/components/CostRequestList.vue"),
    readSource("src/pages/cost/components/CostRequestDrawer.vue"),
    readSource("src/pages/cost/components/CostExportDialog.vue"),
    readSource("src/pages/cost/CostPage.vue"),
  ]);

  assert.match(types, /\| "LOGICAL_MODEL"/);
  assert.match(types, /kind: "DIRECT"/);
  assert.match(types, /kind: "UNRESOLVED_LOGICAL"/);
  assert.match(types, /kind: "UNKNOWN"/);
  assert.match(types, /logical_models: CostAnalysisLogicalFacetOption\[\]/);
  assert.match(filters, /direct_request_count/);
  assert.match(filters, /unresolved_logical_request_count/);
  assert.match(filters, /unknown_namespace_request_count/);
  assert.match(filters, /logicalFilterChips/);
  assert.match(overview, /"PROVIDER"[\s\S]*"MODEL"[\s\S]*"API_KEY"[\s\S]*"SOURCE"[\s\S]*"LOGICAL_MODEL"/);
  assert.match(overview, /row\.bucket\.snapshot_label/);
  assert.match(overview, /!row\.bucket\.exists/);
  assert.match(overview, /costTopRowKey\(row\)/);
  assert.match(list, /presentRequestIdentity\(item\.requested_model, item\.logical_model\)/);
  assert.match(list, /provider_name, item\.model_public_name, item\.source_name/);
  assert.match(drawer, /request\.requested_model\.namespace/);
  assert.match(drawer, /request\.provider_name/);
  assert.match(drawer, /request\.model_public_name/);
  assert.match(drawer, /request\.source_name/);
  assert.match(exportDialog, /costPage\.export\.requestedIdentity/);
  assert.match(exportDialog, /costPage\.export\.logicalIdentity/);
  assert.match(exportDialog, /costPage\.export\.physicalIdentity/);
  assert.match(page, /const exportState = ref<CostRouteState \| null>/);
  assert.match(page, /explorer\.previewExport\(exportState\.value\)/);
  assert.match(page, /explorer\.downloadExport\(exportState\.value\)/);
});

test("conflicting Logical filters preserve the backend validation message", () => {
  const normalized = normalizeCostAnalysisError({
    response: {
      status: 400,
      data: {
        code: 1001,
        msg: "logical_model_id conflicts with requested_model_namespace=DIRECT",
      },
    },
  });
  assert.equal(normalized.status, 400);
  assert.equal(normalized.code, 1001);
  assert.equal(
    normalized.message,
    "logical_model_id conflicts with requested_model_namespace=DIRECT",
  );
  assert.equal(normalized.scope_too_large, false);
  assert.equal(normalized.projection_unavailable, false);
});

test("projection view model distinguishes ready, rebuilding, and failed recovery states", () => {
  const ready = buildCostExplorerViewModel(status(), query());
  assert.equal(ready.projection, "READY");
  assert.equal(ready.analysis_visible, true);

  const rebuilding = buildCostExplorerViewModel(
    status({ mode: "REBUILDING" }),
    query(),
  );
  assert.equal(rebuilding.projection, "REBUILDING");
  assert.equal(rebuilding.analysis_visible, false);

  const failed = buildCostExplorerViewModel(
    status({
      mode: "REBUILD_FAILED",
      health: "DEGRADED",
      last_safe_error_code: "COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED",
    }),
    query(),
  );
  assert.equal(failed.projection, "REBUILD_FAILED");
  assert.equal(failed.analysis_visible, false);
});

test("migration-required recovery is explicit and rebuild remains user-triggered", async () => {
  const [freshness, recovery, page, data] = await Promise.all([
    readSource("src/pages/cost/components/CostFreshnessPanel.vue"),
    readSource("src/pages/cost/components/CostRecoveryDialog.vue"),
    readSource("src/pages/cost/CostPage.vue"),
    readSource("src/pages/cost/composables/useCostExplorerData.ts"),
  ]);
  assert.match(freshness, /COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED/);
  assert.match(freshness, /costPage\.projection\.upgradeRebuildRequired/);
  assert.match(recovery, /costPage\.recovery\.upgradeRebuildDescription/);
  assert.match(recovery, /@click="emit\('rebuild'\)"/);
  assert.doesNotMatch(page, /onMounted\([^)]*startRebuild|watch\([^)]*startRebuild/);
  assert.match(page, /@rebuild="startRebuild"/);
  assert.match(data, /rebuildCostAnalysisProjection\(\{\}, startAction\(\)\)/);
  assert.match(data, /rebuildCostAnalysisProjection[\s\S]*await load\(state\)/);
});

test("both locales cover Logical Cost and rebuild-required operator copy", async () => {
  const [en, zh] = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);
  for (const messages of [en, zh]) {
    assert.ok(messages.costPage.filter.logicalModel);
    assert.ok(messages.costPage.filter.requestedNamespace);
    assert.ok(messages.costPage.filter.requestedVariant);
    assert.ok(messages.costPage.logicalBucket.direct);
    assert.ok(messages.costPage.logicalBucket.unresolved);
    assert.ok(messages.costPage.logicalBucket.unknown);
    assert.ok(messages.costPage.logicalBucket.deleted);
    assert.ok(messages.costPage.projection.upgradeRebuildRequired);
    assert.ok(messages.costPage.recovery.upgradeRebuildDescription);
    assert.ok(messages.costPage.export.requestedIdentity);
    assert.ok(messages.costPage.export.logicalIdentity);
    assert.ok(messages.costPage.export.physicalIdentity);
  }
});
