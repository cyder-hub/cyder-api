import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { ref } from "vue";

import {
  buildEmptyDashboardOperationsSection,
  useDashboardData,
} from "../src/pages/dashboard/composables/useDashboardData.ts";
import {
  transformOutcomeBadgeClass,
  useDashboardOperations,
} from "../src/pages/dashboard/composables/useDashboardOperations.ts";
import {
  providerTransformDiagnosticsView,
  providerTransformDiagnosticsWindow,
} from "../src/pages/provider-runtime/composables/transformDiagnosticsPresentation.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const signal = (overrides = {}) => ({
  source_id: 11,
  scope_request_count: 0,
  classified_request_count: 0,
  not_reached_request_count: 0,
  attention_request_count: 0,
  evidence_incomplete_request_count: 0,
  highest_attention_outcome: null,
  highest_attention_request_count: 0,
  ...overrides,
});

test("Provider presentation distinguishes all five operator states", () => {
  assert.equal(providerTransformDiagnosticsView(signal()).state, "no_traffic");
  assert.equal(
    providerTransformDiagnosticsView(
      signal({ scope_request_count: 3, not_reached_request_count: 3 }),
    ).state,
    "not_reached",
  );
  assert.equal(
    providerTransformDiagnosticsView(
      signal({ scope_request_count: 3, classified_request_count: 3 }),
    ).state,
    "healthy",
  );

  const minor = providerTransformDiagnosticsView(
    signal({
      scope_request_count: 8,
      classified_request_count: 8,
      attention_request_count: 3,
      highest_attention_outcome: "CONTROLLED_LOSS_MINOR",
      highest_attention_request_count: 2,
    }),
  );
  assert.equal(minor.state, "attention");
  assert.equal(minor.requestCount, 2);
  assert.equal(minor.canDrillDown, true);

  const mixedSevere = providerTransformDiagnosticsView(
    signal({
      scope_request_count: 8,
      classified_request_count: 8,
      attention_request_count: 5,
      highest_attention_outcome: "FATAL_ERROR",
      highest_attention_request_count: 1,
    }),
  );
  assert.equal(mixedSevere.outcome, "FATAL_ERROR");
  assert.equal(mixedSevere.requestCount, 1);

  const incomplete = providerTransformDiagnosticsView(
    signal({
      scope_request_count: 2,
      classified_request_count: 2,
      attention_request_count: 2,
      evidence_incomplete_request_count: 2,
      highest_attention_outcome: "EVIDENCE_INCOMPLETE",
      highest_attention_request_count: 2,
    }),
  );
  assert.equal(incomplete.state, "evidence_incomplete");
  assert.equal(incomplete.canDrillDown, true);
  assert.throws(
    () =>
      providerTransformDiagnosticsView(
        signal({
          scope_request_count: 1,
          classified_request_count: 1,
          attention_request_count: 1,
        }),
      ),
    /missing its outcome/,
  );
});

test("Provider absolute windows match all four backend window contracts", () => {
  const end = 1_788_291_600_000;
  for (const [window, duration] of [
    ["15m", 900_000],
    ["1h", 3_600_000],
    ["6h", 21_600_000],
    ["24h", 86_400_000],
  ]) {
    assert.deepEqual(
      providerTransformDiagnosticsWindow({ window, generated_at: end }),
      { window_start: end - duration, window_end: end },
    );
  }
});

test("Dashboard keeps server bucket order, limits presentation to Top 5, and weights normal outcomes lightly", () => {
  const section = buildEmptyDashboardOperationsSection();
  section.transform_diagnostics.scope_request_count = 9;
  section.transform_diagnostics.classified_request_count = 9;
  section.transform_diagnostics.outcomes = [
    { outcome: "FATAL_ERROR", request_count: 1 },
    { outcome: "LOSSLESS", request_count: 8 },
  ];
  section.transform_diagnostics.top_issues = Array.from({ length: 7 }, (_, index) => ({
    downstream_protocol: "OPENAI",
    upstream_protocol: index % 2 ? null : "ANTHROPIC",
    outcome: "CONTROLLED_LOSS_MINOR",
    action: "DROP",
    reason_code: "UNSUPPORTED_CONTENT",
    failure_origin: index % 2 ? null : "TARGET_CAPABILITY",
    affected_request_count: 7 - index,
    occurrence_count: 7 - index,
  }));
  const state = useDashboardOperations(ref(section));
  assert.deepEqual(
    state.transformDiagnostics.value.outcomes.map((bucket) => bucket.outcome),
    ["FATAL_ERROR", "LOSSLESS"],
  );
  assert.equal(state.topTransformIssues.value.length, 5);
  assert.equal(state.topTransformIssues.value[0].affected_request_count, 7);
  assert.match(transformOutcomeBadgeClass("FATAL_ERROR"), /red/);
  assert.match(transformOutcomeBadgeClass("LOSSLESS"), /gray/);
});

test("Dashboard API failure remains an explicit whole-section error, never a healthy fallback", async () => {
  const state = useDashboardData({
    api: {
      getSystemDashboard: async () => {
        throw new Error("database unavailable");
      },
    },
    logError: () => {},
  });
  await state.fetchDashboard();
  assert.equal(state.operationsError.value, "database unavailable");
  assert.equal(state.operationsLoading.value, false);
  assert.equal(
    state.operationsSection.value.transform_diagnostics.scope_request_count,
    0,
  );
});

test("Dashboard and Provider desktop/mobile surfaces share helpers without client aggregation", async () => {
  const [dashboard, table, cards, page] = await Promise.all(
    [
      "src/pages/dashboard/components/DashboardOperationsPanel.vue",
      "src/pages/provider-runtime/components/ProviderRuntimeTable.vue",
      "src/pages/provider-runtime/components/ProviderRuntimeCards.vue",
      "src/pages/provider-runtime/ProviderRuntimePage.vue",
    ].map(readSource),
  );
  assert.match(dashboard, /transform_diagnostics\.outcomes/);
  assert.match(dashboard, /topTransformIssues/);
  assert.match(dashboard, /viewTransformOutcome/);
  assert.match(dashboard, /viewTransformIssue/);
  assert.match(dashboard, /unknownUpstream/);
  assert.match(dashboard, /noFailureOrigin/);
  assert.doesNotMatch(dashboard, /\.reduce\(|\.sort\(|\.groupBy\(/);

  for (const surface of [table, cards]) {
    assert.match(surface, /providerTransformDiagnosticsView/);
    assert.match(surface, /viewTransformRecords/);
    assert.match(surface, /canDrillDown/);
  }
  assert.match(table, /providerRuntimePage\.table\.transform/);
  assert.match(cards, /grid-cols-1/);
  assert.match(cards, /xl:hidden/);
  assert.match(cards, /min-w-0/);
  assert.match(cards, /truncate/);
  assert.doesNotMatch(cards, /min-w-\[[4-9][0-9]{2}px\]|w-\[[4-9][0-9]{2}px\]/);
  assert.match(page, /buildProviderTransformRecordLocation/);
  assert.match(page, /providerTransformDiagnosticsWindow/);
  assert.match(page, /@view-transform-records/);
});
