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
    success: (output) => output.includes('"passed": true') && output.includes('Chinese locale') && output.includes('TOTP login accepts'),
  },
  {
    name: "api-key-modal-layer",
    script: "api-key-modal-layer-smoke.mjs",
    success: (output) => output.includes('"passed": true') && output.includes("nested dialog traps focus"),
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
      "main lists, embedded tables, Dashboard, Record, Rate Card, FX, and API key consumption across desktop/compact/mobile viewports",
      "English and Chinese Dashboard rendering remains usable",
      "nested Dialog/Drawer focus, Select layering, Escape, and focus restoration",
      "TOTP login accepts browser paste and completes the challenge",
    ],
    results,
  }, null, 2));
} catch (error) {
  console.error(error);
  process.exitCode = 1;
}
