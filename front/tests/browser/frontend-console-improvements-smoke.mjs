#!/usr/bin/env node

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const browserDirectory = dirname(fileURLToPath(import.meta.url));
const repositoryRoot = join(browserDirectory, "../..", "..");

const suites = [
  {
    name: "table-scroll-contract",
    script: "table-scroll-contract-smoke.mjs",
    success: (output) => output.includes('"passed": true') && output.includes('"mode": "tables"') && output.includes('"sticky": "sticky"'),
  },
];

function runSuite(suite) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [join(browserDirectory, suite.script)], {
      cwd: repositoryRoot,
      env: { ...process.env, CYDER_BROWSER_SMOKE_SUITE: "frontend-console-improvements" },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let stdout = "";
    let stderr = "";
    const timeout = setTimeout(() => {
      child.kill("SIGTERM");
      reject(new Error(`${suite.name} timed out after 8 minutes`));
    }, 8 * 60 * 1000);
    child.stdout.on("data", (chunk) => { stdout += chunk.toString(); });
    child.stderr.on("data", (chunk) => { stderr += chunk.toString(); });
    child.on("error", (error) => {
      clearTimeout(timeout);
      reject(error);
    });
    child.on("close", (code, signal) => {
      clearTimeout(timeout);
      const output = `${stdout}\n${stderr}`;
      try {
        assert.equal(code, 0, `${suite.name} exited with ${code ?? signal}\n${output.slice(-4_000)}`);
        assert.equal(suite.success(output), true, `${suite.name} did not emit its success contract\n${output.slice(-4_000)}`);
        resolve({ name: suite.name, exit_code: code, output_tail: stdout.trim().slice(-1_200) });
      } catch (error) {
        reject(error);
      }
    });
  });
}

try {
  const results = [];
  for (const suite of suites) {
    process.stdout.write(`frontend console smoke: ${suite.name}\n`);
    results.push(await runSuite(suite));
  }
  console.log(JSON.stringify({
    passed: true,
    suite: "frontend-console-improvements",
    started_each_child_fixture: true,
    checks: [
      "Model, Logical Model, Rate Card, and Record table scrolling across desktop and mobile viewports",
    ],
    results,
  }, null, 2));
} catch (error) {
  console.error(error);
  process.exitCode = 1;
}
