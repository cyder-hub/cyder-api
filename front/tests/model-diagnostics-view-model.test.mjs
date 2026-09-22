import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  DIAGNOSTIC_CASE_OPTIONS,
  defaultDiagnosticCases,
  formatDiagnosticPicos,
  availableDiagnosticCases,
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
  const [dialog, page] = await Promise.all([
    readFile(new URL("src/pages/provider-edit/components/ProviderDiagnosticDialog.vue", ROOT), "utf8"),
    readFile(new URL("src/pages/provider-edit/ProviderEditPage.vue", ROOT), "utf8"),
  ]);
  assert.match(dialog, /sm:max-w-4xl/);
  assert.match(dialog, /overflow-y-auto/);
  assert.match(dialog, /phase === 'config'/);
  assert.match(dialog, /groupedRows/);
  assert.match(dialog, /query: \{ request_id: requestId/);
  assert.match(dialog, /controller\.cancel/);
  assert.match(page, /beforeunload/);
  const beforeUnloadHandler = page.match(/const beforeUnload = [\s\S]+?window\.addEventListener/)?.[0] ?? "";
  assert.doesNotMatch(beforeUnloadHandler, /cancelRun/);
  assert.match(dialog, /closeConfirmTitle/);
  assert.match(dialog, /preview_fingerprint|prepareAndStart/);
  assert.match(dialog, /startRun\(true\)/);
  assert.match(dialog, /startRun\(false\)/);
  assert.match(dialog, /request_statuses/);
  assert.match(dialog, /assertion_status/);
  assert.match(dialog, /billing_confirmed/);
  assert.match(page, /onBeforeRouteLeave[\s\S]*diagnostics\.isRunning\.value/);
  assert.doesNotMatch(page, /diagnostics\.dispose\(\)/);
});
