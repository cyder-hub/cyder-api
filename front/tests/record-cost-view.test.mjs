import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  costStatusTone,
  evidenceRuntimeNeedsAttention,
  formatCostInteger,
  formatCostUtc,
  formatPicoAmount,
  normalizeCostFactError,
} from "../src/pages/record/composables/costPresentation.ts";
import { useRecordCost } from "../src/pages/record/composables/useRecordCost.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const translate = (key) => key;

const runtime = (overrides = {}) => ({
  evidence_schema_version: 12,
  lifecycle: "OPEN",
  accepting: true,
  degraded: false,
  gap_total: 0,
  permanent_failures: 0,
  retry_exhausted: 0,
  worker_panics: 0,
  ...overrides,
});

const costView = (requestId, withLocal = true) => ({
  request_id: requestId,
  local: withLocal
    ? {
        created_at: 1,
        fact: {
          schema_version: 2,
          engine_version: 2,
          status: "RATED",
          billing_mode: "METERED",
          non_billable_reason: null,
          context: null,
          calculated: { currency: "USD", amount_picos: 0 },
          known_subtotal: null,
          lines: [],
          issues: [],
          input_fingerprint: "a".repeat(64),
        },
      }
    : null,
  reported: null,
  comparison: {
    state: "INCOMPARABLE",
    difference_picos: null,
    difference_ratio: null,
    reason: "REPORTED_EVIDENCE_MISSING",
  },
  settlement: null,
});

const deferred = () => {
  let resolve;
  let reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
};

test("pico and multiplier presentation is exact, signed, and fails closed outside safe integers", () => {
  assert.equal(formatPicoAmount(0, "USD"), "USD 0.00");
  assert.equal(formatPicoAmount(1, "USD"), "USD 0.000000000001");
  assert.equal(formatPicoAmount(1_500_000_000_000, "USD"), "USD 1.5");
  assert.equal(formatPicoAmount(-250_000_000_000, "USD"), "USD -0.25");
  assert.equal(formatPicoAmount(Number.MAX_SAFE_INTEGER + 1, "USD"), null);
  assert.equal(formatCostInteger(Number.MAX_SAFE_INTEGER), String(Number.MAX_SAFE_INTEGER));
  assert.equal(formatCostInteger(Number.MAX_SAFE_INTEGER + 1), null);
  assert.equal(formatCostUtc(0), "1970-01-01T00:00:00 UTC");
});

test("all five CostFact statuses and global runtime attention have explicit semantics", () => {
  for (const status of [
    "RATED",
    "PARTIALLY_RATED",
    "UNRATED",
    "RATING_FAILED",
    "NOT_BILLABLE",
  ]) {
    assert.match(costStatusTone(status), /text-/);
  }
  assert.equal(evidenceRuntimeNeedsAttention(runtime()), false);
  assert.equal(evidenceRuntimeNeedsAttention(runtime({ gap_total: 1 })), true);
  assert.equal(evidenceRuntimeNeedsAttention(runtime({ accepting: false })), true);
});

test("terminal CostFact DTO exposes stable profile-band-item references without legacy rules", async () => {
  const [types, panel] = await Promise.all([
    readSource("src/services/types/costFacts.ts"),
    readSource("src/pages/record/components/RecordCostPanel.vue"),
  ]);
  assert.match(types, /price_profile: SelectedPriceProfile/);
  assert.match(types, /band_ordinal: number/);
  assert.match(types, /price_item_ordinal: number/);
  assert.match(types, /engine_version: 2/);
  assert.doesNotMatch(types, /band_is_tier|rule_id|promotion/);
  assert.match(panel, /selected_band\.band\.min_total_input_tokens/);
  assert.match(panel, /adjustment_math\.unadjusted_subtotal_picos/);
  assert.match(panel, /line\.price_profile.*line\.band_ordinal.*line\.price_item_ordinal/s);
});

test("CostFact failures retain server diagnostics", () => {
  assert.deepEqual(
    normalizeCostFactError({
      response: { status: 500, data: { code: 1100, msg: "CostFact operation failed" } },
    }),
    { status: 500, code: 1100, message: "CostFact operation failed" },
  );
});

test("rapid Record switches abort old loads and discard late CostFact results", async () => {
  const calls = [];
  const api = {
    getRequestCostFacts(requestId, signal) {
      const call = { requestId, signal, ...deferred() };
      calls.push(call);
      return call.promise;
    },
    getRequestEvidenceRuntime: async () => runtime(),
  };
  const state = useRecordCost(translate, api);
  const first = state.load("request-a");
  const second = state.load("request-b");
  assert.equal(calls[0].signal.aborted, true);

  calls[1].resolve(costView("request-b"));
  calls[0].resolve(costView("request-a"));
  await Promise.all([first, second]);
  assert.equal(state.view.value.request_id, "request-b");
  assert.equal(state.view.value.local.fact.billing_mode, "METERED");
  assert.equal(state.loading.value, false);
});

test("CostFact loading distinguishes empty, error, retry, and reset", async () => {
  let attempt = 0;
  const empty = costView("request-empty", false);
  const state = useRecordCost(translate, {
    async getRequestCostFacts() {
      attempt += 1;
      if (attempt === 1) throw new Error("temporary failure");
      return empty;
    },
    getRequestEvidenceRuntime: async () => runtime(),
  });

  await state.load("request-empty");
  assert.equal(state.view.value, null);
  assert.equal(state.error.value, "temporary failure");
  await state.retry();
  assert.deepEqual(state.view.value, empty);
  assert.equal(state.error.value, null);
  state.reset();
  assert.equal(state.activeRequestId.value, "");
  assert.equal(state.view.value, null);
});

test("Record Cost panel is lazy, responsive, server-authoritative, and single-fact", async () => {
  const [page, drawer, panel, state] = await Promise.all([
    readSource("src/pages/record/RecordPage.vue"),
    readSource("src/pages/record/components/RecordDetailDrawer.vue"),
    readSource("src/pages/record/components/RecordCostPanel.vue"),
    readSource("src/pages/record/composables/useRecordCost.ts"),
  ]);

  assert.match(page, /parsed\.recordTab === "cost"[\s\S]*cost\.load/);
  assert.match(page, /previousTab === "cost"[\s\S]*cost\.reset/);
  assert.match(drawer, /TabsTrigger value="cost"/);
  assert.match(drawer, /RecordCostPanel/);
  assert.match(panel, /view\.local\.fact\.billing_mode/);
  assert.match(panel, /view\.local\.fact\.non_billable_reason/);
  assert.match(panel, /view\.local\.fact\.lines/);
  assert.match(panel, /view\.local\.fact\.issues/);
  assert.match(panel, /comparison\.difference_picos/);
  assert.match(panel, /comparison\.difference_ratio/);
  assert.match(panel, /comparison\.reason/);
  assert.match(panel, /runtime\.globalHelp/);
  assert.match(panel, /settlementAccountAmount/);
  assert.match(panel, /name: 'ApiKey'/);
  assert.match(panel, /name: 'FxRate'/);
  assert.match(panel, /v-if="!view\.settlement"/);
  assert.doesNotMatch(panel, /unknown_exposure_delta|settlementSourceAmount/);
  assert.match(panel, /grid-cols-1/);
  assert.doesNotMatch(panel, /rerate|revision|history|\.reduce\(|calculated\s*[+\-*/]/i);
  assert.match(state, /AbortController/);
  assert.doesNotMatch(state, /post\(|rerate|revision|history/i);
});

test("every active CostFact enum is localized in both languages", async () => {
  const locales = await Promise.all(
    ["en", "zh"].map((locale) =>
      readSource(`src/i18n/locales/${locale}/messages.json`).then(JSON.parse),
    ),
  );
  for (const messages of locales) {
    assert.ok(messages.recordPage.detail.tabs.cost);
    for (const status of ["RATED", "PARTIALLY_RATED", "UNRATED", "RATING_FAILED", "NOT_BILLABLE"]) {
      assert.ok(messages.recordPage.cost.status[status]);
    }
    for (const state of ["ABSENT", "REPORTED", "INVALID", "MISSING"]) {
      assert.ok(messages.recordPage.cost.reportedState[state]);
    }
    for (const state of ["COMPARABLE", "DIFFERENCE_ONLY", "INCOMPARABLE"]) {
      assert.ok(messages.recordPage.cost.comparison.state[state]);
    }
    for (const reason of [
      "LOCAL_ZERO",
      "LOCAL_NOT_RATED",
      "REPORTED_EVIDENCE_MISSING",
      "REPORTED_ABSENT",
      "REPORTED_INVALID",
      "CURRENCY_MISMATCH",
    ]) {
      assert.ok(messages.recordPage.cost.comparison.reason[reason]);
    }
  }
});
