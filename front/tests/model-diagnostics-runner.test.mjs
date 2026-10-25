import test from "node:test";
import assert from "node:assert/strict";

import {
  DiagnosticRunner,
  MODEL_DIAGNOSTIC_CONCURRENCY,
} from "../src/pages/provider-edit/composables/diagnosticRunner.ts";

const deferred = () => {
  let resolve;
  let reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
};
const flush = async () => { await new Promise((resolve) => setImmediate(resolve)); };
const item = (id, consumerApiKeyId = 7) => ({
  id,
  providerId: 2,
  consumerApiKeyId,
  executionCredential: `credential-${id}`,
});
const response = (id, options = {}) => ({
  case_id: "CONVERSATION_TEXT_NON_STREAMING",
  result: {
    status: options.status ?? "SUCCEEDED",
    assertion_status: options.status === "FAILED" ? "FAILED" : "PASSED",
    request_ids: [`request-${id}`],
    request_statuses: [options.status === "FAILED" ? "ERROR" : "SUCCESS"],
    persistence_statuses: ["INSERTED"],
    billing_confirmed: true,
    known_costs: options.costs ?? [],
    unknown_cost_request_count: options.unknown ?? 0,
    component_count: 1,
    elapsed_ms: 1,
    error: options.error,
    failure_code: options.failureCode,
  },
});

test("diagnostic runner globally dispatches at most three cases and sums exact picos", async () => {
  const calls = [];
  let active = 0;
  let maximum = 0;
  const runner = new DiagnosticRunner({
    execute: (entry) => {
      const control = deferred();
      active += 1;
      maximum = Math.max(maximum, active);
      calls.push({ entry, control });
      return control.promise.finally(() => { active -= 1; });
    },
  });
  const completion = runner.startGroup("batch", [1, 2, 3, 4, 5].map((id) => item(String(id))));
  assert.equal(calls.length, MODEL_DIAGNOSTIC_CONCURRENCY);
  calls[0].control.resolve(response("1", {
    costs: [{ currency: "USD", amount_picos: "900719925474099300000" }],
  }));
  await flush();
  assert.equal(calls.length, 4);
  calls[1].control.resolve(response("2", {
    costs: [{ currency: "USD", amount_picos: "7" }, { currency: "CNY", amount_picos: "3" }],
    unknown: 1,
  }));
  await flush();
  assert.equal(calls.length, 5);
  for (const call of calls.slice(2)) call.control.resolve(response(call.entry.id));
  const summary = await completion;
  assert.equal(maximum, 3);
  assert.deepEqual(summary.knownCostTotals, [
    { currency: "CNY", amountPicos: "3" },
    { currency: "USD", amountPicos: "900719925474099300007" },
  ]);
  assert.equal(summary.unknownCostRequestCount, 1);
  assert.equal(summary.requestIds.length, 5);
});

test("group cancellation stops queued dispatch and stale completions cannot overwrite a rerun", async () => {
  const calls = [];
  const changes = [];
  const runner = new DiagnosticRunner({
    execute: (entry, signal) => {
      const control = deferred();
      calls.push({ entry, signal, control });
      return control.promise;
    },
    onChange: (state) => changes.push({ ...state }),
  });
  const old = runner.startGroup("row", [item("a"), item("b"), item("c"), item("d")]);
  assert.equal(calls.length, 3);
  runner.cancelGroup("row");
  const oldSummary = await old;
  assert.equal(oldSummary.items.filter((entry) => entry.status === "INTERRUPTED").length, 3);
  assert.equal(oldSummary.items.filter((entry) => entry.status === "NOT_EXECUTED").length, 1);
  assert.ok(calls.every((call) => call.signal.aborted));

  const rerun = runner.startGroup("row", [item("new")]);
  for (const call of calls) call.control.resolve(response(call.entry.id));
  await flush();
  assert.equal(calls.length, 4);
  calls[3].control.resolve(response("new"));
  const current = await rerun;
  assert.equal(current.generation, 2);
  assert.equal(current.items[0].status, "SUCCEEDED");
  assert.equal(changes.filter((state) => state.generation === 2 && state.id === "new").at(-1).status, "SUCCEEDED");
});

test("consumer governance failure stops only queued cases sharing that identity and never retries", async () => {
  const calls = [];
  const runner = new DiagnosticRunner({
    execute: (entry) => {
      const control = deferred();
      calls.push({ entry, control });
      return control.promise;
    },
  });
  const completion = runner.startGroup("bulk", [1, 2, 3, 4, 5].map((id) => item(String(id), 11)));
  assert.equal(calls.length, 3);
  calls[0].control.resolve(response("1", {
    status: "FAILED",
    failureCode: "quota_exhausted_error",
    error: "quota exhausted",
  }));
  await flush();
  assert.equal(calls.length, 3, "queued cases must not be dispatched or retried");
  calls[1].control.resolve(response("2"));
  calls[2].control.resolve(response("3"));
  const summary = await completion;
  assert.equal(summary.items.filter((entry) => entry.status === "NOT_EXECUTED").length, 2);
  assert.equal(summary.items.filter((entry) => entry.status === "FAILED").length, 1);
  assert.equal(summary.items.filter((entry) => entry.status === "SUCCEEDED").length, 2);
});

test("dispatched failures without receipts retain billing uncertainty while queued items do not", async () => {
  const calls = [];
  const runner = new DiagnosticRunner({
    execute: (entry, signal) => {
      const control = deferred();
      calls.push({ entry, signal, control });
      return control.promise;
    },
  });
  const completion = runner.startGroup("uncertain", [1, 2, 3, 4, 5, 6].map((id) => item(String(id))));
  calls[0].control.resolve(response("1", {
    costs: [{ currency: "USD", amount_picos: "11" }],
  }));
  calls[1].control.reject(new Error("connection lost after dispatch"));
  await flush();
  assert.equal(calls.length, 3, "a broken connection must not dispatch pending cases");
  assert.ok(calls[2].signal.aborted, "the other in-flight case must be cancelled");
  runner.cancelGroup("uncertain");
  for (const call of calls.slice(2)) call.control.resolve(response(call.entry.id));

  const summary = await completion;
  assert.deepEqual(summary.knownCostTotals, [{ currency: "USD", amountPicos: "11" }]);
  assert.equal(summary.unknownCostRequestCount, 2, "only the two dispatched calls without receipts are uncertain");
  assert.equal(summary.items.filter((entry) => entry.status === "NOT_EXECUTED").length, 3);
});


test("connection loss cancels all page groups and old finally callbacks cannot restart their queues", async () => {
  const calls = [];
  const runner = new DiagnosticRunner({ execute: (entry, signal) => {
    const control = deferred(); calls.push({ entry, signal, control }); return control.promise;
  } });
  const first = runner.startGroup("one", ["a", "b", "c", "d"].map(id => item(id)));
  const second = runner.startGroup("two", ["e", "f"].map(id => item(id, 9)));
  calls[0].control.reject({ code: "ERR_NETWORK", response: undefined, message: "connection lost" });
  const summaries = await Promise.all([first, second]);
  assert.equal(calls.length, 3);
  assert.deepEqual(summaries[0].items.map(x => x.status), ["FAILED", "INTERRUPTED", "INTERRUPTED", "NOT_EXECUTED"]);
  assert.ok(summaries[1].items.every(x => x.status === "NOT_EXECUTED"));
  assert.ok(calls.slice(1).every(x => x.signal.aborted));
  const staleCalls = calls.slice(1);
  const fresh = runner.startGroup("one", [item("fresh")]);
  for (const call of staleCalls) call.control.resolve(response(call.entry.id, { costs: [{ currency: "USD", amount_picos: "999" }] }));
  await flush();
  assert.equal(calls.length, 4, "only an explicitly started new run may dispatch");
  assert.deepEqual(runner.snapshot("one").map(x => [x.id, x.status]), [["fresh", "RUNNING"]]);
  calls[3].control.resolve(response("fresh"));
  assert.deepEqual((await fresh).knownCostTotals, []);
  assert.equal(calls.length, 4);
});

test("an HTTP business failure keeps independent case execution available", async () => {
  const calls = [];
  const runner = new DiagnosticRunner({ execute: entry => {
    const control = deferred(); calls.push({ entry, control }); return control.promise;
  } });
  const completion = runner.startGroup("http", ["a", "b", "c", "d"].map(id => item(id)));
  calls[0].control.reject({ response: { status: 500, data: { msg: "case failed" } } });
  await flush();
  assert.equal(calls.length, 4);
  for (const call of calls.slice(1)) call.control.resolve(response(call.entry.id));
  const summary = await completion;
  assert.deepEqual(summary.items.map(x => x.status), ["FAILED", "SUCCEEDED", "SUCCEEDED", "SUCCEEDED"]);
});

test("cancellation preserves a receipt already delivered before its finally callback", async () => {
  const calls = [];
  let runner;
  runner = new DiagnosticRunner({
    execute: (entry, signal) => { const control = deferred(); calls.push({ entry, signal, control }); return control.promise; },
    onChange: state => { if (state.status === "SUCCEEDED") runner.cancelGroup("receipt"); },
  });
  const completion = runner.startGroup("receipt", ["a", "b", "c", "d"].map(id => item(id)));
  calls[0].control.resolve(response("a", { costs: [{ currency: "USD", amount_picos: "17" }] }));
  const summary = await completion;
  assert.equal(calls.length, 3);
  assert.equal(summary.items[0].status, "SUCCEEDED");
  assert.deepEqual(summary.knownCostTotals, [{ currency: "USD", amountPicos: "17" }]);
  assert.equal(summary.unknownCostRequestCount, 2);
  for (const call of calls.slice(1)) call.control.reject(new Error("late aborted transport"));
  await flush();
  assert.equal(calls.length, 3);
});
