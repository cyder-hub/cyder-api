#!/usr/bin/env node
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const dist = fileURLToPath(new URL("../../dist/", import.meta.url));
statSync(join(dist, "index.html"));
const temporary = mkdtempSync(join(tmpdir(), "cyder-user-smoke-"));
const mime = new Map([[".html", "text/html"], [".js", "text/javascript"], [".css", "text/css"], [".svg", "image/svg+xml"], [".woff2", "font/woff2"]]);
const subject = { user_id: 1, username: "admin", nickname: "Operator", role: "admin", is_enabled: true };
const calls = [];
let defaultsCalls = 0;
let configuredCurrency = "CNY";
let nextUserId = 20;
let uncertainResetDelivered = false;
const wallet = (id, currency = "USD") => ({ account_id: id + 500, currency_code: currency, status: "OPEN", revision: 1, balance_revision: 1, available_amount_micros: 0, available_sub_micro_nonzero: false, consumed_amount_micros: 0, consumed_sub_micro_nonzero: false, unknown_exposure_count: 0, is_negative: false });
const user = (id, username, role = "user", hasPassword = true, currency = "USD") => ({ id, username, nickname: username, role, has_password: hasPassword, credential_revision: hasPassword ? 1 : 0, is_enabled: true, rate_limit_rpm: null, max_concurrent_requests: null, revision: 1, created_at: 1, updated_at: 1, wallet: wallet(id, currency) });
const users = [user(1, "admin", "admin"), user(11, "legacy", "user", false)];
const json = (response, status, data) => { response.writeHead(status, { "content-type": "application/json", "cache-control": "no-store" }); response.end(JSON.stringify(status < 400 ? { code: 0, data } : { code: 1, msg: "mock error" })); };

const server = createServer(async (request, response) => {
  const url = new URL(request.url ?? "/", "http://127.0.0.1");
  const path = url.pathname;
  if (path.startsWith("/api/")) {
    let body = null;
    if (request.method !== "GET") {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      try { body = JSON.parse(Buffer.concat(chunks).toString()); } catch { /* Empty body. */ }
    }
    calls.push({ method: request.method, path, body });
    if (path === "/api/auth/bootstrap/status") return json(response, 200, { initialized: true });
    if (path === "/api/auth/login/password") {
      if (body?.username !== "admin" || body?.password !== "test-password") return json(response, 401, null);
      response.setHeader("set-cookie", "cyder_test=admin; Path=/api/auth; HttpOnly; SameSite=Strict");
      return json(response, 200, { state: "authenticated", access_token: "admin-access", subject });
    }
    if (path === "/api/auth/access") return request.headers.cookie?.includes("cyder_test=admin") ? json(response, 200, { access_token: "admin-access", subject }) : json(response, 401, null);
    if (path === "/api/auth/totp/status") return json(response, 200, { enabled: false });
    if (path === "/api/auth/reauth") return json(response, 200, { approval_ticket: `ticket-${calls.length}`, expires_in: 60 });
    if (path === "/api/admin/user/defaults") {
      defaultsCalls += 1;
      return defaultsCalls === 1 ? json(response, 503, null) : json(response, 200, { default_currency: configuredCurrency });
    }
    if (path === "/api/admin/user" && request.method === "GET") {
      const name = url.searchParams.get("name");
      const matches = name ? users.filter((item) => item.username.includes(name) || item.nickname.includes(name)) : users;
      const offset = Number(url.searchParams.get("offset") ?? 0);
      const limit = Number(url.searchParams.get("limit") ?? 20);
      return json(response, 200, { items: matches.slice(offset, offset + limit), total: matches.length });
    }
    if (path === "/api/admin/user" && request.method === "POST") {
      assert.ok(body.approval_ticket?.startsWith("ticket-"));
      const created = user(nextUserId++, body.username, "user", true, body.currency_code);
      created.nickname = body.nickname;
      created.wallet.available_amount_micros = body.opening_balance_micros;
      users.push(created);
      if (body.username === "uncertain") return json(response, 503, null);
      return json(response, 200, { user: created, password: `password-for-${created.username}` });
    }
    const detail = /^\/api\/admin\/user\/(\d+)(?:\/(.*))?$/.exec(path);
    if (detail) {
      const found = users.find((item) => item.id === Number(detail[1]));
      if (!found) return json(response, 404, null);
      if (!detail[2] && request.method === "GET") return json(response, 200, found);
      if (detail[2] === "plan") return json(response, 200, null);
      if (detail[2] === "keys") return json(response, 200, { items: [], total: 0 });
      if (detail[2] === "password/reset" && request.method === "POST") {
        assert.equal(body.expected_credential_revision, found.credential_revision);
        assert.ok(body.approval_ticket?.startsWith("ticket-"));
        found.has_password = true; found.credential_revision += 1;
        if (found.id === 21 && !uncertainResetDelivered) { uncertainResetDelivered = true; return json(response, 503, null); }
        return json(response, 200, { user_id: found.id, credential_revision: found.credential_revision, password: `reset-for-${found.username}` });
      }
    }
    if (path === "/api/admin/statistics/resolve-range") return json(response, 200, { range: { start_ms: 1, end_ms: Date.now() } });
    if (path === "/api/admin/statistics/usage") return json(response, 200, { request: { total_count: 0 }, token: { total_known_lower_bound: "0", uncached_input: { known_sum: "0", known_samples: 0, unknown_samples: 0 }, cache_write_input: { known_sum: "0", known_samples: 0, unknown_samples: 0 }, cache_read_input: { known_sum: "0", known_samples: 0, unknown_samples: 0 }, output: { known_sum: "0", known_samples: 0, unknown_samples: 0 } }, money: { totals: { by_currency: {} } } });
    return json(response, 200, {});
  }
  if (path === "/app" || path === "/app/" || path.startsWith("/app/")) {
    const relative = path.replace(/^\/app\/?/, "");
    if (relative.startsWith("assets/")) {
      const file = join(dist, normalize(relative));
      try { if (statSync(file).isFile()) { response.writeHead(200, { "content-type": mime.get(extname(file)) ?? "application/octet-stream" }); return response.end(readFileSync(file)); } } catch { /* Missing asset. */ }
      response.writeHead(404); return response.end();
    }
    response.writeHead(200, { "content-type": "text/html" }); return response.end(readFileSync(join(dist, "index.html")));
  }
  response.writeHead(404); response.end();
});

class Cdp {
  constructor(url) { this.socket = new WebSocket(url); this.sequence = 0; this.pending = new Map(); this.ready = new Promise((resolve, reject) => { this.socket.onopen = resolve; this.socket.onerror = reject; }); this.socket.onmessage = (event) => { const message = JSON.parse(event.data); const pending = this.pending.get(message.id); if (!pending) return; this.pending.delete(message.id); if (message.error) pending.reject(new Error(message.error.message)); else pending.resolve(message.result); }; }
  async send(method, params = {}) { await this.ready; const id = ++this.sequence; const response = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject })); this.socket.send(JSON.stringify({ id, method, params })); return response; }
  close() { this.socket.close(); }
}
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function pollDebug(port, path, init) { for (let n = 0; n < 100; n++) { try { const response = await fetch(`http://127.0.0.1:${port}${path}`, init); if (response.ok) return response.json(); } catch { /* Startup. */ } await delay(100); } throw new Error("Chrome did not start"); }
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const appPort = server.address().port;
const probe = createServer(); await new Promise((resolve) => probe.listen(0, "127.0.0.1", resolve)); const debugPort = probe.address().port; await new Promise((resolve) => probe.close(resolve));
const chrome = spawn(process.env.CHROME_BIN || "/usr/bin/google-chrome", ["--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run", `--remote-debugging-port=${debugPort}`, `--user-data-dir=${join(temporary, "chrome")}`, "--lang=en-US", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
let chromeError = ""; chrome.stderr.on("data", (chunk) => { chromeError += chunk.toString(); });
let cdp;
try {
  await pollDebug(debugPort, "/json/version");
  const target = await pollDebug(debugPort, `/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/app/login`)}`, { method: "PUT" });
  cdp = new Cdp(target.webSocketDebuggerUrl); await cdp.send("Page.enable"); await cdp.send("Runtime.enable");
  const evaluate = async (expression) => { const result = await cdp.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (result.exceptionDetails) throw new Error(result.exceptionDetails.text); return result.result.value; };
  const waitFor = async (expression, label) => { for (let n = 0; n < 120; n++) { try { if (await evaluate(expression)) return; } catch { /* Navigation briefly replaces the execution context. */ } await delay(100); } throw new Error(`Timeout: ${label}; URL: ${await evaluate("location.href")}; body: ${await evaluate("document.body?.innerText.slice(0, 900)")}`); };
  const navigate = async (path) => cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}${path}` });
  const click = async (label, last = false) => { const clicked = await evaluate(`(() => { const buttons = [...document.querySelectorAll('button')].filter((item) => item.textContent.trim() === ${JSON.stringify(label)}); const button = buttons[${last ? "buttons.length - 1" : "0"}]; if (!button) return false; button.click(); return true; })()`); assert.equal(clicked, true, `button ${label}`); };
  const mouseClick = async (selector) => { const point = await evaluate(`(() => { const bounds = document.querySelector(${JSON.stringify(selector)})?.getBoundingClientRect(); return bounds ? { x: bounds.left + bounds.width / 2, y: bounds.top + bounds.height / 2 } : null; })()`); assert.ok(point, `mouse target ${selector}`); await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...point, button: "left", clickCount: 1 }); await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...point, button: "left", clickCount: 1 }); };
  const setInput = async (selector, value) => { const set = await evaluate(`(() => { const input = document.querySelector(${JSON.stringify(selector)}); if (!input) return false; input.value = ${JSON.stringify(value)}; input.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`); assert.equal(set, true, `input ${selector}`); };
  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await navigate("/app/login");
  await waitFor("Boolean(document.querySelector('input[autocomplete=username]'))", "login form");
  await setInput("input[autocomplete=username]", "admin"); await setInput("input[autocomplete=current-password]", "test-password");
  await evaluate("document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("location.pathname === '/app/account'", "admin account");
  await navigate("/app/admin/user");
  await waitFor("document.body.innerText.includes('legacy')", "User list");
  await click("Create user");
  await waitFor("document.body.innerText.includes('Could not load the configured wallet currency')", "default currency failure");
  assert.equal(await evaluate("[...document.querySelectorAll('button')].filter((button) => button.textContent.trim() === 'Create user').at(-1)?.disabled"), true);
  await click("Retry");
  await waitFor("document.querySelector('#new-currency')?.textContent.includes('CNY')", "server CNY default");
  await setInput("#new-username", "fresh"); await setInput("#new-nickname", "Fresh");
  await evaluate("document.querySelector('#create-user-form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))", "create reauth");
  await setInput("[data-modal-layer=system] input[type=password]", "test-password"); await click("Verify and continue");
  await waitFor("document.querySelector('#issued-user-password')?.value === 'password-for-fresh'", "one-time create password");
  const created = calls.find((call) => call.method === "POST" && call.path === "/api/admin/user" && call.body?.username === "fresh");
  assert.equal(created.body.currency_code, "CNY"); assert.equal(created.body.opening_balance_micros, 0);
  await click("I have saved the password");
  await waitFor("location.pathname.endsWith('/user/20')", "created user detail");
  assert.equal(await evaluate("document.body.innerText.includes('password-for-fresh')"), false, "plaintext cleared after acknowledgement");
  await navigate("/app/admin/user/11");
  await waitFor("document.body.innerText.includes('No password configured')", "historical user credential state");
  await click("Initialize password");
  await waitFor("Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))", "reset reauth");
  await setInput("[data-modal-layer=system] input[type=password]", "test-password"); await click("Verify and continue");
  await waitFor("document.querySelector('#issued-user-password')?.value === 'reset-for-legacy'", "one-time reset password");
  const reset = calls.find((call) => call.path === "/api/admin/user/11/password/reset");
  assert.equal(reset.body.expected_credential_revision, 0);
  await click("I have saved the password");
  await waitFor("document.body.innerText.includes('Password configured')", "credential status refreshed");
  await navigate("/app/admin/user/1");
  await waitFor("document.body.innerText.includes('Login credential')", "admin detail");
  assert.equal(await evaluate("Boolean(document.querySelector('#detail-enabled'))"), false, "admin cannot be disabled");
  assert.equal(await evaluate("[...document.querySelectorAll('button')].some((button) => button.textContent.trim() === 'Reset password')"), false, "admin reset hidden");
  configuredCurrency = "USD";
  await navigate("/app/admin/user"); await waitFor("document.body.innerText.includes('legacy')", "User list after reset");
  await click("Create user"); await waitFor("document.querySelector('#new-currency')?.textContent.includes('USD')", "server USD default");
  await mouseClick("#new-currency");
  await waitFor("Boolean([...document.querySelectorAll('[role=option]')].find((option) => option.textContent.includes('CNY')))", "explicit CNY option");
  await mouseClick("[role=option]:first-child");
  await waitFor("document.querySelector('#new-currency')?.textContent.includes('CNY')", "explicit currency selection");
  await setInput("#new-username", "selected"); await setInput("#new-nickname", "Selected");
  await evaluate("document.querySelector('#create-user-form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))", "selected create reauth");
  await setInput("[data-modal-layer=system] input[type=password]", "test-password"); await click("Verify and continue");
  await waitFor("document.querySelector('#issued-user-password')?.value === 'password-for-selected'", "selected currency create");
  assert.equal(calls.find((call) => call.path === "/api/admin/user" && call.body?.username === "selected")?.body.currency_code, "CNY");
  await click("I have saved the password"); await waitFor("location.pathname.endsWith('/user/21')", "selected user detail");
  await click("Reset password");
  await waitFor("Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))", "uncertain reset reauth");
  await setInput("[data-modal-layer=system] input[type=password]", "test-password"); await click("Verify and continue");
  await waitFor("document.body.innerText.includes('The reset response was uncertain')", "uncertain reset status");
  assert.equal(calls.filter((call) => call.path === "/api/admin/user/21/password/reset").length, 1, "no automatic duplicate reset");
  await click("Reset password");
  await waitFor("Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))", "explicit reset reauth");
  await setInput("[data-modal-layer=system] input[type=password]", "test-password"); await click("Verify and continue");
  await waitFor("document.querySelector('#issued-user-password')?.value === 'reset-for-selected'", "explicit password recovery");
  assert.equal(calls.filter((call) => call.path === "/api/admin/user/21/password/reset").at(-1).body.expected_credential_revision, 2);
  await click("I have saved the password");
  await navigate("/app/admin/user"); await waitFor("document.body.innerText.includes('legacy')", "User list before uncertain create");
  await click("Create user"); await waitFor("document.querySelector('#new-currency')?.textContent.includes('USD')", "default after reopen");
  await setInput("#new-username", "uncertain"); await setInput("#new-nickname", "Uncertain");
  await evaluate("document.querySelector('#create-user-form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))", "uncertain create reauth");
  await setInput("[data-modal-layer=system] input[type=password]", "test-password"); await click("Verify and continue");
  await waitFor("document.body.innerText.includes('A user with this username now exists')", "uncertain create recovery");
  assert.equal(calls.filter((call) => call.method === "POST" && call.path === "/api/admin/user" && call.body?.username === "uncertain").length, 1, "no automatic duplicate create");
  assert.equal(calls.find((call) => call.path === "/api/admin/user" && call.body?.username === "uncertain")?.body.currency_code, "USD");
  await click("Open user for password reset"); await waitFor("location.pathname.endsWith('/user/22')", "recovered user detail");
  console.log(JSON.stringify({ passed: true, default_currency_retry: true, usd_and_cny: true, explicit_selection: true, created_password_once: true, historical_reset: true, admin_controls_hidden: true, uncertain_create_recovered: true, uncertain_reset_recovered: true }));
} catch (error) { console.error(error); console.error("Recent API calls:", JSON.stringify(calls.slice(-15))); if (chromeError) console.error(chromeError.slice(-1500)); process.exitCode = 1; }
finally { cdp?.close(); chrome.kill("SIGTERM"); await new Promise((resolve) => server.close(resolve)); rmSync(temporary, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); }
