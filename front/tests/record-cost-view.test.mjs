import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  costStatusTone,
  evidenceRuntimeNeedsAttention,
  formatCostInteger,
  formatCostUtc,
  formatPicoAmount,
  formatPpmMultiplier,
  normalizeCostFactError,
  validateRerateReason,
} from "../src/pages/record/composables/costPresentation.ts";
import { useRecordCost } from "../src/pages/record/composables/useRecordCost.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");
const translate = (key) => key;

const runtime = (overrides = {}) => ({
  evidence_schema_version: 10,
  lifecycle: "OPEN",
  accepting: true,
  degraded: false,
  gap_total: 0,
  permanent_failures: 0,
  retry_exhausted: 0,
  worker_panics: 0,
  ...overrides,
});

const history = (requestId, revision = 1) => ({
  request_id: requestId,
  latest: {
    revision,
    created_at: 1,
    fact: {
      schema_version: 1,
      engine_version: 1,
      trigger: revision === 1 ? "INITIAL" : "MANUAL_RERATE",
      reason: revision === 1 ? null : "audit",
      status: "RATED",
      context: null,
      calculated: { currency: "USD", amount_picos: 0 },
      known_subtotal: null,
      lines: [],
      issues: [],
      input_fingerprint: "a".repeat(64),
    },
  },
  history: [],
  reported: null,
  comparison: {
    state: "INCOMPARABLE",
    difference_picos: null,
    difference_ratio: null,
    reason: "REPORTED_EVIDENCE_MISSING",
  },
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
  assert.equal(formatPpmMultiplier(1_000_000), "×1.00");
  assert.equal(formatPpmMultiplier(750_000), "×0.75");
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

test("rerate reasons and 409 unavailable evidence follow the server contract", () => {
  assert.equal(validateRerateReason(""), "REQUIRED");
  assert.equal(validateRerateReason("   "), "REQUIRED");
  assert.equal(validateRerateReason("a".repeat(500)), null);
  assert.equal(validateRerateReason("😀".repeat(500)), null);
  assert.equal(validateRerateReason("a".repeat(501)), "TOO_LONG");
  assert.equal(validateRerateReason("audit\nreason"), "CONTROL");

  const normalized = normalizeCostFactError({
    response: { status: 409, data: { code: 1516, msg: "evidence unavailable" } },
  });
  assert.equal(normalized.unavailableEvidence, true);
  assert.equal(normalized.message, "evidence unavailable");
  assert.equal(
    normalizeCostFactError({ response: { status: 500, data: { code: 1100, msg: "CostFact operation failed" } } }).message,
    "CostFact operation failed",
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
    rerateRequestCostFacts: async () => ({ ...history("unused"), created: true }),
    getRequestEvidenceRuntime: async () => runtime(),
  };
  const state = useRecordCost(translate, api);
  const first = state.load("request-a");
  const second = state.load("request-b");
  assert.equal(calls[0].signal.aborted, true);

  calls[1].resolve(history("request-b", 2));
  calls[0].resolve(history("request-a", 1));
  await Promise.all([first, second]);
  assert.equal(state.history.value.request_id, "request-b");
  assert.equal(state.history.value.latest.revision, 2);
  assert.equal(state.historyLoading.value, false);
});

test("CostFact loading distinguishes empty, error, retry, and reset", async () => {
  let attempt = 0;
  const empty = { ...history("request-empty"), latest: null, history: [] };
  const state = useRecordCost(translate, {
    async getRequestCostFacts() {
      attempt += 1;
      if (attempt === 1) throw new Error("temporary failure");
      return empty;
    },
    rerateRequestCostFacts: async () => ({ ...empty, created: false }),
    getRequestEvidenceRuntime: async () => runtime(),
  });

  await state.load("request-empty");
  assert.equal(state.history.value, null);
  assert.equal(state.historyError.value, "temporary failure");
  await state.retry();
  assert.deepEqual(state.history.value, empty);
  assert.equal(state.historyError.value, null);
  state.reset();
  assert.equal(state.activeRequestId.value, "");
  assert.equal(state.history.value, null);
});

test("rerate refreshes history for created and reused fingerprints and preserves failures", async () => {
  let created = true;
  let rerateFailure = null;
  let runtimeLoads = 0;
  const initial = history("request-rerate", 1);
  const state = useRecordCost(translate, {
    getRequestCostFacts: async () => initial,
    async rerateRequestCostFacts(_requestId, payload) {
      if (rerateFailure) throw rerateFailure;
      assert.equal(payload.reason, "operator audit");
      return { ...history("request-rerate", created ? 2 : 1), created };
    },
    async getRequestEvidenceRuntime() {
      runtimeLoads += 1;
      return runtime();
    },
  });
  await state.load("request-rerate");

  let outcome = await state.rerate("  operator audit  ");
  assert.equal(outcome.result.created, true);
  assert.equal(state.rerateOutcome.value, "CREATED");
  assert.equal(state.history.value.latest.revision, 2);

  created = false;
  outcome = await state.rerate("operator audit");
  assert.equal(outcome.result.created, false);
  assert.equal(state.rerateOutcome.value, "REUSED");

  rerateFailure = {
    response: { status: 409, data: { code: 1516, msg: "evidence unavailable" } },
  };
  await state.rerate("operator audit");
  assert.equal(state.rerateUnavailable.value, true);
  assert.equal(state.rerateError.value, "evidence unavailable");
  assert.equal(state.history.value.latest.revision, 1);
  assert.equal(runtimeLoads, 3);
});

test("Record Cost panel is lazy, responsive, server-authoritative, and fully typed", async () => {
  const [page, drawer, panel, revision, state] = await Promise.all([
    readSource("src/pages/record/RecordPage.vue"),
    readSource("src/pages/record/components/RecordDetailDrawer.vue"),
    readSource("src/pages/record/components/RecordCostPanel.vue"),
    readSource("src/pages/record/components/RecordCostRevisionCard.vue"),
    readSource("src/pages/record/composables/useRecordCost.ts"),
  ]);

  assert.match(page, /parsed\.recordTab === "cost"[\s\S]*cost\.load/);
  assert.match(page, /previousTab === "cost"[\s\S]*cost\.reset/);
  assert.match(drawer, /TabsTrigger value="cost"/);
  assert.match(drawer, /RecordCostPanel/);
  assert.match(panel, /knownSubtotalHelp/);
  assert.match(panel, /comparison\.difference_picos/);
  assert.match(panel, /comparison\.difference_ratio/);
  assert.match(panel, /comparison\.reason/);
  assert.match(panel, /process-wide|process-wide counters|runtime\.globalHelp/);
  assert.match(panel, /role="alert"/);
  assert.match(panel, /reasonLength/);
  assert.match(panel, /grid-cols-1/);
  assert.match(revision, /revision\.fact\.lines/);
  assert.match(revision, /revision\.fact\.issues/);
  assert.match(revision, /bindingSnapshot/);
  assert.match(revision, /versionSnapshot/);
  assert.match(revision, /promotionSnapshot/);
  assert.match(revision, /pricingSnapshot/);
  assert.doesNotMatch(panel, /\.reduce\(|calculated\s*[+\-*/]|known_subtotal\s*[+\-*/]/);
  assert.match(state, /AbortController/);
  assert.match(state, /result\.created \? "CREATED" : "REUSED"/);
});

test("every CostFact enum and rerate outcome is localized in both languages", async () => {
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
    for (const state of [
      "RESOLVED",
      "MISSING_BINDING",
      "MISSING_EFFECTIVE_VERSION",
      "RESOLUTION_FAILED",
    ]) {
      assert.ok(messages.recordPage.cost.contextState[state]);
    }
    for (const code of [
      "MISSING_BINDING",
      "MISSING_EFFECTIVE_VERSION",
      "MISSING_USAGE",
      "MISSING_PRICE",
      "TIER_BASIS_UNAVAILABLE",
      "OVERFLOW",
      "CONTEXT_RESOLUTION_FAILED",
      "INTERNAL_RATING_FAILURE",
    ]) {
      assert.ok(messages.recordPage.cost.issueCodes[code]);
    }
    for (const outcome of ["CREATED", "REUSED"]) {
      assert.ok(messages.recordPage.cost.rerate.outcome[outcome]);
    }
  }
});
