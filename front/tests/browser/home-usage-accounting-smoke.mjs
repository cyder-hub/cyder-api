#!/usr/bin/env node

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const frontRoot = join(fileURLToPath(new URL("../../", import.meta.url)));
const distRoot = join(frontRoot, "dist");
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const temporaryRoot = mkdtempSync(join(tmpdir(), "cyder-home-usage-smoke-"));
const evidenceDir = process.env.CYDER_BROWSER_EVIDENCE_DIR || temporaryRoot;
const chromeProfile = join(temporaryRoot, "chrome-profile");
const mime = new Map([[".js", "text/javascript"], [".css", "text/css"], [".svg", "image/svg+xml"], [".woff2", "font/woff2"]]);
const appTimezone = "Asia/Shanghai";
const now = Date.now();
const fixedRange = { start_ms: now - 3_600_000, end_ms: now + 3_600_000 };
const state = {
  usage: [], home: [], ranges: [], contexts: [], browserErrors: [], externalRequests: [],
  activeUsage: 0, maxActiveUsage: 0, abortedUsage: 0,
  failNextUsage: false, delayNextUsageMs: 1_500, partial: false, projectionMode: "READY",
};

statSync(join(distRoot, "index.html"));
mkdirSync(evidenceDir, { recursive: true });

const requestTotals = (count = 4) => ({
  total_count: count, success_count: count - 1, error_count: 1, cancelled_count: 0,
  failure_count: 1, duration_ms: { sum: "400", count }, ttft_ms: { sum: "100", count: 2 },
});
const quantity = (known_sum, known_samples = 1, unknown_samples = 0) => ({ known_sum, known_samples, unknown_samples });
const tokenTotals = () => ({
  uncached_input: quantity("10"), cache_write_input: quantity("40"),
  cache_read_input: quantity("50"), output: quantity("20"),
  input_known_lower_bound: "100", total_known_lower_bound: "120",
  cache_ratio: { read_tokens: "50", total_input_tokens: "100", valid_components: 1 },
});
const moneyAmounts = {
  VALUATION: "123456789012345", COST: "5000000000000", WALLET_DEBIT: "3000000000000",
};
function moneySummary(metric) {
  const amount = moneyAmounts[metric];
  const currency = (source_known_picos, extra = {}) => ({
    source_known_picos, usd_known_picos: source_known_picos, source_known_count: 1,
    usd_known_count: 1, unknown_amount_count: 0, missing_fx_count: 0,
    unclassified_count: 0, pending_projection_count: 0, ...extra,
  });
  return {
    by_currency: { USD: currency(amount), EUR: currency("2000000000000", { usd_known_picos: "1000000000000" }) },
    known_usd_picos: amount, usd_value_picos: state.partial ? null : amount,
    usd_known_count: 2, unknown_amount_count: state.partial ? 1 : 0,
    missing_fx_count: state.partial ? 1 : 0, unclassified_count: 0,
    pending_projection_count: 0, complete: !state.partial,
  };
}
function identity(stable_id, name, deleted = false) {
  return { stable_id, provider_id: 7, provider_name: "Provider Seven", name, deleted };
}
function userIdentity(stable_id, name, deleted = false) {
  return { stable_id, provider_id: null, provider_name: null, name, deleted };
}
function pageFor(page, metric, range = fixedRange) {
  const request = requestTotals();
  const token = tokenTotals();
  const money = moneySummary(metric);
  const bucket = (index) => ({
    start_ms: range.start_ms + index * 300_000,
    end_ms: range.start_ms + (index + 1) * 300_000,
    local_start: `2026-09-24T${String(8 + index).padStart(2, "0")}:00:00`,
    utc_offset_seconds: 28_800, partial_start: index === 0, partial_end: index === 1,
  });
  const requestRank = { ...identity(11, "Physical Model"), request };
  const userRequestRank = { ...userIdentity(91, "Old User", true), request };
  const tokenRank = { ...identity(11, "Physical Model"), token };
  const userTokenRank = { ...userIdentity(91, "Old User", true), token };
  const coverage = {
    known_usd_picos: money.known_usd_picos, usd_known_count: money.usd_known_count,
    unknown_amount_count: money.unknown_amount_count, missing_fx_count: money.missing_fx_count,
    unclassified_count: 0, pending_projection_count: 0,
  };
  const moneyRank = { ...identity(11, "Physical Model"), coverage, money };
  const userMoneyRank = { ...userIdentity(91, "Old User", true), coverage, money };
  return {
    page, timezone: appTimezone, snapshot_ms: now, range, granularity: "FIVE_MINUTE",
    snapshot_revision: `mock-${metric}-${state.projectionMode}-${state.partial}`,
    projection: {
      mode: state.projectionMode, rebuild_status: "IDLE", schema_epoch: 1,
      pending_count: state.projectionMode === "LAGGING" ? 1 : 0, awaiting_usd_count: 0,
      cursor_received_at: null, cursor_request_record_id: null,
      upper_received_at: null, upper_request_record_id: null,
      last_success_at: now, data_updated_at: now,
    },
    resources: { providers: 2, models: 3, users: 2, enabled_users: 1 },
    lifetime: {
      request_count: 20, success_count: 18, error_count: 1, cancelled_count: 1,
      uncached_input_sum: "50", cache_write_input_sum: "200", cache_read_input_sum: "250",
      output_sum: "100", cache_ratio_read_sum: "250", cache_ratio_input_sum: "500",
      cache_ratio_valid_count: 5,
    },
    request, token, money: { metric, totals: money },
    trend: [0, 1].map((index) => ({ bucket: bucket(index), request: requestTotals(2), token, money })),
    ranks: {
      request: {
        combination_count: [requestRank], combination_ttft: [requestRank],
        user_count: [userRequestRank],
      },
      token: { combination: [tokenRank], user: [userTokenRank] },
      money: { combination: [moneyRank], user: [userMoneyRank] },
    },
  };
}
function sendJson(res, status, data) {
  res.writeHead(status, { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" });
  res.end(JSON.stringify(status < 400 ? { code: 0, data } : { code: status, msg: "fixture failure" }));
}
async function bodyOf(req) {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  const text = Buffer.concat(chunks).toString("utf8");
  return text ? JSON.parse(text) : {};
}
const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const path = url.pathname;
  if (path === "/api/auth/bootstrap/status") return sendJson(res, 200, { initialized: true });
  if (path === "/api/auth/access") return sendJson(res, 200, { access_token: "usage-browser-access", subject: { user_id: 1, username: "admin", nickname: "Administrator", role: "admin", is_enabled: true } });
  if (path === "/api/admin/statistics/context") {
    const kind = url.searchParams.get("entity_kind") || "PROVIDER";
    state.contexts.push(Object.fromEntries(url.searchParams));
    const options = {
      PROVIDER: [{ id: 7, name: "Provider Seven", deleted: false }],
      MODEL: [{ id: 11, name: "Physical Model", provider_id: 7, deleted: false }],
      USER: [{ id: 91, name: "Old User", deleted: true }],
    };
    return sendJson(res, 200, {
      timezone: appTimezone, server_time_ms: now, max_range_days: 366,
      max_points: 1000, presets: ["TODAY", "YESTERDAY", "THIS_WEEK", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS", "THIS_MONTH", "LAST_MONTH"],
      granularities: ["FIVE_MINUTE", "HOUR", "DAY", "MONTH"], entity_kind: kind,
      options: { items: options[kind] ?? [], next_offset: null },
    });
  }
  if (path === "/api/admin/statistics/resolve-range") {
    state.ranges.push(await bodyOf(req));
    return sendJson(res, 200, { timezone: appTimezone, snapshot_ms: now, range: fixedRange, granularity: "FIVE_MINUTE", point_count: 2 });
  }
  if (path === "/api/admin/statistics/home") {
    const body = await bodyOf(req);
    state.home.push(body);
    return sendJson(res, 200, pageFor("HOME", body.metric));
  }
  if (path === "/api/admin/statistics/usage") {
    const body = await bodyOf(req);
    state.usage.push(body);
    state.activeUsage++;
    state.maxActiveUsage = Math.max(state.maxActiveUsage, state.activeUsage);
    let completed = false;
    let aborted = false;
    const closed = new Promise((resolve) => res.once("close", () => {
      if (!completed) {
        aborted = true;
        state.abortedUsage++;
      }
      resolve();
    }));
    const delay = state.delayNextUsageMs;
    state.delayNextUsageMs = 0;
    const fail = state.failNextUsage;
    state.failNextUsage = false;
    if (delay) await Promise.race([new Promise((resolve) => setTimeout(resolve, delay)), closed]);
    if (!aborted && !res.destroyed) {
      completed = true;
      sendJson(res, fail ? 500 : 200, pageFor("USAGE", body.metric, body.range));
    }
    state.activeUsage--;
    return;
  }
  if (path === "/api/admin/fx-rates/current") return sendJson(res, 200, { as_of: now, pairs: [] });
  if (path.startsWith("/api/")) return sendJson(res, 200, []);

  const prefix = "/app/";
  if (path.startsWith(prefix) && path !== prefix) {
    const candidate = join(distRoot, normalize(path.slice(prefix.length)));
    try {
      if (statSync(candidate).isFile()) {
        res.writeHead(200, { "content-type": mime.get(extname(candidate)) ?? "application/octet-stream" });
        return res.end(readFileSync(candidate));
      }
    } catch { /* Vue Router owns non-file paths. */ }
  }
  res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  res.end(readFileSync(join(distRoot, "index.html")));
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const appPort = server.address().port;
const probe = createServer();
await new Promise((resolve) => probe.listen(0, "127.0.0.1", resolve));
const debugPort = probe.address().port;
await new Promise((resolve) => probe.close(resolve));
const chrome = spawn(chromeBinary, [
  "--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run", "--no-default-browser-check",
  `--remote-debugging-port=${debugPort}`, "--remote-debugging-address=127.0.0.1",
  `--user-data-dir=${chromeProfile}`, "--lang=en-US", "about:blank",
], { stdio: ["ignore", "ignore", "pipe"] });
let chromeStderr = "";
chrome.stderr.on("data", (chunk) => { chromeStderr += chunk.toString(); });

class Cdp {
  constructor(url) {
    this.ws = new WebSocket(url);
    this.id = 0;
    this.pending = new Map();
    this.ready = new Promise((resolve, reject) => { this.ws.onopen = resolve; this.ws.onerror = reject; });
    this.ws.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) {
        if (message.method === "Runtime.exceptionThrown") state.browserErrors.push(message.params?.exceptionDetails?.text ?? "exception");
        if (message.method === "Runtime.consoleAPICalled" && message.params?.type === "error") state.browserErrors.push(message.params.args?.map((arg) => arg.value ?? arg.description).join(" ") ?? "console error");
        if (message.method === "Network.requestWillBeSent") {
          const requestUrl = new URL(message.params.request.url);
          if (["http:", "https:"].includes(requestUrl.protocol) && requestUrl.hostname !== "127.0.0.1") state.externalRequests.push(requestUrl.href);
        }
        return;
      }
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      message.error ? pending.reject(new Error(message.error.message)) : pending.resolve(message.result);
    };
  }
  async send(method, params = {}) {
    await this.ready;
    const id = ++this.id;
    const result = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
    this.ws.send(JSON.stringify({ id, method, params }));
    return result;
  }
  close() { this.ws.close(); }
}
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function debugJson(path, init) {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init);
      if (response.ok) return response.json();
    } catch { /* Chrome is starting. */ }
    await delay(100);
  }
  throw new Error(`Chrome debugging endpoint did not start: ${chromeStderr.slice(-1500)}`);
}
let cdp;
try {
  await debugJson("/json/version");
  const target = await debugJson(`/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/app/admin/usage-statistics`)}`, { method: "PUT" });
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await Promise.all([cdp.send("Page.enable"), cdp.send("Runtime.enable"), cdp.send("Network.enable")]);
  await cdp.send("Emulation.setTimezoneOverride", { timezoneId: "America/Los_Angeles" });
  const evaluate = async (expression) => {
    const result = await cdp.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
    return result.result.value;
  };
  const waitFor = async (expression, label, timeoutMs = 10_000) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (await evaluate(expression)) return;
      await delay(80);
    }
    throw new Error(`Timed out waiting for ${label}: ${String(await evaluate("document.body?.innerText ?? ''")).slice(0, 1800)}`);
  };
  const waitForServer = async (predicate, label, timeoutMs = 10_000) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (predicate()) return;
      await delay(50);
    }
    throw new Error(`Timed out waiting for ${label}: ${JSON.stringify(state.usage.at(-1))}`);
  };
  const viewport = async (width, height, mobile = false) => {
    await cdp.send("Emulation.setDeviceMetricsOverride", { width, height, screenWidth: width, screenHeight: height, deviceScaleFactor: 1, mobile });
    await cdp.send("Emulation.setTouchEmulationEnabled", { enabled: mobile, maxTouchPoints: 1 });
  };
  const navigate = async (path, width = 1440, height = 900, mobile = false) => {
    await viewport(width, height, mobile);
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/app/admin/${path}` });
    await waitFor("document.readyState === 'complete'", `${path} document`);
  };
  const capture = async (name) => {
    const screenshot = await cdp.send("Page.captureScreenshot", { format: "png", captureBeyondViewport: false });
    writeFileSync(join(evidenceDir, name), Buffer.from(screenshot.data, "base64"));
  };
  const fits = async (label) => {
    const size = await evaluate("({ documentWidth: document.documentElement.scrollWidth, viewportWidth: innerWidth })");
    assert.ok(size.documentWidth <= size.viewportWidth + 1, `${label} overflows: ${JSON.stringify(size)}`);
    return size;
  };
  const chartCount = (root, sections) => evaluate(`(() => {
    const nodes = [...document.querySelectorAll(${JSON.stringify(`${root} ${sections}`)})];
    return { sections: nodes.length, canvases: nodes.filter((node) => {
      const canvas = node.querySelector('canvas');
      return canvas && canvas.width > 0 && canvas.height > 0;
    }).length };
  })()`);
  const click = (expression) => evaluate(`(() => { const node = ${expression}; if (!node) return false; node.click(); return true; })()`);
  const clickButton = (root, label) => click(`[...document.querySelectorAll(${JSON.stringify(`${root} button`)})].find(node => node.textContent?.trim() === ${JSON.stringify(label)})`);
  const select = (selector, value) => evaluate(`(() => {
    const node = document.querySelector(${JSON.stringify(selector)});
    if (!node) return false;
    node.value = ${JSON.stringify(value)};
    node.dispatchEvent(new Event('change', { bubbles: true }));
    return true;
  })()`);
  const setInput = (selector, value) => evaluate(`(() => {
    const node = document.querySelector(${JSON.stringify(selector)});
    if (!node) return false;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(node, ${JSON.stringify(value)});
    node.dispatchEvent(new Event('input', { bubbles: true }));
    return true;
  })()`);

  await navigate("usage-statistics");
  await waitFor("Boolean(document.querySelector('[data-usage-statistics] [role=status]'))", "initial loading state");
  await waitFor("document.querySelectorAll('[data-usage-group]').length === 3", "usage groups");
  await waitFor("document.querySelectorAll('[data-usage-group] canvas').length === 3", "usage ECharts canvases");
  assert.deepEqual(await chartCount("[data-usage-statistics]", "[data-usage-trend]"), { sections: 3, canvases: 3 });
  assert.equal(await evaluate("document.querySelectorAll('[data-usage-card]').length"), 3);
  assert.equal(await evaluate("document.querySelectorAll('[data-usage-rank]').length"), 6);
  assert.equal(await evaluate("document.body.innerText.includes('Asia/Shanghai')"), true);
  assert.equal(await evaluate("document.body.innerText.includes('Old User')"), true);
  assert.equal(await evaluate("document.querySelector('[data-usage-group=money]').innerText.includes('USD 123.456789012345')"), true);
  assert.deepEqual(state.usage[0].range, fixedRange, "server range is authoritative in browser timezone");
  assert.equal(state.usage[0].metric, "VALUATION");
  assert.equal(await select("#usage-user", "91"), true);
  await waitFor("location.search.includes('st_user=91')", "User filter URL");
  for (let n = 0; n < 40 && state.usage.at(-1)?.filters?.user_id !== 91; n++) await delay(50);
  assert.equal(state.usage.at(-1).filters.user_id, 91);
  assert.equal(await evaluate("location.search.includes('st_api_key')"), false);
  assert.equal(await select("#usage-user", "ALL"), true);
  await waitFor("!location.search.includes('st_user=')", "cleared User filter URL");
  await fits("usage desktop");
  await capture("usage-desktop.png");

  assert.equal(await clickButton("[data-usage-group=money]", "Cost"), true);
  await waitFor("document.querySelector('[data-usage-group=money]').innerText.includes('USD 5.00')", "cost view");
  assert.equal(state.usage.at(-1).metric, "COST");
  assert.equal(await clickButton("[data-usage-group=money]", "Wallet debit"), true);
  await waitFor("document.querySelector('[data-usage-group=money]').innerText.includes('USD 3.00')", "wallet view");
  assert.equal(state.usage.at(-1).metric, "WALLET_DEBIT");
  assert.equal(await clickButton("[data-usage-group=money]", "Valuation"), true);
  await waitFor("document.querySelector('[data-usage-group=money]').innerText.includes('USD 123.456789012345')", "valuation return");
  await cdp.send("Page.bringToFront");
  await evaluate("(() => { const node = [...document.querySelectorAll('[data-usage-group=money] button')].find(item => item.textContent?.trim() === 'Cost'); node.scrollIntoView({ block: 'center' }); window.focus(); node.focus(); return document.activeElement === node; })()");
  assert.equal(await evaluate("document.activeElement?.textContent?.trim()"), "Cost");
  assert.equal(await clickButton("[data-usage-filters]", "More filters"), true);
  await waitFor("Boolean(document.querySelector('[data-usage-more-filters]'))", "more filters");
  assert.equal(await select("[data-usage-more-filters] label:nth-child(3) select", "DEBIT"), true);
  await waitFor("location.search.includes('st_wallet=DEBIT')", "wallet filter URL");
  await waitForServer(() => state.usage.at(-1)?.filters.wallet === "DEBIT", "wallet filter request");
  assert.equal(state.usage.at(-1).filters.wallet, "DEBIT");
  assert.equal(await select("[data-usage-more-filters] label:nth-child(4) select", "UNCLASSIFIED"), true);
  await waitFor("location.search.includes('st_cost=UNCLASSIFIED')", "legacy cost filter URL");
  await waitForServer(() => state.usage.at(-1)?.filters.cost === "UNCLASSIFIED", "legacy cost filter request");
  assert.equal(state.usage.at(-1).filters.cost, "UNCLASSIFIED");

  assert.equal(await clickButton("[data-usage-filters]", "Yesterday"), true);
  await waitFor("location.search.includes('st_preset=YESTERDAY')", "yesterday preset URL");
  await waitForServer(() => state.ranges.at(-1)?.preset === "YESTERDAY", "yesterday range resolution");
  assert.equal(await clickButton("[data-usage-filters]", "Today"), true);
  await waitFor("location.search.includes('st_preset=TODAY')", "today preset URL");
  await waitForServer(() => state.ranges.at(-1)?.preset === "TODAY", "today range resolution");

  assert.equal(await setInput("[data-usage-filters] input[aria-label='Start date']", "2026-09-23"), true);
  assert.equal(await setInput("[data-usage-filters] input[aria-label='End date']", "2026-09-24"), true);
  assert.equal(await evaluate("location.search.includes('st_time=CUSTOM')"), false, "draft must not alter applied URL");
  assert.equal(await clickButton("[data-usage-filters]", "Apply custom period"), true);
  await waitFor("location.search.includes('st_time=CUSTOM')", "applied custom range URL");
  assert.equal(state.ranges.at(-1).kind, "CUSTOM");
  assert.equal(state.ranges.at(-1).start_local.slice(0, 10), "2026-09-23");

  state.failNextUsage = true;
  assert.equal(await clickButton("[data-usage-group=money]", "Cost"), true);
  await waitFor("Boolean(document.querySelector('[data-usage-statistics] [role=alert]'))", "inline refresh error");
  assert.equal(await evaluate("document.querySelectorAll('[data-usage-group]').length"), 3, "old charts survive refresh error");
  assert.equal(await clickButton("[data-usage-statistics] [role=alert]", "Retry"), true);
  await waitFor("!document.querySelector('[data-usage-statistics] [role=alert]')", "retry clears error");
  state.partial = true;
  state.projectionMode = "LAGGING";
  assert.equal(await clickButton("[data-usage-group=money]", "Wallet debit"), true);
  await waitFor("document.querySelector('[data-usage-statistics]').innerText.includes('Projection is catching up')", "lagging projection");
  assert.equal(await evaluate("document.querySelector('[data-usage-group=money]').innerText.includes('Partial')"), false);

  const maxActiveBeforeCancellation = state.maxActiveUsage;
  assert.ok(maxActiveBeforeCancellation <= 1, `ordinary refreshes must be serialized: ${maxActiveBeforeCancellation}`);
  state.delayNextUsageMs = 3_000;
  assert.equal(await clickButton("[data-usage-group=money]", "Cost"), true);
  await waitForServer(() => state.usage.at(-1)?.metric === "COST", "delayed cost request");
  assert.equal(await clickButton("[data-usage-group=money]", "Wallet debit"), true);
  await waitForServer(() => state.usage.at(-1)?.metric === "WALLET_DEBIT", "newer wallet request");
  await waitFor("document.querySelector('[data-usage-group=money]').innerText.includes('USD 3.00')", "newer wallet response wins");
  await waitForServer(() => state.abortedUsage >= 1, "superseded request cancellation");
  state.delayNextUsageMs = 3_000;
  assert.equal(await clickButton("[data-usage-group=money]", "Valuation"), true);
  await waitForServer(() => state.usage.at(-1)?.metric === "VALUATION", "delayed request before route exit");

  await navigate("dashboard", 1440, 900);
  await waitForServer(() => state.abortedUsage >= 2, "route exit cancellation");
  await waitFor("document.querySelectorAll('[data-home-group]').length === 4", "home chart groups");
  await waitFor("document.querySelectorAll('[data-home-statistics] canvas').length >= 8", "home ECharts canvases");
  assert.deepEqual(await chartCount("[data-home-statistics]", "[data-home-group]"), { sections: 4, canvases: 4 });
  assert.equal(await evaluate("document.querySelectorAll('[data-home-card]').length"), 4);
  assert.equal(await evaluate("document.querySelectorAll('[data-home-sparkline]').length"), 4);
  await fits("home desktop");
  await capture("home-desktop.png");
  await evaluate("document.querySelector('[data-home-group=money]').scrollIntoView({ block: 'center' })");
  await capture("home-desktop-chart.png");

  state.partial = false;
  state.projectionMode = "READY";
  await navigate("usage-statistics", 390, 844, true);
  await waitFor("document.querySelectorAll('[data-usage-group]').length === 3", "mobile usage groups");
  assert.deepEqual(await chartCount("[data-usage-statistics]", "[data-usage-trend]"), { sections: 3, canvases: 3 });
  const mobileUsage = await fits("usage 390px");
  await capture("usage-mobile-390.png");
  await evaluate("document.querySelector('[data-usage-group=money]').scrollIntoView({ block: 'center' })");
  await capture("usage-mobile-money-390.png");
  const trendTouchPoint = await evaluate(`(() => {
    const canvas = document.querySelector('[data-usage-group=money] [data-usage-trend] canvas');
    canvas?.scrollIntoView({ block: 'center' });
    const rect = canvas?.getBoundingClientRect();
    return rect ? { x: rect.left + rect.width * 0.2, y: rect.top + rect.height * 0.45 } : null;
  })()`);
  assert.ok(trendTouchPoint);
  await delay(250);
  const chartBeforeTouch = (await cdp.send("Page.captureScreenshot", { format: "png" })).data;
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [trendTouchPoint] });
  await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ x: trendTouchPoint.x + 16, y: trendTouchPoint.y }] });
  await delay(400);
  const chartDuringTouch = (await cdp.send("Page.captureScreenshot", { format: "png" })).data;
  assert.ok(chartDuringTouch !== chartBeforeTouch, "touching an ECharts trend must reveal its tooltip or active axis");
  writeFileSync(join(evidenceDir, "usage-mobile-touch-tooltip-390.png"), Buffer.from(chartDuringTouch, "base64"));
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  const touchPoint = await evaluate(`(() => {
    const node = [...document.querySelectorAll('[data-usage-group=money] button')].find((item) => item.textContent?.trim() === 'Cost');
    node?.scrollIntoView({ block: 'center' });
    const rect = node?.getBoundingClientRect();
    return rect ? { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 } : null;
  })()`);
  assert.ok(touchPoint);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [touchPoint] });
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await waitFor("document.querySelector('[data-usage-group=money]').innerText.includes('USD 5.00')", "touch cost selection");
  assert.equal(await evaluate("getComputedStyle(document.querySelector('[data-usage-rank] li span')).textOverflow"), "ellipsis");
  assert.equal(await evaluate("[...document.querySelectorAll('[data-usage-rank] li span[title]')].some(node => node.title.includes('Old User'))"), true);
  await navigate("dashboard", 390, 844, true);
  await waitFor("document.querySelectorAll('[data-home-group]').length === 4", "mobile home groups");
  const mobileHome = await fits("home 390px");
  await capture("home-mobile-390.png");
  await evaluate("document.querySelector('[data-home-group=money]').scrollIntoView({ block: 'center' })");
  await capture("home-mobile-money-390.png");

  await cdp.send("Emulation.setTimezoneOverride", { timezoneId: "Asia/Tokyo" });
  await navigate("usage-statistics", 1440, 900);
  await waitFor("document.querySelectorAll('[data-usage-group]').length === 3", "timezone reload");
  assert.deepEqual(state.usage.at(-1).range, fixedRange, "browser timezone cannot change app range");
  assert.equal(await evaluate("document.body.innerText.includes('Asia/Shanghai')"), true);
  const beforeHidden = state.usage.length;
  await evaluate("Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'hidden' }); document.dispatchEvent(new Event('visibilitychange'));");
  await delay(5_300);
  assert.equal(state.usage.length, beforeHidden, "hidden page does not poll");
  await evaluate("Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'visible' }); document.dispatchEvent(new Event('visibilitychange'));");
  const visibleDeadline = Date.now() + 3_000;
  while (state.usage.length === beforeHidden && Date.now() < visibleDeadline) await delay(50);
  assert.equal(state.usage.length, beforeHidden + 1, "visibility restore refreshes once");
  const afterRestore = state.usage.length;
  await delay(5_500);
  assert.ok(state.usage.length >= afterRestore + 1 && state.usage.length <= afterRestore + 2,
    `visible preset polling must run at the five-second cadence: ${state.usage.length - afterRestore}`);
  assert.ok(state.maxActiveUsage <= 2, `cancelling an older request must bound server overlap: ${state.maxActiveUsage}`);
  assert.deepEqual(state.browserErrors, [], "browser console errors");
  assert.deepEqual(state.externalRequests, [], "browser external requests");

  console.log(JSON.stringify({
    passed: true, screenshots: ["usage-desktop.png", "home-desktop.png", "home-desktop-chart.png", "usage-mobile-390.png", "usage-mobile-money-390.png", "usage-mobile-touch-tooltip-390.png", "home-mobile-390.png", "home-mobile-money-390.png"],
    usageCalls: state.usage.length, homeCalls: state.home.length,
    maxActiveUsage: state.maxActiveUsage, abortedUsage: state.abortedUsage,
    appTimezone, mobileUsage, mobileHome,
  }));
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  await new Promise((resolve) => { if (chrome.exitCode !== null) resolve(); else chrome.once("exit", resolve); });
  await new Promise((resolve) => server.close(resolve));
  rmSync(temporaryRoot, { recursive: true, force: true });
}
