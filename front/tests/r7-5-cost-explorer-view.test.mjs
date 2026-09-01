import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildCostExplorerViewModel,
  formatCostMicros,
  formatCostPicos,
  normalizeCostAnalysisError,
} from "../src/pages/cost/composables/costViewModel.ts";
import { useCostExplorerData } from "../src/pages/cost/composables/useCostExplorerData.ts";
import { saveCostAnalysisCsv } from "../src/services/costAnalysisDownload.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

const range = { start_time: 1_700_000_000_000, end_time: 1_700_086_400_000 };
const routeState = {
  range,
  timezone: "Asia/Shanghai",
  filters: {},
  interval: "HOUR",
  top_n: 5,
};

function freshness() {
  return {
    source_watermark_at: 1_700_086_399_000,
    projected_watermark_at: 1_700_086_398_000,
    freshness_lag_ms: 1_000,
    generated_at: 1_700_086_400_000,
  };
}

function status(overrides = {}) {
  return {
    mode: "READY",
    health: "HEALTHY",
    active_epoch: 1,
    last_success_at: 1_700_086_400_000,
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

const meters = [
  "token.uncached_input",
  "token.cache_write",
  "token.cache_read",
  "token.output",
  "request.count",
  "image.input_count",
  "image.output_count",
];
const details = [
  "reasoning_output_tokens",
  "image_input_tokens",
  "image_output_tokens",
];

function query(overrides = {}) {
  return {
    scope: {
      range,
      effective_timezone: "Asia/Shanghai",
      filters: {},
      currency_scope: "OVERALL_COVERAGE",
    },
    scan_count: 3,
    freshness: freshness(),
    request_coverage: {
      total_request_count: 3,
      dispatched_billable_request_count: 3,
      non_billable_request_count: 0,
      not_dispatched_request_count: 0,
      assigned_currency_request_count: 2,
      unassigned_currency_request_count: 1,
    },
    rating_coverage: {
      rated_request_count: 2,
      partially_rated_request_count: 0,
      unrated_request_count: 1,
      rating_failed_request_count: 0,
      rating_evidence_missing_request_count: 0,
    },
    reported_coverage: {
      configured_request_count: 1,
      valid_reported_request_count: 1,
      missing_reported_request_count: 0,
      invalid_reported_request_count: 0,
      comparable_request_count: 1,
    },
    by_currency: [
      { currency_code: "USD", request_count: 1, rated_request_count: 1, known_cost_micros: 2_000_000 },
      { currency_code: "CNY", request_count: 1, rated_request_count: 1, known_cost_micros: 3_000_000 },
    ],
    money: null,
    usage_meters: meters.map((meter) => ({
      meter,
      value: { known_sum: 11, known_value_count: 2, applicable_value_count: 3 },
    })),
    usage_details: details.map((detail) => ({
      detail,
      value: { known_sum: 7, known_value_count: 1, applicable_value_count: 2 },
    })),
    trend: [],
    top: [],
    gaps: [],
    reported_comparison: null,
    ...overrides,
  };
}

function moneyQuery(overrides = {}) {
  return query({
    scope: {
      range,
      effective_timezone: "Asia/Shanghai",
      filters: { currency_code: "USD" },
      currency_scope: "SINGLE_CURRENCY",
    },
    by_currency: [
      { currency_code: "USD", request_count: 3, rated_request_count: 2, known_cost_micros: 4_000_000 },
    ],
    money: {
      currency_code: "USD",
      contributions: [
        { kind: "COMPLETE_RATED", request_count: 2, amount_micros: 3_000_000 },
      ],
      complete_cost_micros: 3_000_000,
      known_cost_micros: 3_000_000,
      average_rated_cost_micros: 1_500_000,
      known_cost_per_billable_request_micros: 1_000_000,
    },
    ...overrides,
  });
}

function facets() {
  return {
    scope: query().scope,
    scan_count: 0,
    freshness: freshness(),
    facets: {
      api_keys: [],
      providers: [],
      models: [],
      sources: [],
      logical_models: [],
      direct_request_count: 0,
      unresolved_logical_request_count: 0,
      unknown_namespace_request_count: 0,
      currencies: [],
      unassigned_currency_request_count: 0,
    },
  };
}

function requestPage() {
  return { scope: query().scope, freshness: freshness(), items: [], next_cursor: null };
}

function api(overrides = {}) {
  return {
    getCostAnalysisStatus: async () => status(),
    getCostAnalysisFacets: async () => facets(),
    queryCostAnalysis: async () => query(),
    getCostAnalysisRequests: async () => requestPage(),
    previewCostAnalysisExport: async () => ({
      exact_row_count: 1,
      range,
      effective_timezone: "Asia/Shanghai",
      contains_sensitive_metadata: true,
      filter_fingerprint: "fingerprint",
    }),
    downloadCostAnalysisCsv: async () => ({
      blob: new Blob(["request_id\nfixture\n"]),
      filename: "cyder-cost-analysis-20260825T120000Z.csv",
      content_type: "text/csv; charset=utf-8",
      content_length: 19,
    }),
    previewCostAnalysisReconciliation: async () => ({
      range,
      limit: 500,
      dry_run: true,
      counts: {
        scanned: 1,
        pending: 1,
        repaired: 0,
        failed: 0,
        missing_projection: 1,
        fingerprint_conflict: 0,
        corrupt_child: 0,
        invalid_reference: 0,
      },
    }),
    runCostAnalysisReconciliation: async () => ({
      range,
      limit: 500,
      dry_run: false,
      counts: {
        scanned: 1,
        pending: 1,
        repaired: 1,
        failed: 0,
        missing_projection: 1,
        fingerprint_conflict: 0,
        corrupt_child: 0,
        invalid_reference: 0,
      },
    }),
    rebuildCostAnalysisProjection: async () => ({ outcome: "STARTED", projection_epoch: 2 }),
    ...overrides,
  };
}

test("Cost Explorer view model covers coverage-only, currency, empty, unknown, lower-bound, mismatch, degraded, and rebuilding states", () => {
  const coverage = buildCostExplorerViewModel(status(), query());
  assert.equal(coverage.analysis_visible, true);
  assert.equal(coverage.currency_state, "MIXED");
  assert.equal(coverage.selected_currency, null);
  assert.equal(coverage.known_cost_state, "UNAVAILABLE");
  assert.equal(coverage.usage_meter_count, 7);
  assert.equal(coverage.usage_detail_count, 3);

  const selected = buildCostExplorerViewModel(status(), moneyQuery());
  assert.equal(selected.currency_state, "SINGLE");
  assert.equal(selected.selected_currency, "USD");
  assert.equal(selected.known_cost_state, "COMPLETE");

  const empty = buildCostExplorerViewModel(
    status(),
    query({
      request_coverage: { ...query().request_coverage, total_request_count: 0 },
      by_currency: [],
    }),
  );
  assert.equal(empty.empty, true);
  assert.equal(empty.currency_state, "EMPTY");

  const onlyUnknown = buildCostExplorerViewModel(
    status(),
    query({
      request_coverage: {
        ...query().request_coverage,
        total_request_count: 2,
        assigned_currency_request_count: 0,
        unassigned_currency_request_count: 2,
      },
      by_currency: [],
    }),
  );
  assert.equal(onlyUnknown.currency_state, "ONLY_UNKNOWN");

  const lowerBound = buildCostExplorerViewModel(
    status(),
    moneyQuery({
      money: {
        ...moneyQuery().money,
        contributions: [
          { kind: "PARTIALLY_RATED_KNOWN", request_count: 1, amount_micros: 10 },
          { kind: "RATING_FAILED_KNOWN", request_count: 1, amount_micros: 5 },
        ],
      },
      reported_comparison: {
        comparable_request_count: 1,
        local_cost_micros: 10,
        reported_cost_micros: 12,
        difference_micros: 2,
        absolute_difference_micros: 2,
        relative_difference_ppm: 200_000,
      },
    }),
  );
  assert.equal(lowerBound.known_cost_state, "LOWER_BOUND");
  assert.equal(lowerBound.has_partially_rated_known, true);
  assert.equal(lowerBound.has_rating_failed_known, true);
  assert.equal(lowerBound.reported_state, "MISMATCH");
  assert.equal(buildCostExplorerViewModel(status({ health: "DEGRADED" }), query()).projection, "DEGRADED");

  const rebuilding = buildCostExplorerViewModel(status({ mode: "REBUILDING" }), moneyQuery());
  assert.equal(rebuilding.projection, "REBUILDING");
  assert.equal(rebuilding.analysis_visible, false);
});

test("Cost amount presentation is exact for safe micros and picos and fails closed otherwise", () => {
  assert.equal(formatCostMicros(1_234_567, "USD"), "USD 1.234567");
  assert.equal(formatCostMicros(-1_500_000, "USD"), "USD -1.5");
  assert.equal(formatCostPicos(1_234_567_890_123, "CNY"), "CNY 1.234567890123");
  assert.equal(formatCostPicos(Number.MAX_SAFE_INTEGER + 1, "USD"), null);
  assert.equal(formatCostMicros(null, "USD"), null);
  assert.equal(formatCostMicros(0, null), null);
});

test("Cost Explorer data keeps partial endpoint failures independent and avoids stale analysis while rebuilding", async () => {
  const scopeError = { response: { status: 422, data: { code: 1517, msg: "QUERY_SCOPE_TOO_LARGE" } } };
  const explorer = useCostExplorerData({
    api: api({ queryCostAnalysis: async () => Promise.reject(scopeError) }),
  });
  await explorer.load(routeState);

  assert.equal(explorer.status.value.mode, "READY");
  assert.ok(explorer.facets.value);
  assert.ok(explorer.requests.value);
  assert.equal(explorer.query.value, null);
  assert.equal(explorer.queryError.value.scope_too_large, true);
  assert.equal(explorer.busy.value, false);

  let analysisCalls = 0;
  const rebuilding = useCostExplorerData({
    api: api({
      getCostAnalysisStatus: async () => status({ mode: "REBUILDING" }),
      getCostAnalysisFacets: async () => { analysisCalls += 1; return facets(); },
      queryCostAnalysis: async () => { analysisCalls += 1; return query(); },
      getCostAnalysisRequests: async () => { analysisCalls += 1; return requestPage(); },
    }),
  });
  await rebuilding.load(routeState);
  assert.equal(analysisCalls, 0);
  assert.equal(rebuilding.query.value, null);
  assert.equal(rebuilding.requests.value, null);
});

test("Cost Explorer async loads discard stale generations and recovery actions have deterministic success and conflict states", async () => {
  let releaseFirst;
  const first = new Promise((resolve) => { releaseFirst = resolve; });
  let statusCalls = 0;
  const client = api({
    getCostAnalysisStatus: async () => {
      statusCalls += 1;
      if (statusCalls === 1) return first;
      return status({ active_epoch: 2 });
    },
  });
  const explorer = useCostExplorerData({ api: client });
  const oldLoad = explorer.load(routeState);
  const currentLoad = explorer.load(routeState);
  await currentLoad;
  releaseFirst(status({ active_epoch: 1 }));
  await oldLoad;
  assert.equal(explorer.status.value.active_epoch, 2);

  await explorer.previewExport(routeState);
  assert.equal(explorer.exportPreview.value.exact_row_count, 1);
  const download = await explorer.downloadExport(routeState);
  assert.equal(download.filename, "cyder-cost-analysis-20260825T120000Z.csv");

  await explorer.previewReconciliation(routeState);
  assert.equal(explorer.reconciliation.value.dry_run, true);
  assert.equal(await explorer.runReconciliation(routeState), true);
  assert.equal(explorer.reconciliation.value.counts.repaired, 1);

  const conflict = useCostExplorerData({
    api: api({
      runCostAnalysisReconciliation: async () => {
        throw { response: { status: 409, data: { code: 1520, msg: "COST_ANALYSIS_REBUILD_IN_PROGRESS" } } };
      },
      rebuildCostAnalysisProjection: async () => {
        throw { response: { status: 409, data: { code: 1520, msg: "COST_ANALYSIS_REBUILD_IN_PROGRESS" } } };
      },
    }),
  });
  assert.equal(await conflict.runReconciliation(routeState), false);
  assert.equal(conflict.reconciliationError.value.rebuild_in_progress, true);
  assert.equal(await conflict.startRebuild(routeState), false);
  assert.equal(conflict.rebuildError.value.rebuild_in_progress, true);
  assert.equal(conflict.rebuildLoading.value, false);
});

test("Cost CSV browser save is confirmed, fixed-name, and always cleans the URL and anchor", () => {
  const events = [];
  const anchor = {
    href: "",
    download: "",
    rel: "",
    click: () => events.push("click"),
    remove: () => events.push("remove"),
  };
  saveCostAnalysisCsv(
    {
      blob: new Blob(["csv"]),
      filename: "cyder-cost-analysis-20260825T120000Z.csv",
    },
    {
      createObjectURL: () => "blob:cost",
      revokeObjectURL: (url) => events.push(`revoke:${url}`),
      createAnchor: () => anchor,
      appendAnchor: () => events.push("append"),
    },
  );
  assert.equal(anchor.download, "cyder-cost-analysis-20260825T120000Z.csv");
  assert.equal(anchor.rel, "noopener");
  assert.deepEqual(events, ["append", "click", "remove", "revoke:blob:cost"]);
});

test("Cost Explorer page exposes the complete operator surface without frontend cost aggregation", async () => {
  const [files, viewModelSource] = await Promise.all([
    Promise.all(
    [
      "src/pages/cost/CostPage.vue",
      "src/pages/cost/components/CostFilterPanel.vue",
      "src/pages/cost/components/CostFreshnessPanel.vue",
      "src/pages/cost/components/CostAnalysisOverview.vue",
      "src/pages/cost/components/CostAnalysisCharts.vue",
      "src/pages/cost/components/CostRequestList.vue",
      "src/pages/cost/components/CostRequestDrawer.vue",
      "src/pages/cost/components/CostExportDialog.vue",
      "src/pages/cost/components/CostRecoveryDialog.vue",
    ].map(readSource),
    ),
    readSource("src/pages/cost/composables/costViewModel.ts"),
  ]);
  const [page, filters, freshnessPanel, overview, charts, requests, drawer, exportDialog, recovery] = files;
  const scoped = `${files.join("\n")}\n${viewModelSource}`;

  assert.match(page, /explorer\.status\.value\?\.mode === "READY"/);
  assert.match(page, /v-if="analysisEnabled"/);
  assert.match(freshnessPanel, /costPage\.projection\.lag/);
  for (const key of [
    "apiKeyId", "providerId", "modelId", "sourceId", "logicalModelId",
    "requestedNamespace", "requestedVariant", "downstreamProtocol",
    "upstreamProtocol", "modelKind", "requestStatus", "usageCompleteness",
    "usageFinality", "ratingStatus", "currency", "interval", "topN",
  ]) assert.ok(filters.includes(key), `${key} filter is wired`);

  assert.match(overview, /v-if="!query\.money"/);
  assert.match(overview, /viewModel\.currency_state === 'ONLY_UNKNOWN'/);
  assert.match(viewModelSource, /PARTIALLY_RATED_KNOWN/);
  assert.match(viewModelSource, /RATING_FAILED_KNOWN/);
  assert.match(overview, /COST_ANALYSIS_USAGE_METERS/);
  assert.match(overview, /COST_ANALYSIS_USAGE_DETAILS/);
  assert.match(overview, /topDimensions/);
  assert.match(overview, /reported_comparison/);
  assert.doesNotMatch(overview, /\.reduce\(/);

  assert.match(charts, /effective_timezone/);
  assert.match(charts, /bucket_start_ms/);
  assert.match(charts, /partial_start \|\| bucket\.partial_end/);
  assert.match(charts, /v-if="costOption"/);
  assert.match(requests, /class="space-y-3 md:hidden"/);
  assert.match(requests, /class="hidden[^\"]*md:block"/);
  assert.match(drawer, /isDesktop \? 'right' : 'bottom'/);
  assert.match(exportDialog, /preview\.exact_row_count/);
  assert.match(exportDialog, /preview\.effective_timezone/);
  assert.match(exportDialog, /costPage\.export\.sensitiveWarning/);
  assert.match(recovery, /preview[\s\S]*run[\s\S]*rebuild/);
  assert.doesNotMatch(scoped, /known_cost\s*[+*]|amount_(?:micros|picos)\s*[+*]|\.reduce\(/);
});

test("Cost error normalization preserves all stable recovery codes", () => {
  for (const [code, key] of [
    [1517, "scope_too_large"],
    [1518, "projection_unavailable"],
    [1519, "export_too_large"],
    [1520, "rebuild_in_progress"],
    [1521, "amount_out_of_range"],
  ]) {
    const normalized = normalizeCostAnalysisError({
      response: { status: 422, data: { code, msg: `error-${code}` } },
    });
    assert.equal(normalized[key], true);
    assert.equal(normalized.message, `error-${code}`);
  }
});
