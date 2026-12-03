import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  DIAGNOSTIC_CASE_OPTIONS,
  defaultDiagnosticCases,
  formatDiagnosticPicos,
  availableDiagnosticCases,
  diagnosticResultFacts,
} from "../src/pages/provider-edit/composables/diagnosticViewModel.ts";

const ROOT = new URL("../", import.meta.url);

test("advanced defaults keep the bounded 6/10 conversation contract and pure image starts empty", () => {
  const defaults = defaultDiagnosticCases(["CONVERSATION"]);
  assert.deepEqual(defaults, [
    "CONVERSATION_TEXT_NON_STREAMING",
    "CONVERSATION_TEXT_STREAMING",
    "CONVERSATION_TOOL_NON_STREAMING",
    "CONVERSATION_TOOL_STREAMING",
  ]);
  const conversation = DIAGNOSTIC_CASE_OPTIONS.filter((item) => item.capability === "CONVERSATION");
  assert.equal(conversation.filter((item) => item.defaultSelected).reduce((sum, item) => sum + item.maxRequests, 0), 6);
  assert.equal(conversation.reduce((sum, item) => sum + item.maxRequests, 0), 10);
  assert.deepEqual(defaultDiagnosticCases(["IMAGE_GENERATION", "IMAGE_EDIT"]), []);
  assert.equal(DIAGNOSTIC_CASE_OPTIONS.some((item) => item.id.includes("STRUCTURED")), false);
});

test("advanced choices intersect model capabilities with each API operation and streaming support", () => {
  const api = (id, operations, supports_streaming = true) => ({ id, operations, supports_streaming });
  const capabilities = ["CONVERSATION", "EMBEDDING", "RERANK"];
  assert.deepEqual(
    availableDiagnosticCases(api("chat_completions", ["CONVERSATION"]), capabilities)
      .filter((item) => item.defaultSelected).map((item) => item.id),
    defaultDiagnosticCases(["CONVERSATION"]),
  );
  assert.deepEqual(
    availableDiagnosticCases(api("embeddings", ["EMBEDDING"]), capabilities).map((item) => item.id),
    ["EMBEDDING_BASIC"],
  );
  assert.deepEqual(
    availableDiagnosticCases(api("rerank", ["RERANK"]), capabilities).map((item) => item.id),
    ["RERANK_BASIC"],
  );
  assert.deepEqual(availableDiagnosticCases(api("images_generations", ["IMAGE_GENERATION"]), capabilities), []);
  assert.deepEqual(availableDiagnosticCases(api("responses", ["CONVERSATION"]), ["EMBEDDING"]), []);
  assert.equal(
    availableDiagnosticCases(api("chat_completions", ["CONVERSATION"], false), ["CONVERSATION"])
      .some((item) => item.id === "CONVERSATION_TEXT_STREAMING"),
    false,
  );
});

test("diagnostic money formatting preserves pico precision beyond Number safety", () => {
  assert.equal(formatDiagnosticPicos("900719925474099300000", "USD"), "USD 900719925.4740993");
  assert.equal(formatDiagnosticPicos("1", "CNY"), "CNY 0.000000000001");
  assert.equal(formatDiagnosticPicos("-1000000000000", "USD"), "USD -1");
});

test("advanced dialog keeps config/results, formal links, cancellation and close guards in one responsive dialog", async () => {
  const [dialog, page, facts] = await Promise.all([
    readFile(new URL("src/pages/provider-edit/components/ProviderDiagnosticDialog.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/composables/useProviderDiagnostics.ts", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/components/DiagnosticResultFacts.vue", ROOT), "utf8"),
  ]);
  assert.match(dialog, /sm:max-w-4xl/);
  assert.match(dialog, /overflow-y-auto/);
  assert.match(dialog, /phase === 'config'/);
  assert.match(dialog, /groupedRows/);
  assert.match(facts, /query: \{ request_id: requestId/);
  assert.match(dialog, /<DiagnosticResultFacts/);
  assert.match(dialog, /controller\.cancel/);
  assert.match(page, /beforeunload/);
  const beforeUnloadHandler = page.match(/const beforeUnload = [\s\S]+?window\.addEventListener/)?.[0] ?? "";
  assert.doesNotMatch(beforeUnloadHandler, /cancelRun/);
  assert.match(dialog, /closeConfirmTitle/);
  assert.match(dialog, /preview_fingerprint|prepareAndStart/);
  assert.match(dialog, /startRun\(true\)/);
  assert.match(dialog, /startRun\(false\)/);
  assert.match(facts, /facts\.requestStatuses/);
  assert.match(facts, /data-diagnostic-assertion/);
  assert.match(facts, /data-diagnostic-billing/);
  assert.match(page, /const confirmLeave[\s\S]*diagnostics\.isRunning\.value/);
  assert.match(page, /onBeforeRouteLeave\(confirmLeave\)/);
  assert.doesNotMatch(page, /diagnostics\.dispose\(\)/);
});

test("received execution, successful transport, failed assertion and failed persistence remain independent", () => {
  const facts = diagnosticResultFacts("FAILED", {
    assertion_status: "FAILED", request_statuses: ["SUCCESS"],
    persistence_statuses: ["FAILED"], billing_confirmed: false,
    known_costs: [], cost_status: "UNKNOWN", unknown_cost_request_count: 1,
    request_ids: ["record-1"],
  });
  assert.equal(facts.receipt, "RECEIVED");
  assert.deepEqual(facts.requestStatuses, ["SUCCESS"]);
  assert.equal(facts.assertion, "FAILED");
  assert.deepEqual(facts.persistenceStatuses, ["FAILED"]);
  assert.equal(facts.billing, "UNCONFIRMED");
  assert.equal(facts.dispatch, "UNKNOWN");
  assert.deepEqual(facts.knownCosts, []);
  assert.equal(facts.costStatus, "UNKNOWN");
  assert.equal(facts.unknownCostRequestCount, 1);
});

test("missing result fields never imply no charge, persisted evidence, passed assertion or upstream dispatch", () => {
  for (const result of [null, undefined, {}]) {
    const facts = diagnosticResultFacts("INTERRUPTED", result);
    assert.equal(facts.dispatch, "UNKNOWN");
    assert.equal(facts.assertion, "UNKNOWN");
    assert.equal(facts.billing, "UNKNOWN");
    assert.deepEqual(facts.requestStatuses, ["UNKNOWN"]);
    assert.deepEqual(facts.persistenceStatuses, ["UNKNOWN"]);
    assert.equal(facts.unknownCostRequestCount, null);
    assert.deepEqual(facts.knownCosts, []);
  }
  assert.equal(diagnosticResultFacts("FAILED", null).receipt, "UNKNOWN");
  assert.equal(diagnosticResultFacts("INTERRUPTED", null).receipt, "UNKNOWN");
  assert.equal(diagnosticResultFacts("RUNNING", null).receipt, "WAITING");
});

test("browser queue and exclusions describe local stage without fabricating upstream facts", () => {
  for (const [status, stage] of [["PENDING", "QUEUED"], ["NOT_EXECUTED", "NOT_STARTED"], ["NOT_APPLICABLE", "EXCLUDED"]]) {
    const facts = diagnosticResultFacts(status, null);
    assert.equal(facts.stage, stage);
    assert.equal(facts.receipt, "NOT_REQUESTED");
    assert.equal(facts.dispatch, "UNKNOWN");
  }
  assert.equal(diagnosticResultFacts("SUCCEEDED", {}).stage, "FINISHED");
  assert.equal(diagnosticResultFacts(undefined, null).stage, "UNKNOWN");
});

test("explicit zero, exact currencies, repeated record links and closed unknown enum values are preserved", () => {
  const facts = diagnosticResultFacts("SUCCEEDED", {
    assertion_status: "PASSED", request_statuses: ["SUCCESS", "FUTURE"],
    persistence_statuses: ["INSERTED", "ALREADY_PERSISTED", "FUTURE"], billing_confirmed: true,
    known_costs: [{ currency: "USD", amount_picos: "0" }, { currency: "CNY", amount_picos: "900719925474099300000" }],
    cost_status: "COMPLETE", unknown_cost_request_count: 0, input_tokens: 0, output_tokens: null, elapsed_ms: 0,
    request_ids: ["a", "a", "", "b"],
  });
  assert.deepEqual(facts.knownCosts, ["USD 0", "CNY 900719925.4740993"]);
  assert.deepEqual(facts.requestIds, ["a", "b"]);
  assert.equal(facts.inputTokens, 0); assert.equal(facts.outputTokens, null); assert.equal(facts.elapsedMs, 0);
  assert.deepEqual(facts.requestStatuses, ["SUCCESS", "UNKNOWN"]);
  assert.deepEqual(facts.persistenceStatuses, ["INSERTED", "ALREADY_PERSISTED", "UNKNOWN"]);
  assert.equal(facts.billing, "CONFIRMED");
});

test("waived costs round-trip the saved reasons without adding unknown requests", () => {
  const facts = diagnosticResultFacts("SUCCEEDED", {
    cost_status: "NOT_BILLABLE", cost_exemptions: ["COST_DISABLED", "NO_EFFECTIVE_RATE_CARD"],
    known_costs: [], unknown_cost_request_count: 0, billing_confirmed: true,
  });
  assert.equal(facts.costStatus, "NOT_BILLABLE");
  assert.deepEqual(facts.costExemptions, ["COST_DISABLED", "NO_EFFECTIVE_RATE_CARD"]);
  assert.equal(facts.unknownCostRequestCount, 0);
  assert.deepEqual(facts.knownCosts, []);
});
