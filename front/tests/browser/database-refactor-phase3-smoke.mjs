#!/usr/bin/env node
// Current product acceptance: historical 22/23 sources migrate to native V24 records, with real diagnostic cancellation.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../../../", import.meta.url)));
const args = process.argv.slice(2);
assert.ok(args.length <= 1 && args.every(value => value.startsWith("--redis-url=")), "only --redis-url=<dedicated loopback Redis> is supported");
const redisUrl = args[0]?.slice("--redis-url=".length) ?? "redis://127.0.0.1:6379/";
assert.match(redisUrl, /^redis:\/\/127\.0\.0\.1:(6379|55444)\/(0)?$/);
const artifactDir = mkdtempSync(join(tmpdir(), "cyder-phase3-smoke-"));
const scopes = [
  ["records", "database-refactor-phase3-records-smoke.mjs", []],
  ["diagnostics-memory", "database-refactor-phase3-diagnostics-smoke.mjs", []],
  ["diagnostics-redis", "database-refactor-phase3-diagnostics-smoke.mjs", [`--redis-url=${redisUrl}`]],
];
const report = { result: "pending", scopes: [], million_scale: "SKIPPED_NOT_REQUIRED", real_external_services: false };
for (const [name, file, options] of scopes) {
  const started = Date.now();
  const result = spawnSync(process.execPath, [join(root, "front/tests/browser", file), ...options], {
    cwd: root, env: process.env, encoding: "utf8", timeout: 240_000, maxBuffer: 8 * 1024 * 1024,
  });
  writeFileSync(join(artifactDir, `${name}.log`), `${result.stdout ?? ""}\n${result.stderr ?? ""}`, { mode: 0o600 });
  const summaries = `${result.stdout ?? ""}\n${result.stderr ?? ""}`.split("\n").flatMap(line => {
    try { return [JSON.parse(line)]; } catch { return []; }
  });
  const summary = summaries.findLast(value => value.result === "passed" && Array.isArray(value.checks));
  const passed = result.status === 0 && summary?.checks.length > 0;
  report.scopes.push({ name, result: passed ? "passed" : "failed", exit_code: result.status,
    signal: result.signal, seconds: (Date.now() - started) / 1000,
    artifactDir: summary?.artifactDir ?? summaries.findLast(value => value.artifactDir)?.artifactDir ?? null,
    checks: summary?.checks ?? [], ...(result.error ? { error: result.error.message } : {}),
  });
  console.log(JSON.stringify(report.scopes.at(-1)));
}
report.result = report.scopes.every(scope => scope.result === "passed") ? "passed" : "failed";
writeFileSync(join(artifactDir, "database-refactor-phase3-report.json"), JSON.stringify(report, null, 2) + "\n", { mode: 0o600 });
console.log(JSON.stringify({ ...report, artifactDir }));
process.exitCode = report.result === "passed" ? 0 : 1;
