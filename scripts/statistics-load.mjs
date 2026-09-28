#!/usr/bin/env node

// Task 19: isolated, reproducible proxy and visible-Manager load acceptance.
// Defaults are the fixed acceptance load. Reduced options are for debugging only.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer, request as httpRequest } from "node:http";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const options = Object.fromEntries(process.argv.slice(2).map((argument) => {
  const [key, value] = argument.replace(/^--/, "").split("=", 2);
  return [key, value];
}));
const backend = options.backend ?? "sqlite";
assert(["sqlite", "postgres17"].includes(backend));
const seconds = Number(options.seconds ?? 180);
const rps = Number(options.rps ?? 20);
const historyCount = Number(options["history-count"] ?? 1_000_000);
const artifactWorkers = Number(options["artifact-workers"] ?? 8);
const dbPoolSize = Number(options["db-pool-size"] ?? 5);
const workerIntervalMs = Number(options["worker-interval-ms"] ?? 1_000);
assert(Number.isInteger(seconds) && seconds > 0);
assert(Number.isInteger(rps) && rps > 0);
assert(Number.isInteger(historyCount) && historyCount >= 1_000 && historyCount <= 1_000_000);
assert(Number.isInteger(artifactWorkers) && artifactWorkers >= 1 && artifactWorkers <= 32);
assert(Number.isInteger(dbPoolSize) && dbPoolSize >= 1 && dbPoolSize <= 128);
assert(Number.isInteger(workerIntervalMs) && workerIntervalMs >= 1_000);
const acceptance = seconds === 180 && rps === 20 && historyCount === 1_000_000 && workerIntervalMs === 1_000;
const profile = options.profile ?? "release";
assert(["release", "debug"].includes(profile));
const output = options.output ?? join(root, "task/home-usage-accounting-evidence", `task-19-${backend}-live.json`);
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const temp = mkdtempSync(join(tmpdir(), "cyder-statistics-load-"));
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const p95 = (samples) => {
  if (!samples.length) return null;
  const sorted = [...samples].sort((a, b) => a - b);
  return sorted[Math.ceil(sorted.length * 0.95) - 1];
};
const p50 = (samples) => {
  if (!samples.length) return null;
  const sorted = [...samples].sort((a, b) => a - b);
  return sorted[Math.ceil(sorted.length * 0.5) - 1];
};
const histogram = (samples) => {
  const limits = [10, 20, 50, 100, 500, 1_000, 5_000, 10_000, 30_000, 60_000];
  return Object.fromEntries([...limits.map((limit) => [`<=${limit}`, samples.filter((value) => value <= limit).length]), [">60000", samples.filter((value) => value > 60_000).length]]);
};
const requiredTest = backend === "sqlite" ? "sqlite_statistics_live_load_server" : "postgres17_statistics_live_load_server";
const testProcess = spawn("cargo", ["test", "--locked", ...(profile === "release" ? ["--release"] : []), "-p", "cyder-api", "--lib", requiredTest, "--", "--ignored", "--nocapture"], {
  cwd: root,
  env: { ...process.env, CYDER_STATISTICS_PERF_COUNT: String(historyCount), CYDER_STATISTICS_LOAD_ARTIFACT_WORKERS: String(artifactWorkers), CYDER_STATISTICS_LOAD_DB_POOL_SIZE: String(dbPoolSize), CYDER_STATISTICS_LOAD_WORKER_INTERVAL_MS: String(workerIntervalMs) },
  stdio: ["ignore", "pipe", "pipe"],
});
let testTail = "";
let readyResolve;
let readyReject;
const ready = new Promise((resolve, reject) => { readyResolve = resolve; readyReject = reject; });
let readiness = "";
testProcess.stdout.on("data", (chunk) => {
  readiness += chunk.toString();
  const marker = "STATISTICS_LOAD_READY=";
  const start = readiness.indexOf(marker);
  const end = start < 0 ? -1 : readiness.indexOf("\n", start);
  if (end >= 0) {
    const line = readiness.slice(start + marker.length, end).trim();
    try {
      readyResolve(JSON.parse(line));
    } catch {
      readyReject(new Error("load fixture emitted an invalid readiness line"));
    }
    readiness = "";
  } else if (readiness.length > 16_000) {
    readiness = readiness.slice(-4_000);
  }
});
testProcess.stderr.on("data", (chunk) => { testTail = (testTail + chunk.toString()).slice(-16_000); });
testProcess.on("exit", (code) => readyReject(new Error(`load server exited ${code}: ${testTail}`)));

class Cdp {
  constructor(url) {
    this.ws = new WebSocket(url);
    this.nextId = 0;
    this.pending = new Map();
    this.ready = new Promise((resolve, reject) => { this.ws.onopen = resolve; this.ws.onerror = reject; });
    this.errors = [];
    this.ws.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) {
        if (message.method === "Runtime.exceptionThrown") this.errors.push(message.params?.exceptionDetails?.text ?? "exception");
        if (message.method === "Runtime.consoleAPICalled" && message.params?.type === "error") {
          this.errors.push(message.params.args?.map((arg) => arg.value ?? arg.description).join(" ") ?? "console error");
        }
        return;
      }
      const entry = this.pending.get(message.id);
      if (!entry) return;
      this.pending.delete(message.id);
      message.error ? entry.reject(new Error(message.error.message)) : entry.resolve(message.result);
    };
  }
  async send(method, params = {}) {
    await this.ready;
    const id = ++this.nextId;
    const result = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
    this.ws.send(JSON.stringify({ id, method, params }));
    return result;
  }
  async evaluate(expression) {
    const result = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
    return result.result.value;
  }
  close() { this.ws.close(); }
}

async function startChrome(base, refreshToken) {
  const probe = createServer();
  await new Promise((resolve) => probe.listen(0, "127.0.0.1", resolve));
  const debugPort = probe.address().port;
  await new Promise((resolve) => probe.close(resolve));
  const chrome = spawn(chromeBinary, [
    "--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run", "--no-default-browser-check",
    `--remote-debugging-port=${debugPort}`, "--remote-debugging-address=127.0.0.1",
    `--user-data-dir=${join(temp, "chrome")}`, "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  let chromeTail = "";
  chrome.stderr.on("data", (chunk) => { chromeTail = (chromeTail + chunk.toString()).slice(-1_000); });
  const debug = async (path, init) => {
    for (let attempt = 0; attempt < 100; attempt++) {
      try {
        const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init);
        if (response.ok) return response.json();
      } catch { /* Chrome is starting. */ }
      await delay(100);
    }
    throw new Error(`Chrome debugging did not start: ${chromeTail}`);
  };
  const target = await debug(`/json/new?${encodeURIComponent("about:blank")}`, { method: "PUT" });
  const cdp = new Cdp(target.webSocketDebuggerUrl);
  await Promise.all([cdp.send("Page.enable"), cdp.send("Runtime.enable"), cdp.send("Network.enable")]);
  await cdp.send("Network.setCookie", {
    name: "cyder_manager_session_dev", value: refreshToken,
    url: `${base}/ai/manager/api/auth/access`, path: "/ai/manager/api/auth", httpOnly: true,
  });
  await cdp.send("Page.navigate", { url: `${base}/ai/manager/ui/dashboard` });
  const deadline = Date.now() + 30_000;
  let submittedPassword = false;
  while (Date.now() < deadline) {
    if (await cdp.evaluate("document.querySelector('[data-home-card=\"requests\"]') !== null")) {
      const visibility = await cdp.evaluate("document.visibilityState");
      assert.equal(visibility, "visible");
      return { chrome, cdp };
    }
    if (!submittedPassword && await cdp.evaluate("document.querySelector('form input[type=password]') !== null")) {
      await cdp.evaluate(`(() => {
        const input = document.querySelector('form input[type=password]');
        const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
        setter.call(input, 'statistics load manager password');
        input.dispatchEvent(new Event('input', { bubbles: true }));
        input.closest('form').requestSubmit();
      })()`);
      submittedPassword = true;
    }
    await delay(200);
  }
  throw new Error(`visible dashboard did not load: ${String(await cdp.evaluate("document.body?.innerText ?? ''")).slice(0, 900)}`);
}

async function run() {
  let readyTimeout;
  const fixture = await Promise.race([
    ready,
    new Promise((_, reject) => {
      readyTimeout = setTimeout(() => reject(new Error(`load fixture did not start: ${testTail}`)), 600_000);
    }),
  ]).finally(() => clearTimeout(readyTimeout));
  const base = fixture.base_url;
  const login = await new Promise((resolve, reject) => {
    const payload = JSON.stringify({ password: "statistics load manager password" });
    const request = httpRequest(`${base}/ai/manager/api/auth/login/password`, {
      method: "POST", headers: {
        "Content-Type": "application/json", "Content-Length": Buffer.byteLength(payload),
        Origin: base, "Sec-Fetch-Site": "same-origin", "x-cyder-manager-auth": "1",
      },
    }, (response) => {
      const chunks = [];
      response.on("data", (chunk) => chunks.push(chunk));
      response.on("end", () => resolve({ status: response.statusCode, headers: response.headers, body: JSON.parse(Buffer.concat(chunks).toString()) }));
    });
    request.on("error", reject);
    request.end(payload);
  });
  assert.equal(login.status, 200, `load Manager login failed: ${JSON.stringify(login.body)}; ${testTail}`);
  fixture.manager_token = login.body.data.access_token;
  const cookie = login.headers["set-cookie"]?.[0]?.split(";", 1)[0];
  assert(cookie?.startsWith("cyder_manager_session_dev="), "load Manager login missed development mediator cookie");
  fixture.manager_refresh_token = cookie.split("=", 2)[1];
  const managerHeaders = { Authorization: `Bearer ${fixture.manager_token}`, "Content-Type": "application/json" };
  const post = async (path, body) => {
    const started = performance.now();
    const response = await fetch(`${base}${path}`, { method: "POST", headers: managerHeaders, body: JSON.stringify(body), signal: AbortSignal.timeout(10_000) });
    const payload = await response.json();
    return { status: response.status, ms: performance.now() - started, data: payload.data, error: payload.message };
  };
  const getState = async () => (await fetch(`${base}/load/state`, { signal: AbortSignal.timeout(10_000) })).json();
  const getCommits = async (after) => (await fetch(`${base}/load/commits?after=${after}`, { signal: AbortSignal.timeout(10_000) })).json();
  const phases = [];
  const states = [];
  const proxyRequest = async (index) => {
    const started = performance.now();
    const launchedAt = Date.now();
    const credential = fixture.proxy_keys[index % fixture.proxy_keys.length];
    const response = await fetch(`${base}/ai/openai/v1/chat/completions`, {
      method: "POST",
      headers: { Authorization: `Bearer ${credential.secret}`, "Content-Type": "application/json" },
      body: JSON.stringify({ model: fixture.model, messages: [{ role: "user", content: `load ${index}` }] }),
      signal: AbortSignal.timeout(60_000),
    });
    const responseBody = await response.text();
    return { status: response.status, ms: performance.now() - started, requestId: response.headers.get("x-request-id"), userId: credential.user_id, keyId: credential.key_id, launchedAt, at: Date.now(), errorBody: response.status >= 400 ? responseBody.slice(0, 500) : undefined };
  };
  let chrome;
  let cdp;
  let visualTimer;
  const visual = [];
  try {
    for (const phase of ["baseline", "visible_page"]) {
      if (phase === "visible_page") {
        ({ chrome, cdp } = await startChrome(base, fixture.manager_refresh_token));
        const initialRaw = await cdp.evaluate("document.querySelector('[data-home-card=\"requests\"] p.text-xl')?.textContent ?? ''");
        let lastCount = Number(initialRaw.replace(/[^0-9]/g, ""));
        assert(Number.isSafeInteger(lastCount));
        visual.push({ count: lastCount, at: Date.now() });
        visualTimer = setInterval(() => {
          cdp.evaluate(`(() => { const raw=document.querySelector('[data-home-card="requests"] p.text-xl')?.textContent; return {raw,at:Date.now(),visibility:document.visibilityState}; })()`)
            .then(({ raw, at, visibility }) => {
              if (!raw || visibility !== "visible") return;
              const count = Number(raw.replace(/[^0-9]/g, ""));
              if (Number.isSafeInteger(count) && count !== lastCount) { visual.push({ count, at }); lastCount = count; }
            }).catch((error) => { cdp.errors.push(error.message); });
        }, 250);
      }
      const startedAt = Date.now();
      const inFlight = [];
      const manager = { home: [], usage: [] };
      const targetCount = seconds * rps;
      const every = 1000 / rps;
      for (let index = 0; index < targetCount; index++) {
        const due = startedAt + index * every;
        if (Date.now() < due) await delay(due - Date.now());
        inFlight.push(proxyRequest(index).catch((error) => ({ status: 0, ms: null, error: error.message })));
        if (phase === "visible_page" && index % (5 * rps) === 0) {
          inFlight.push((async () => {
            const home = await post("/ai/manager/api/statistics/home", { metric: "VALUATION" });
            manager.home.push(home);
            const now = Date.now();
            const range = { start_ms: now - 30 * 86_400_000, end_ms: now };
            const usage = await post("/ai/manager/api/statistics/usage", { range, metric: "WALLET_DEBIT" });
            manager.usage.push(usage);
            return null;
          })().catch((error) => { manager.home.push({ status: 0, error: error.message }); return null; }));
        }
        if (index % (5 * rps) === 0) states.push({ phase, at: Date.now(), ...await getState() });
      }
      const results = (await Promise.all(inFlight)).filter(Boolean);
      const proxy = results.filter((result) => result.status !== undefined);
      phases.push({
        phase, startedAt, elapsed_ms: Date.now() - startedAt, sent: targetCount,
        statuses: Object.fromEntries([...new Set(proxy.map((result) => result.status))].map((status) => [status, proxy.filter((result) => result.status === status).length])),
        proxy_p50_ms: p50(proxy.map((result) => result.ms).filter(Number.isFinite)),
        proxy_p95_ms: p95(proxy.map((result) => result.ms).filter(Number.isFinite)),
        proxy_max_ms: Math.max(...proxy.map((result) => result.ms).filter(Number.isFinite)),
        proxy_latency_histogram_ms: histogram(proxy.map((result) => result.ms).filter(Number.isFinite)),
        slow_proxy_samples: proxy.filter((result) => result.ms > 1_000).slice(0, 20)
          .map(({ status, ms, launchedAt, at }) => ({ status, ms, launchedAt, at })),
        proxy_error_samples: proxy.filter((result) => result.status !== 200).slice(0, 5)
          .map(({ status, errorBody }) => ({ status, errorBody })),
        launch_rate_by_second: Array.from({ length: seconds }, (_, second) =>
          proxy.filter((result) => result.launchedAt >= startedAt + second * 1000 && result.launchedAt < startedAt + (second + 1) * 1000).length),
        manager_home_p95_ms: p95(manager.home.filter((result) => result.status === 200).map((result) => result.ms)),
        manager_usage_p95_ms: p95(manager.usage.filter((result) => result.status === 200).map((result) => result.ms)),
        manager_home_statuses: manager.home.map((result) => result.status),
        manager_usage_statuses: manager.usage.map((result) => result.status),
        responses: proxy.map((result) => ({ requestId: result.requestId, status: result.status, userId: result.userId, keyId: result.keyId, launchedAt: result.launchedAt, at: result.at })),
      });
      states.push({ phase, at: Date.now(), ...await getState() });
      if (phase === "baseline") {
        const drainedBy = Date.now() + 30_000;
        while ((await getState()).pending_count > 0 && Date.now() < drainedBy) await delay(1_000);
      }
    }
    await delay(12_000);
    clearInterval(visualTimer);
    states.push({ phase: "settled", at: Date.now(), ...await getState() });
    const commits = await getCommits(200_000 + historyCount);
    const active = phases[1];
    const activeIds = new Set(active.responses.map((response) => response.requestId).filter(Boolean));
    const activeCommits = commits.filter((row) => activeIds.has(row.request_id))
      .sort((a, b) => a.persisted_at - b.persisted_at || a.record_id - b.record_id);
    const expectedByRequest = new Map(phases.flatMap((phase) => phase.responses)
      .map((response) => [response.requestId, response]));
    const wrongOwnerCommits = commits.filter((row) => {
      const expected = expectedByRequest.get(row.request_id);
      return expected && row.user_id !== expected.userId;
    });
    const expectedUserCounts = new Map(fixture.proxy_keys.map((key) => [key.user_id, 0]));
    for (const response of phases.flatMap((phase) => phase.responses)) {
      expectedUserCounts.set(response.userId, expectedUserCounts.get(response.userId) + 1);
    }
    const userReadbacks = [];
    for (const [userId, expectedCount] of expectedUserCounts) {
      const now = Date.now();
      const result = await post("/ai/manager/api/statistics/usage", {
        range: { start_ms: now - 30 * 86_400_000, end_ms: now },
        metric: "WALLET_DEBIT",
        filters: { user_id: userId },
      });
      userReadbacks.push({ user_id: userId, expected_count: expectedCount, status: result.status, actual_count: result.data?.request?.total_count ?? null });
    }
    const initialCount = visual[0]?.count ?? null;
    const freshness = activeCommits.map((row, index) => {
      const observed = visual.find((entry) => entry.count >= initialCount + index + 1);
      return observed ? observed.at - row.persisted_at : null;
    });
    const baselineP95 = phases[0].proxy_p95_ms;
    const visibleP95 = active.proxy_p95_ms;
    const allowedRegression = Math.max(baselineP95 * 0.1, 5);
    const report = {
      backend, profile, acceptance, history_rows: historyCount, artifact_worker_concurrency: artifactWorkers, db_pool_size: dbPoolSize, worker_interval_ms: workerIntervalMs, rps, seconds_per_phase: seconds,
      machine: { platform: process.platform, arch: process.arch, cpu_count: (await import("node:os")).cpus().length },
      phases: phases.map(({ responses, ...phase }) => phase),
      state_samples: states, browser: { visible: true, errors: cdp.errors, count_observations: visual },
      worker_diagnostics: testTail.split("\n").filter((line) => line.includes("statistics_worker_failure")).slice(-20),
      finalizer_diagnostics: testTail.split("\n").filter((line) => line.includes("statistics_finalizer_slow")).slice(-20),
      sink_diagnostics: testTail.split("\n").filter((line) => line.includes("statistics_sink_slow")).slice(-20),
      sink_samples: testTail.split("\n").filter((line) => line.includes("statistics_sink_sample")).slice(-20),
      cost_analysis_samples: testTail.split("\n").filter((line) => line.includes("cost_analysis_sample")).slice(-20),
      fanout_diagnostics: testTail.split("\n").filter((line) => line.includes("statistics_fanout_slow")).slice(-20),
      fanout_failures: testTail.split("\n").filter((line) => line.includes("statistics_fanout_failure")).slice(-30),
      cost_analysis_failures: testTail.split("\n").filter((line) => line.includes("cost_analysis_projection_failure")).slice(-10),
      runtime_error_tail: testTail.split("\n").filter((line) => /error|ERROR/.test(line)).slice(-20),
      freshness: { total_commit_rows: commits.length, active_request_ids: activeIds.size, committed: activeCommits.length, observed: freshness.filter(Number.isFinite).length, p50_ms: p50(freshness.filter(Number.isFinite)), p95_ms: p95(freshness.filter(Number.isFinite)), max_ms: freshness.filter(Number.isFinite).length ? Math.max(...freshness.filter(Number.isFinite)) : null },
      user_ownership: { wrong_commit_count: wrongOwnerCommits.length, readbacks: userReadbacks },
      terminal_errors: commits.filter((row) => row.status !== "SUCCESS").slice(0, 20)
        .map(({ status, error_code, error_summary, terminal_stage }) => ({ status, error_code, error_summary, terminal_stage })),
      proxy_regression: { baseline_p95_ms: baselineP95, visible_p95_ms: visibleP95, delta_ms: visibleP95 - baselineP95, allowed_ms: allowedRegression },
    };
    const failures = [];
    if (phases.some((phase) => phase.statuses[200] !== phase.sent)) failures.push("proxy request failure");
    if (activeIds.size !== active.sent) failures.push("proxy request IDs missing");
    if (activeCommits.length !== active.sent) failures.push("terminal commits missing");
    if (wrongOwnerCommits.length) failures.push("terminal User attribution mismatch");
    if (userReadbacks.some((row) => row.status !== 200 || Number(row.actual_count) !== row.expected_count)) failures.push("User statistics isolation mismatch");
    if (active.manager_home_statuses.some((status) => status !== 200) || !active.manager_home_statuses.length) failures.push("home API failure");
    if (active.manager_usage_statuses.some((status) => status !== 200) || !active.manager_usage_statuses.length) failures.push("usage API failure");
    if (active.manager_home_p95_ms > 1_000) failures.push("home P95 > 1s");
    if (active.manager_usage_p95_ms > 2_000) failures.push("usage P95 > 2s");
    if (visibleP95 - baselineP95 > allowedRegression) failures.push("proxy P95 regression");
    if (freshness.some((ms) => ms === null || ms > 10_000)) failures.push("commit-to-visible > 10s");
    if (states.at(-1).pending_count > 0) failures.push("pending ingest remains after load");
    if (states.at(-1).writer.queue_depth > 0 || states.at(-1).writer.in_flight > 0 || states.at(-1).writer.notification_pending > 0) failures.push("writer or notification backlog remains after load");
    if (states.at(-1).writer.notification_deferred > 0 || states.at(-1).writer.notification_failed > 0) failures.push("post-commit projection notifications deferred or failed");
    if (cdp.errors.length) failures.push("browser errors");
    report.failures = failures;
    writeFileSync(output, JSON.stringify(report, null, 2) + "\n");
    console.log(JSON.stringify({ backend, acceptance, output, failures, proxy_regression: report.proxy_regression, freshness: report.freshness, home_p95_ms: active.manager_home_p95_ms, usage_p95_ms: active.manager_usage_p95_ms }));
    if (acceptance) assert.equal(failures.length, 0, failures.join("; "));
  } finally {
    clearInterval(visualTimer);
    cdp?.close();
    chrome?.kill();
    await fetch(`${base}/load/shutdown`, { method: "POST" }).catch(() => {});
  }
}

try {
  await run();
} finally {
  testProcess.kill();
  rmSync(temp, { recursive: true, force: true });
}
