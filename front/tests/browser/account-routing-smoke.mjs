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
const temporary = mkdtempSync(join(tmpdir(), "cyder-account-smoke-"));
const mime = new Map([[".html", "text/html"], [".js", "text/javascript"], [".css", "text/css"], [".svg", "image/svg+xml"], [".woff2", "font/woff2"]]);
const apiCalls = [];
const loginAttempts = [];
let recoveryMode = false;
const subjects = {
  admin: { user_id: 1, username: "admin", nickname: "Operator", role: "admin", is_enabled: true },
  alice: { user_id: 2, username: "alice", nickname: "Alice", role: "user", is_enabled: true },
};

function json(response, status, data, headers = {}) {
  response.writeHead(status, { "content-type": "application/json", "cache-control": "no-store", ...headers });
  response.end(JSON.stringify(status < 400 ? { code: 0, data } : { code: 1402, msg: "session unavailable" }));
}

const server = createServer(async (request, response) => {
  const url = new URL(request.url ?? "/", "http://127.0.0.1");
  const pathname = url.pathname;
  if (pathname.startsWith("/api/")) {
    apiCalls.push({ method: request.method, path: pathname });
    if (pathname === "/api/auth/bootstrap/status") return json(response, 200, { initialized: true });
    if (pathname === "/api/auth/login/password") {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const body = JSON.parse(Buffer.concat(chunks).toString());
      loginAttempts.push({ username: body.username, passwordLength: body.password?.length });
      const subject = subjects[body.username];
      if (!subject || body.password !== "test-password") return json(response, 401, null);
      if (recoveryMode && body.username === "admin") {
        return json(response, 200, { state: "totp_required", login_challenge: "recovery-login", expires_in: 300 });
      }
      return json(response, 200, { state: "authenticated", access_token: `access-${subject.username}`, subject }, {
        "set-cookie": `cyder_test=${subject.username}; Path=/api/auth; HttpOnly; SameSite=Strict`,
      });
    }
    if (pathname === "/api/auth/access") {
      const username = /cyder_test=(admin|alice)/.exec(request.headers.cookie ?? "")?.[1];
      if (!username) return json(response, 401, null);
      return json(response, 200, { access_token: `access-${username}-fresh`, subject: subjects[username] });
    }
    if (pathname === "/api/auth/logout") {
      const username = /cyder_test=(admin|alice)/.exec(request.headers.cookie ?? "")?.[1];
      if (request.headers.authorization !== `Bearer access-${username}-fresh`) return json(response, 401, null);
      return json(response, 200, { logged_out: true }, { "set-cookie": "cyder_test=; Path=/api/auth; Max-Age=0; HttpOnly; SameSite=Strict" });
    }
    if (pathname === "/api/auth/recovery/start") {
      return json(response, 200, { setup_challenge: "recovery-setup", manual_secret: "JBSWY3DPEHPK3PXP", otpauth_uri: "otpauth://totp/Cyder:admin", expires_in: 300 });
    }
    if (pathname === "/api/auth/recovery/confirm") {
      return json(response, 200, { access_token: "access-admin", subject: subjects.admin, totp_state: "enabled", recovery_codes: ["NEW-RECOVERY-CODE"] }, {
        "set-cookie": "cyder_test=admin; Path=/api/auth; HttpOnly; SameSite=Strict",
      });
    }
    if (pathname === "/api/auth/reauth") {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const body = JSON.parse(Buffer.concat(chunks).toString());
      const username = /Bearer access-(admin|alice)/.exec(request.headers.authorization ?? "")?.[1];
      apiCalls.at(-1).scope = body.scope;
      if (username !== "alice" || body.scope !== "change_password" || body.method !== "password" || body.password !== "test-password") return json(response, 403, null);
      return json(response, 200, { approval_ticket: "self-alice-change-password", expires_in: 300 });
    }
    if (pathname === "/api/me/password") {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const body = JSON.parse(Buffer.concat(chunks).toString());
      const username = /Bearer access-(admin|alice)/.exec(request.headers.authorization ?? "")?.[1];
      apiCalls.at(-1).hasApproval = Object.hasOwn(body, "approval_ticket");
      if (!username || body.approval_ticket !== "self-alice-change-password") return json(response, 401, null);
      return json(response, 200, { access_token: `access-${username}-changed`, subject: subjects[username] });
    }
    if (pathname === "/api/auth/totp/status") {
      const username = /Bearer access-(admin|alice)/.exec(request.headers.authorization ?? "")?.[1];
      return json(response, 200, { enabled: username === "admin" });
    }
    if (pathname === "/api/me/overview") return json(response, 200, {
      balance_picos: "0", currency: "USD", rate_limit_rpm: null, max_concurrent_requests: null,
      key_count: 0, max_keys_per_user: 5, visible_provider_count: 0, visible_model_count: 0,
      key_status: { total:0, active:0, expiring:0, next_expires_at:null }, credit_plan:null,
      browser_origin: null,
    });
    if (pathname === "/api/me/statistics/home") {
      const totals = { request_count: 0, success_count: 0, error_count: 0, cancelled_count: 0,
        input_tokens_known: "0", input_tokens_unknown_samples: 0, output_tokens_known: "0",
        output_tokens_unknown_samples: 0, wallet_currency: "USD", wallet_debit_known: "0",
        wallet_debit_state: "NO_REQUESTS", wallet_debit_unknown_count: 0, wallet_debit_complete: true };
      return json(response, 200, { timezone: "UTC", snapshot_ms: Date.now(), today_start_ms: 0,
        today_end_ms: Date.now(), granularity: "FIVE_MINUTE", query_complete:true,
        previous:totals, previous_range:{start_ms:0,end_ms:1}, comparison_adjusted:false,
        performance:{average_ttft_ms:null,average_duration_ms:null,output_tokens_per_second:null,ttft_samples:0,duration_samples:0,output_rate_samples:0},
        projection: { mode: "READY", last_success_at: null, data_updated_at: null },
        today: totals, lifetime: totals, trend: [] });
    }
    if (pathname === "/api/me/models") return json(response, 200, {
      items: [
        { provider_id: 1, provider_key: "example", provider_name: "Example", model_id: 11, model_name: "Free model", direct_name: "example/free", direct_names: ["example/free"], logical_names: [], billing: "FREE", scenes: [{ scene: "CONVERSATION", status: "FREE" }] },
        { provider_id: 1, provider_key: "example", provider_name: "Example", model_id: 12, model_name: "Paid model", direct_name: "example/paid", direct_names: ["example/paid"], logical_names: [], billing: "PAID", scenes: [{ scene: "CONVERSATION", status: "METERED" }, { scene: "IMAGE_GENERATION", status: "METERED" }] },
      ], total: 2, limit: 20, offset: 0, providers: [{ id: 1, key: "example", name: "Example" }], access_state_id: "synthetic-account-access-1",
    });
    if (pathname === "/api/me/models/12/prices") {
      const item = (selector, flatAmount, spec = null) => ({ selector, charge_trigger: selector.kind === "REQUEST_COUNT" ? "UPSTREAM_SUCCESS" : null, unit: selector.kind === "USAGE" && selector.key.measure === "TOKEN" ? "MILLION_TOKENS" : "ITEM", flat_amount_picos: flatAmount, spec_dimensions: spec, spec_rows: spec ? [{ spec: { width: 1024, height: 1024, resolution_tier: null, quality: { namespace: "example", value: "HD" } }, amount_picos: "500000000000" }] : [], unmatched_spec_default_amount_picos: null });
      const quoted = { currency: "USD", rate_card_version_id: 1, rate_card_effective_from: 0, schedule_version_id: null, selected_profile: "STANDARD", adjustment_factor_ppm: null, valid_until: null };
      return json(response, 200, { model_id: 12, quoted_at: Date.now(), access_state_id: "synthetic-account-access-1", scenes: [
        { ...quoted, scene: "CONVERSATION", status: "METERED", tier_basis: null, bands: [{ min_basis_quantity: "0", items: [item({ kind: "REQUEST_COUNT" }, "100000000000"), item({ kind: "USAGE", key: { scope: "COMPONENT", purpose: "STANDARD", cache: "UNCACHED", modality: "TEXT", direction: "INPUT", measure: "TOKEN" } }, "200000000000")] }] },
        { ...quoted, scene: "IMAGE_GENERATION", status: "METERED", tier_basis: null, bands: [{ min_basis_quantity: "0", items: [item({ kind: "USAGE", key: { scope: "COMPONENT", purpose: "FINAL_IMAGE", cache: "NOT_APPLICABLE", modality: "IMAGE", direction: "OUTPUT", measure: "IMAGE" } }, null, { pixel_size: true, resolution_tier: false, quality: true })] }] },
      ] });
    }
    if (pathname.startsWith("/api/admin/") && (pathname.endsWith("/list") || pathname === "/api/admin/provider/channel-definitions")) return json(response, 200, []);
    if (["/api/admin/user", "/api/admin/user-groups"].includes(pathname)) return json(response, 200, { items: [], total: 0, limit: 25, offset: 0 });
    if (pathname === "/api/admin/user-groups/default") return json(response, 200, { revision: 0, group_id: null });
    if (pathname.startsWith("/api/admin/")) return json(response, 200, {});
    return json(response, 404, null);
  }
  if (pathname === "/app" || pathname === "/app/" || pathname.startsWith("/app/")) {
    const relative = pathname.replace(/^\/app\/?/, "");
    if (relative.startsWith("assets/")) {
      const file = join(dist, normalize(relative));
      try {
        if (statSync(file).isFile()) {
          response.writeHead(200, { "content-type": mime.get(extname(file)) ?? "application/octet-stream" });
          return response.end(readFileSync(file));
        }
      } catch { /* Missing asset. */ }
      response.writeHead(404);
      return response.end();
    }
    response.writeHead(200, { "content-type": "text/html" });
    return response.end(readFileSync(join(dist, "index.html")));
  }
  response.writeHead(404);
  response.end();
});

class Cdp {
  constructor(url) {
    this.socket = new WebSocket(url);
    this.sequence = 0;
    this.pending = new Map();
    this.ready = new Promise((resolve, reject) => { this.socket.onopen = resolve; this.socket.onerror = reject; });
    this.socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      if (message.error) pending.reject(new Error(message.error.message));
      else pending.resolve(message.result);
    };
  }
  async send(method, params = {}) {
    await this.ready;
    const id = ++this.sequence;
    const response = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
    this.socket.send(JSON.stringify({ id, method, params }));
    return response;
  }
  close() { this.socket.close(); }
}

const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function pollDebug(port, path, init) {
  for (let attempt = 0; attempt < 100; attempt += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}${path}`, init);
      if (response.ok) return response.json();
    } catch { /* Chrome is starting. */ }
    await delay(100);
  }
  throw new Error("Chrome did not start");
}

await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const appPort = server.address().port;
const probe = createServer();
await new Promise((resolve) => probe.listen(0, "127.0.0.1", resolve));
const debugPort = probe.address().port;
await new Promise((resolve) => probe.close(resolve));
const chrome = spawn(process.env.CHROME_BIN || "/usr/bin/google-chrome", [
  "--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run",
  `--remote-debugging-port=${debugPort}`, `--user-data-dir=${join(temporary, "chrome")}`,
  "--lang=en-US", "about:blank",
], { stdio: ["ignore", "ignore", "pipe"] });
let chromeError = "";
chrome.stderr.on("data", (chunk) => { chromeError += chunk.toString(); });
let cdp;
try {
  await pollDebug(debugPort, "/json/version");
  const target = await pollDebug(debugPort, `/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/app/login`)}`, { method: "PUT" });
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await cdp.send("Page.enable");
  await cdp.send("Runtime.enable");
  const evaluate = async (expression) => {
    const result = await cdp.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
    return result.result.value;
  };
  const waitFor = async (expression, label) => {
    for (let attempt = 0; attempt < 120; attempt += 1) {
      try { if (await evaluate(expression)) return; } catch { /* Navigation may briefly have no document body. */ }
      await delay(100);
    }
    throw new Error(`Timeout: ${label}; URL: ${await evaluate("location.href")}; body: ${await evaluate("document.body?.innerText.slice(0, 700)")}; sheet: ${await evaluate("document.querySelector('[data-slot=sheet-content]')?.outerHTML.slice(0, 700)")}; toggle: ${await evaluate("document.querySelector('button[aria-label=\"Toggle Sidebar\"]')?.outerHTML.slice(0, 300)")}`);
  };
  const navigate = async (path) => cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}${path}` });
  const selectTab = async (index) => {
    await waitFor(`Boolean(document.querySelectorAll('[role=tab]')[${index}])`, `navigation tab ${index} rendered`);
    await evaluate(`document.querySelectorAll('[role=tab]')[${index}].dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: 0 }))`);
  };
  const login = async (username) => {
    await waitFor("Boolean(document.querySelector('input[autocomplete=username]'))", "login form");
    assert.equal(await evaluate(`(() => {
      const name = document.querySelector('input[autocomplete=username]');
      const password = document.querySelector('input[autocomplete=current-password]');
      name.value = ${JSON.stringify(username)};
      name.dispatchEvent(new Event('input', { bubbles: true }));
      password.value = 'test-password';
      password.dispatchEvent(new Event('input', { bubbles: true }));
      return true;
    })()`), true);
    await delay(50);
    await evaluate("document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
    await waitFor("location.pathname === '/app/account' && Boolean(document.querySelector('[data-self-home]'))", `${username} account landing`);
  };

  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await navigate("/app/login");
  await login("alice");
  assert.equal(await evaluate("Boolean(document.querySelector('[data-self-home]'))"), true);
  assert.equal(apiCalls.some((call) => call.path.startsWith("/api/admin/")), false, "personal page must not call management APIs");
  await navigate("/app/account/models");
  await waitFor("document.querySelectorAll('[data-self-models] article').length === 2", "personal model cards");
  assert.equal(await evaluate("[...document.querySelectorAll('[data-self-models] article')][0].textContent.includes('Price details')"), true, "free model retains the main-call and independent tool price explanation");
  assert.equal(await evaluate("[...document.querySelectorAll('[data-self-models] article')][1].textContent.includes('Price details')"), true, "paid model keeps price entry");
  await evaluate("[...document.querySelectorAll('[data-self-models] article')][1].querySelector('button[aria-expanded]').click()");
  await waitFor("document.querySelectorAll('[data-self-price-matrix]').length === 2", "readable self price matrices");
  const priceText = await evaluate("document.querySelector('[data-slot=popover-content]').innerText");
  assert.ok(priceText.includes("Uncached input text tokens") && priceText.includes("Final output images") && priceText.includes("1024×1024") && priceText.includes("USD 0.2") && !priceText.includes("measure:") && !priceText.includes("kind:"), `prices use labels and exact amounts: ${priceText}`);
  await navigate("/app/account/profile");
  await waitFor("location.pathname === '/app/account/profile' && document.body.innerText.includes('Alice')", "ordinary profile");
  await evaluate("[...document.querySelectorAll('button')].find((node) => node.textContent.trim() === 'Change password').click()");
  await waitFor("document.querySelectorAll('[role=dialog] input[type=password]').length === 3", "ordinary self-password dialog");
  await evaluate(`(() => {
    const inputs = [...document.querySelectorAll('[role=dialog] input[type=password]')];
    for (const [index, value] of ['test-password', 'new-password-123456', 'new-password-123456'].entries()) {
      inputs[index].value = value;
      inputs[index].dispatchEvent(new Event('input', { bubbles: true }));
    }
  })()`);
  await delay(50);
  await evaluate("[...document.querySelectorAll('[role=dialog] button')].find((node) => node.textContent.trim() === 'Change password').click()");
  for (let attempt = 0; attempt < 100 && !apiCalls.some((call) => call.path === "/api/me/password"); attempt += 1) await delay(100);
  assert.equal(apiCalls.find((call) => call.path === "/api/auth/reauth")?.scope, "change_password", "ordinary password change uses its own personal scope");
  assert.equal(apiCalls.find((call) => call.path === "/api/me/password")?.hasApproval, true, "ordinary password change includes its own verified personal ticket");
  await waitFor("!document.querySelector('[role=dialog]')", "self-password dialog closes");
  await navigate("/app/admin/dashboard");
  await waitFor("location.pathname === '/app/forbidden' && document.body.innerText.includes('403')", "ordinary management denial");
  assert.equal(apiCalls.some((call) => call.path.startsWith("/api/admin/")), false, "ordinary deep link must not call management APIs");

  await navigate("/app/account");
  await waitFor("location.pathname === '/app/account' && Boolean(document.querySelector('button[aria-label=\"Account menu\"]'))", "ordinary account menu");
  await evaluate("document.querySelector('button[aria-label=\"Account menu\"]').click()");
  await waitFor("[...document.querySelectorAll('[role=menuitem]')].some((node) => node.textContent.includes('Log out this session'))", "ordinary logout");
  await evaluate("[...document.querySelectorAll('[role=menuitem]')].find((node) => node.textContent.includes('Log out this session')).click()");
  await waitFor("Boolean(document.querySelector('input[autocomplete=username]'))", "admin login form");
  await login("admin");
  await navigate("/app/account/profile");
  await waitFor("location.pathname === '/app/account/profile' && document.body.innerText.includes('Operator')", "admin profile");
  await evaluate("[...document.querySelectorAll('button')].find((node) => node.textContent.trim() === 'Change password').click()");
  await waitFor("Boolean(document.querySelector('[role=dialog] [aria-label=\"Current authenticator code\"]'))", "admin password requires TOTP");
  assert.equal(await evaluate("[...document.querySelectorAll('[role=dialog] button')].find((node) => node.textContent.trim() === 'Change password')?.disabled"), true);
  await evaluate("[...document.querySelectorAll('[role=dialog] button')].find((node) => node.textContent.trim() === 'Cancel').click()");
  await waitFor("!document.querySelector('[role=dialog]')", "admin password dialog closes");
  await waitFor("Boolean(document.querySelector('button[aria-label=\"Account menu\"]'))", "account menu");
  await evaluate("document.querySelector('button[aria-label=\"Account menu\"]').click()");
  await waitFor("[...document.querySelectorAll('[role=menuitem]')].some((node) => node.textContent.includes('Administration'))", "admin entry");
  await evaluate("[...document.querySelectorAll('[role=menuitem]')].find((node) => node.textContent.includes('Administration')).click()");
  await waitFor("location.pathname === '/app/admin/dashboard'", "administration entry");
  await navigate("/app/admin/provider");
  await waitFor("location.pathname === '/app/admin/provider' && Boolean(document.querySelector('button[aria-label=\"Account menu\"]'))", "admin deep-link restore");
  await waitFor("document.querySelectorAll('[role=tab]').length === 3", "channel tabs");
  await selectTab(1);
  await waitFor("location.pathname === '/app/admin/model'", "channel model tab");
  await selectTab(2);
  await waitFor("location.pathname === '/app/admin/logical-model'", "channel logical model tab");
  await navigate("/app/admin/user");
  await waitFor("location.pathname === '/app/admin/user' && document.querySelectorAll('[role=tab]').length === 2", "user management tabs");
  await selectTab(1);
  await waitFor("location.pathname === '/app/admin/user-groups' && document.querySelectorAll('[role=tab]')[1]?.getAttribute('data-state') === 'active'", "user groups tab");
  await selectTab(0);
  await waitFor("location.pathname === '/app/admin/user' && document.querySelectorAll('[role=tab]')[0]?.getAttribute('data-state') === 'active'", "users tab");

  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  await navigate("/app/account");
  await waitFor("location.pathname === '/app/account' && Boolean(document.querySelector('button[aria-label=\"Account menu\"]'))", "mobile account menu");
  assert.equal(await evaluate("document.documentElement.scrollWidth <= innerWidth + 1"), true, "mobile account page must not overflow horizontally");
  await navigate("/app/admin/dashboard");
  await waitFor("location.pathname === '/app/admin/dashboard' && Boolean(document.querySelector('button[aria-label=\"Toggle Sidebar\"]:not([data-slot=tooltip-trigger])'))", "mobile admin navigation");
  await evaluate("document.querySelector('button[aria-label=\"Toggle Sidebar\"]:not([data-slot=tooltip-trigger])').click()");
  await waitFor("Boolean(document.querySelector('[role=dialog] a[href*=\"/app/admin/provider\"]'))", "mobile admin menu opens");
  await navigate("/app/account");
  await waitFor("Boolean(document.querySelector('button[aria-label=\"Account menu\"]'))", "admin logout menu");
  await evaluate("document.querySelector('button[aria-label=\"Account menu\"]').click()");
  await waitFor("[...document.querySelectorAll('[role=menuitem]')].some((node) => node.textContent.includes('Log out this session'))", "admin logout item");
  await evaluate("[...document.querySelectorAll('[role=menuitem]')].find((node) => node.textContent.includes('Log out this session')).click()");
  await waitFor("location.pathname === '/app/login'", "admin signed out with renewed Access");

  recoveryMode = true;
  await evaluate(`(() => {
    const name = document.querySelector('input[autocomplete=username]');
    const password = document.querySelector('input[autocomplete=current-password]');
    name.value = 'admin'; name.dispatchEvent(new Event('input', { bubbles: true }));
    password.value = 'test-password'; password.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await delay(50);
  await evaluate("document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("document.body.innerText.includes('I cannot use my authenticator')", "TOTP recovery entry");
  await evaluate("[...document.querySelectorAll('button')].find((node) => node.textContent.includes('I cannot use my authenticator')).click()");
  await waitFor("Boolean(document.querySelector('input[type=password]'))", "recovery credentials");
  await evaluate(`(() => {
    const password = document.querySelector('input[type=password]');
    const code = [...document.querySelectorAll('input')].find((node) => node !== password);
    password.value = 'test-password'; password.dispatchEvent(new Event('input', { bubbles: true }));
    code.value = 'OLD-RECOVERY-CODE'; code.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await delay(50);
  await evaluate("document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("document.body.innerText.includes('JBSWY3DPEHPK3PXP')", "new authenticator setup");
  await evaluate(`(() => {
    const code = document.querySelector('input[name=totp]');
    code.focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(code, '123456');
    code.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: '123456' }));
    code.dispatchEvent(new Event('change', { bubbles: true }));
  })()`);
  await delay(50);
  await evaluate("document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("document.body.innerText.includes('NEW-RECOVERY-CODE')", "replacement recovery code visible");
  assert.equal(await evaluate("location.pathname"), "/app/login", "recovery codes must remain visible before acknowledgement");
  assert.equal(await evaluate("document.querySelector('form button[type=submit]')?.disabled"), true);
  await evaluate("document.querySelector('[role=checkbox]').click()");
  await evaluate("document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("location.pathname === '/app/account'", "recovery acknowledgement enters account");
  console.log("account routing browser smoke passed: user/account/forbidden, renewed logout, recovery codes acknowledgement, admin entry/deep link, mobile account/admin");
} catch (error) {
  throw new Error(`${error.message}\nlogin attempts: ${JSON.stringify(loginAttempts)}\n${chromeError.slice(-1500)}`);
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  await new Promise((resolve) => server.close(resolve));
  rmSync(temporary, { recursive: true, force: true });
}
