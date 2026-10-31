import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import ts from "typescript";
const source = await readFile(new URL("../src/services/statistics.ts", import.meta.url), "utf8");
test("management service methods target only native blocks and preserve cancellation and measurement ownership", async () => {
  const calls = [], exports = {}, signal = new AbortController().signal;
  const request = Object.fromEntries(["get", "post"].map(method => [method, (...args) => { calls.push([method, ...args]); return Promise.resolve({ block: args[0] }); }]));
  runInContext(ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText, createContext({ exports, require: name => { assert.equal(name, "./http"); return { request }; } }));
  for (const [name, method, path] of [["getStatisticsContext", "get", "context"], ["resolveStatisticsRange", "post", "resolve-range"], ["getStatisticsOverview", "get", "overview"], ["getStatisticsToday", "post", "today"], ["getStatisticsLifetime", "post", "lifetime"], ["getStatisticsCurrent", "post", "current"], ["getStatisticsPrevious", "post", "previous"], ["getStatisticsModels", "post", "models"], ["getStatisticsAnalysis", "post", "analysis"], ["getOperationsStatisticsOptions", "post", "options"]]) {
    const input = { time: { kind: "PRESET", preset: "LAST_SEVEN_DAYS" }, as_of_ms: 10000 };
    await exports[name](...(method === "get" ? [signal, "page-owner"] : [input, signal, "page-owner"]));
    const [actual, target, ...args] = calls.at(-1);
    assert.equal(actual, method); assert.equal(target, `/api/admin/statistics/${path}`);
    if (method === "post") assert.equal(args[0], input);
    assert.equal(args.at(-1).signal, signal); assert.equal(args.at(-1)._cyderPerformanceParent, "page-owner");
  }
  assert.equal(calls.length, 10);
  assert.doesNotMatch(source, /\/home|\/usage|fetch\(|getHomeStatistics|getUsageStatistics/);
});
