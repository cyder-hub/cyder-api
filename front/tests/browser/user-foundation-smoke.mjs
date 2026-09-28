#!/usr/bin/env node

import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(fileURLToPath(new URL("../../", import.meta.url)));
const dist = join(root, "dist");
statSync(join(dist, "index.html"));
const temp = mkdtempSync(join(tmpdir(), "cyder-user-smoke-"));
const mime = new Map([[".html", "text/html"], [".js", "text/javascript"], [".css", "text/css"], [".svg", "image/svg+xml"], [".woff2", "font/woff2"]]);
const calls = [];
const wallet = { account_id: 501, currency_code: "USD", status: "OPEN", revision: 1, balance_revision: 1, available_amount_micros: 5_000_000, available_sub_micro_nonzero: false, consumed_amount_micros: 1_000_000, consumed_sub_micro_nonzero: false, unknown_exposure_count: 0, is_negative: false };
const users = [
  { id: 11, username: "alpha", nickname: "Alpha", is_enabled: true, rate_limit_rpm: null, max_concurrent_requests: null, revision: 1, created_at: 1, updated_at: 1, wallet: { ...wallet } },
  { id: 12, username: "beta", nickname: "Beta", is_enabled: true, rate_limit_rpm: null, max_concurrent_requests: null, revision: 1, created_at: 1, updated_at: 1, wallet: { ...wallet, account_id: 502 } },
];
const key = { id: 91, user_id: 11, name: "alpha-key", description: null, default_action: "ALLOW", revision: 1, credential_id: 191, key_prefix: "cyder", key_last4: "1234", is_enabled: true, expires_at: null, can_reveal: true };
const json = (res, status, data) => { res.writeHead(status, { "content-type": "application/json", "cache-control": "no-store" }); res.end(JSON.stringify(status < 400 ? { code: 0, data } : { code: 1, message: data })); };

const app = createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const path = url.pathname;
  let body = null;
  if (req.method !== "GET") {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    try { body = JSON.parse(Buffer.concat(chunks).toString()); } catch { body = null; }
  }
  if (path.startsWith("/ai/manager/api/")) {
    calls.push({ method: req.method, path, search: url.search, body });
    if (path === "/ai/manager/api/auth/bootstrap/status") return json(res, 200, { state: "ready" });
    if (path === "/ai/manager/api/auth/access") return json(res, 200, { access_token: "user-smoke-access", totp_state: "disabled", reauth: { scope: "secret_governance", method: "password", verified_until: Math.floor(Date.now() / 1000) + 3600 } });
    if (path === "/ai/manager/api/statistics/resolve-range") {
      assert.deepEqual(body, { kind: "PRESET", preset: "LAST_THIRTY_DAYS" });
      return json(res, 200, { range: { start_ms: 1, end_ms: Date.now() } });
    }
    if (path === "/ai/manager/api/statistics/usage") {
      const known = { known_sum: "0", known_samples: 0, unknown_samples: 0 };
      return json(res, 200, {
        request: { total_count: 27 },
        token: {
          total_known_lower_bound: "63",
          uncached_input: { known_sum: "63", known_samples: 1, unknown_samples: 0 },
          cache_write_input: known, cache_read_input: known, output: known,
        },
        money: { totals: { by_currency: { USD: { source_known_picos: "1230000000000", unknown_amount_count: 0, pending_projection_count: 0 } } } },
      });
    }
    if (path === "/ai/manager/api/user" && req.method === "GET") {
      const matches = url.searchParams.has("name") ? users.filter((user) => user.username.includes(url.searchParams.get("name")) || user.nickname.toLowerCase().includes(url.searchParams.get("name").toLowerCase())) : users;
      const offset = Number(url.searchParams.get("offset") ?? 0);
      const limit = Number(url.searchParams.get("limit") ?? 20);
      return json(res, 200, { items: matches.slice(offset, offset + limit), total: matches.length });
    }
    if (path === "/ai/manager/api/user/keys/91/owner") return json(res, 200, 11);
    if (path === "/ai/manager/api/user/11" && req.method === "GET") return json(res, 200, users[0]);
    if (path === "/ai/manager/api/user/11" && req.method === "PUT") { Object.assign(users[0], body, { revision: users[0].revision + 1 }); return json(res, 200, users[0]); }
    if (path === "/ai/manager/api/user/11/plan") return json(res, 200, null);
    if (path === "/ai/manager/api/user/11/keys" && req.method === "GET") return json(res, 200, { items: [key], total: 1 });
    if (path === "/ai/manager/api/user/11/keys/91" && req.method === "GET") return json(res, 200, { key, acl_rules: [] });
    if (path === "/ai/manager/api/user/11/keys/91/reveal") return json(res, 200, { key, api_key: "cyder-smoke-secret" });
    return json(res, 404, "not found");
  }
  const prefix = "/ai/manager/ui/";
  if (path.startsWith(prefix) && path !== prefix) {
    const file = join(dist, normalize(path.slice(prefix.length)));
    try { if (statSync(file).isFile()) { res.writeHead(200, { "content-type": mime.get(extname(file)) ?? "application/octet-stream" }); return res.end(readFileSync(file)); } } catch { /* SPA route */ }
  }
  res.writeHead(200, { "content-type": "text/html" });
  res.end(readFileSync(join(dist, "index.html")));
});

await new Promise((resolve) => app.listen(0, "127.0.0.1", resolve));
const appPort = app.address().port;
const probe = createServer();
await new Promise((resolve) => probe.listen(0, "127.0.0.1", resolve));
const debugPort = probe.address().port;
await new Promise((resolve) => probe.close(resolve));
const chrome = spawn(process.env.CHROME_BIN || "/usr/bin/google-chrome", ["--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run", `--remote-debugging-port=${debugPort}`, `--user-data-dir=${join(temp, "chrome")}`, "--lang=en-US", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
let chromeError = "";
chrome.stderr.on("data", (chunk) => { chromeError += chunk.toString(); });

class Cdp {
  constructor(url) {
    this.ws = new WebSocket(url); this.id = 0; this.pending = new Map();
    this.ready = new Promise((resolve, reject) => { this.ws.onopen = resolve; this.ws.onerror = reject; });
    this.ws.onmessage = (event) => { const message = JSON.parse(event.data); if (!message.id) return; const pending = this.pending.get(message.id); if (!pending) return; this.pending.delete(message.id); if (message.error) pending.reject(new Error(message.error.message)); else pending.resolve(message.result); };
  }
  async send(method, params = {}) { await this.ready; const id = ++this.id; const result = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject })); this.ws.send(JSON.stringify({ id, method, params })); return result; }
  close() { this.ws.close(); }
}
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function poll(path, init) { for (let n = 0; n < 100; n++) { try { const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init); if (response.ok) return response.json(); } catch { /* browser startup */ } await delay(100); } throw new Error("Chrome did not start"); }
let cdp;
try {
  await poll("/json/version");
  const target = await poll(`/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/ai/manager/ui/user`)}`, { method: "PUT" });
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await cdp.send("Page.enable"); await cdp.send("Runtime.enable");
  const evaluate = async (expression) => { const result = await cdp.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (result.exceptionDetails) throw new Error(result.exceptionDetails.text); return result.result.value; };
  const waitFor = async (expression, label) => { for (let n = 0; n < 100; n++) { if (await evaluate(expression)) return; await delay(100); } throw new Error(`Timeout: ${label}; URL: ${await evaluate("location.href")}; body: ${await evaluate("document.body?.innerText.slice(0, 1200)")}`); };
  const click = async (text) => { const result = await evaluate(`(() => { const button = [...document.querySelectorAll('button')].find((node) => node.textContent.trim() === ${JSON.stringify(text)}); if (!button) return false; button.focus(); button.click(); return true; })()`); assert.equal(result, true, `button ${text}`); };
  const setInput = async (id, value) => { const result = await evaluate(`(() => { const input = document.getElementById(${JSON.stringify(id)}); if (!input) return false; input.value = ${JSON.stringify(value)}; input.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`); assert.equal(result, true, `input ${id}`); };
  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/ai/manager/ui/user` });
  await waitFor("document.body?.innerText.includes('Alpha') && document.body?.innerText.includes('Beta')", "multiple Users");
  assert.equal(await evaluate("document.querySelectorAll('button').length > 0"), true);
  const searchPoint = await evaluate("(() => { const r = document.getElementById('user-search-mode')?.getBoundingClientRect(); return r ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null; })()");
  assert.ok(searchPoint);
  await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...searchPoint, button: "left", clickCount: 1 });
  await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...searchPoint, button: "left", clickCount: 1 });
  await waitFor("Boolean([...document.querySelectorAll('[role=option]')].find((node) => node.textContent.includes('Key prefix')))", "prefix search option");
  const optionPoint = await evaluate("(() => { const r = [...document.querySelectorAll('[role=option]')].find((node) => node.textContent.includes('Key prefix'))?.getBoundingClientRect(); return r ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null; })()");
  assert.ok(optionPoint);
  await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...optionPoint, button: "left", clickCount: 1 });
  await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...optionPoint, button: "left", clickCount: 1 });
  await setInput("user-search", "cyder"); await click("Search");
  await waitFor("document.body?.innerText.includes('Alpha') && document.body?.innerText.includes('Beta')", "multiple prefix matches");
  for (let n = 0; n < 30 && !calls.some((call) => call.path === "/ai/manager/api/user" && call.search.includes("key_prefix=cyder")); n++) await delay(100);
  assert.equal(calls.some((call) => call.path === "/ai/manager/api/user" && call.search.includes("key_prefix=cyder")), true, "prefix search must use server filtering");
  await click("Open");
  await waitFor("location.pathname.endsWith('/user/11') && document.body.innerText.includes('Shared wallet')", "User detail");
  await waitFor("document.getElementById('user-usage-summary')?.innerText.includes('27') && document.getElementById('user-usage-summary')?.innerText.includes('USD 1.23')", "User usage summary");
  assert.equal(calls.some((call) => call.path === "/ai/manager/api/statistics/usage" && call.body?.filters?.user_id === 11 && call.body?.metric === "WALLET_DEBIT"), true, "User usage summary must filter by owner");
  assert.equal(await evaluate("document.getElementById('detail-username')?.readOnly"), true);
  await setInput("detail-concurrency", "0"); await click("Save");
  assert.equal(calls.some((call) => call.method === "PUT" && call.path === "/ai/manager/api/user/11"), false, "zero concurrency must be rejected");
  await setInput("detail-concurrency", "3"); await click("Save");
  await waitFor("document.body.innerText.includes('User settings saved')", "User update feedback");
  assert.equal(calls.find((call) => call.method === "PUT" && call.path === "/ai/manager/api/user/11")?.body.max_concurrent_requests, 3);
  await click("Manage Key");
  await waitFor("Boolean(document.querySelector('[data-modal-layer=base][role=dialog]'))", "Key drawer");
  await click("Edit Key");
  await waitFor("Boolean(document.querySelector('[data-modal-layer=nested][role=dialog]'))", "nested Key editor");
  assert.equal(await evaluate("document.querySelector('[data-modal-layer=nested][role=dialog]')?.contains(document.activeElement)"), true);
  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  const fit = await evaluate("(() => { const r = document.querySelector('[data-modal-layer=nested][role=dialog]')?.getBoundingClientRect(); return !!r && r.left >= -1 && r.right <= innerWidth + 1; })()");
  assert.equal(fit, true, "mobile Key editor fits viewport");
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/ai/manager/ui/user` });
  await waitFor("location.pathname.endsWith('/user') && document.body?.innerText.includes('Alpha')", "fresh User list");
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/ai/manager/ui/api_key?api_key_id=91` });
  await waitFor("location.pathname.endsWith('/user/11') && location.search.includes('key_id=91')", "legacy deep link");
  await waitFor("Boolean(document.querySelector('[data-modal-layer=base][role=dialog]'))", "legacy Key drawer");
  console.log(JSON.stringify({ passed: true, users: 2, user_update: true, usage_summary: true, zero_limit_rejected: true, desktop_drawer: true, mobile_nested_dialog: true, legacy_key_link: true }));
} catch (error) { console.error(error); console.error("Recent API calls:", JSON.stringify(calls.slice(-12))); if (chromeError) console.error(chromeError.slice(-2000)); process.exitCode = 1; }
finally { cdp?.close(); chrome.kill("SIGTERM"); await new Promise((resolve) => app.close(resolve)); rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }

if (!process.exitCode) {
  for (const [script, args] of [
    ["home-usage-accounting-smoke.mjs", []],
    ["r102-image-management-smoke.mjs", ["--tables-only"]],
  ]) {
    const result = spawnSync(process.execPath, [fileURLToPath(new URL(script, import.meta.url)), ...args], { stdio: "inherit" });
    if (result.status !== 0) { process.exitCode = result.status ?? 1; break; }
  }
}
