#!/usr/bin/env node

// Production router, disposable migrated SQLite, built UI, and two real Chrome accounts.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdtempSync, mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../../../", import.meta.url)));
const binary = join(root, "target/debug/cyder-api");
const dist = join(root, "front/dist");
assert.ok(existsSync(binary), "build cyder-api before the console browser smoke");
assert.ok(existsSync(join(dist, "index.html")), "build front before the console browser smoke");
const temporary = mkdtempSync(join(tmpdir(), "cyder-console-phase2-"));
const dataDir = join(temporary, "data");
const configDir = join(dataDir, "config");
const dbDir = join(dataDir, "db");
for (const path of [dataDir, configDir, dbDir]) mkdirSync(path, { recursive: true, mode: 0o700 });
symlinkSync(dist, join(temporary, "public"));
const dbPath = join(dbDir, "console.sqlite");
const source = spawnSync("cargo", ["test", "--locked", "-p", "cyder-api", "--test", "user_login_browser_fixture", "write_step17_browser_source", "--", "--ignored", "--exact", "--test-threads=1"], {
  cwd: root, env: { ...process.env, CYDER_USER_LOGIN_BROWSER_SOURCE_PATH: dbPath }, encoding: "utf8", timeout: 120_000,
});
assert.equal(source.status, 0, `disposable source generation failed: ${source.stdout?.slice(-300)} ${source.stderr?.slice(-300)}`);
// The frozen migration fixture intentionally carries a pre-runtime provider
// recipe. Add a current, valid version for this browser execution without
// altering its retained provider version or request evidence.
const recipe = spawnSync("python3", ["-c", String.raw`import json,sqlite3,sys
c=sqlite3.connect(sys.argv[1]); p=c.execute('SELECT current_version_id FROM provider WHERE id=1').fetchone(); assert p
v=c.execute('SELECT provider_id,version_no,name,credential_selection_mode,channel_type FROM provider_version WHERE id=?',p).fetchone(); assert v
config=json.dumps({'base_url_override':None,'use_proxy':False,'generation_api_policy':{'default_api':'chat_completions','disabled_apis':[]}})
c.execute('INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(?,?,?,?,?,?,?,?,?,?)',(9001,v[0],v[1]+1,v[2],1,v[3],1790000000000,v[4],2,config))
c.execute('UPDATE provider SET current_version_id=9001,revision=revision+1,updated_at=1790000000000 WHERE id=1')
for profile_id,model_id,version_no in c.execute('SELECT p.id,p.model_id,v.version_no FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id').fetchall():
    new_id=90000+profile_id
    c.execute('INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(?,?,?,?,?,?,?)',(new_id,profile_id,model_id,version_no+1,'COST_ONLY',None,1790000000000))
    c.execute('UPDATE model_billing_profile SET current_version_id=?,revision=revision+1,updated_at=1790000000000 WHERE id=?',(new_id,profile_id))
c.commit(); c.close()`, dbPath], { encoding: "utf8", timeout: 10_000 });
assert.equal(recipe.status, 0, `disposable active recipe failed: ${recipe.stderr?.slice(-300)}`);
const listener = createServer();
await new Promise((resolve) => listener.listen(0, "127.0.0.1", resolve));
const port = listener.address().port;
await new Promise((resolve) => listener.close(resolve));
const base = `http://127.0.0.1:${port}`;
const adminPassword = "browser migration admin password";
const redisUrl = process.argv.find((value) => value.startsWith("--redis-url="))?.slice("--redis-url=".length) ?? null;
const redisConfig = redisUrl ? `redis:\n  url: ${JSON.stringify(redisUrl)}\ncache:\n  catalog:\n    backend: redis\n    redis:\n      key_prefix: 'console-${randomBytes(8).toString("hex")}:'\n` : "";
const configPath = join(configDir, "config.yaml");
writeFileSync(configPath, `host: 127.0.0.1\nport: ${port}\njwt_secret: '${randomBytes(48).toString("base64")}'\ndb_url: '${dbPath}'\nwallet:\n  default_currency: USD\nmanager_auth:\n  browser_origin: '${base}'\nsecret_encryption:\n  encryption_key: '${randomBytes(32).toString("hex")}'\n${redisConfig}`, { mode: 0o600 });
const childEnv = { ...process.env, CYDER_DATA_DIR: dataDir, CYDER_CONFIG_PATH: configPath, CYDER_MANAGER_AUTH_BROWSER_ORIGIN: base };
for (const key of ["CYDER_HOST", "CYDER_PORT", "CYDER_BASE_PATH"]) delete childEnv[key];
const server = spawn(binary, ["serve"], { cwd: temporary, env: childEnv, stdio: ["ignore", "pipe", "pipe"] });
let serverLog = "";
for (const stream of [server.stdout, server.stderr]) stream.on("data", (chunk) => { serverLog += chunk.toString(); });
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function ready() {
  for (let n = 0; n < 600; n += 1) {
    if (server.exitCode !== null) throw new Error(`server exited: ${server.exitCode}`);
    try { if ((await fetch(`${base}/api/ready`)).status === 200) return; } catch { /* Starting. */ }
    await delay(100);
  }
  throw new Error("server did not become ready");
}
async function api(method, path, body, access) {
  const response = await fetch(`${base}${path}`, { method, headers: {
    Origin: base, "Sec-Fetch-Site": "same-origin", "X-Cyder-Auth": "1",
    ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    ...(access ? { Authorization: `Bearer ${access}` } : {}),
  }, body: body === undefined ? undefined : JSON.stringify(body) });
  const payload = (response.headers.get("content-type") ?? "").includes("json") ? await response.json() : null;
  return { status: response.status, data: payload?.data, code: payload?.code, message: payload?.msg };
}
function expectOk(value, label) { assert.equal(value.status, 200, `${label}: HTTP ${value.status} code ${value.code} ${value.message ?? ""}`); return value.data; }
class Cdp {
  constructor(url) {
    this.socket = new WebSocket(url); this.id = 0; this.pending = new Map(); this.requests = []; this.errors = [];
    this.ready = new Promise((resolve, reject) => { this.socket.onopen = resolve; this.socket.onerror = reject; });
    this.socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) {
        if (message.method === "Network.requestWillBeSent") this.requests.push(message.params.request.url);
        if (message.method === "Runtime.exceptionThrown") this.errors.push(message.params.exceptionDetails.text);
        return;
      }
      const pending = this.pending.get(message.id); if (!pending) return;
      this.pending.delete(message.id);
      message.error ? pending.reject(new Error(message.error.message)) : pending.resolve(message.result);
    };
  }
  async send(method, params = {}) { await this.ready; const id = ++this.id; const result = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject })); this.socket.send(JSON.stringify({ id, method, params })); return result; }
  async eval(expression) { const result = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text); return result.result.value; }
  close() { this.socket.close(); }
}
let chrome;
let tab;
try {
  await ready();
  const admin = expectOk(await api("POST", "/api/auth/login/password", { username: "admin", password: adminPassword }), "admin login");
  const adminAccess = admin.access_token;
  const group = expectOk(await api("POST", "/api/admin/user-groups", { name: "Browser access", description: null, default_action: "ALLOW", is_enabled: true, rules: [] }, adminAccess), "create group");
  const policy = expectOk(await api("GET", "/api/admin/user-groups/default", undefined, adminAccess), "default state");
  expectOk(await api("PUT", "/api/admin/user-groups/default", { expected_access_revision: policy.access_revision, group_id: group.state.id }, adminAccess), "set default");
  async function createUser(username) {
    const approval = expectOk(await api("POST", "/api/auth/reauth", { scope: "user_create", method: "password", password: adminPassword }, adminAccess), "admin approval");
    return expectOk(await api("POST", "/api/admin/user", { username, nickname: username, currency_code: "USD", opening_balance_micros: 1_000_000, approval_ticket: approval.approval_ticket }, adminAccess), "create user");
  }
  const alice = await createUser("consolealice");
  const aliceMembership = expectOk(await api("GET", `/api/admin/user/${alice.user.id}/groups`, undefined, adminAccess), "Alice membership");
  assert.deepEqual(aliceMembership.group_ids, [group.state.id], "new User joins the current default group");
  const nextPolicy = expectOk(await api("GET", "/api/admin/user-groups/default", undefined, adminAccess), "default state after create");
  expectOk(await api("PUT", "/api/admin/user-groups/default", { expected_access_revision: nextPolicy.access_revision, group_id: null }, adminAccess), "clear default");
  const bob = await createUser("consolebob");
  const bobMembership = expectOk(await api("GET", `/api/admin/user/${bob.user.id}/groups`, undefined, adminAccess), "Bob membership");
  assert.deepEqual(bobMembership.group_ids, [], "clearing the default affects only future Users");
  const owner = spawnSync("python3", ["-c", "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); print(c.execute('SELECT user_id FROM request_record WHERE record_id=3001').fetchone()[0])", dbPath], { encoding: "utf8", timeout: 10_000 });
  assert.equal(owner.status, 0, "retained record owner query");
  const historicalId = Number(owner.stdout.trim());
  const historicalUser = expectOk(await api("GET", `/api/admin/user/${historicalId}`, undefined, adminAccess), "historical User");
  assert.equal(historicalUser.role, "user");
  if (!historicalUser.is_enabled) {
    expectOk(await api("PUT", `/api/admin/user/${historicalId}`, {
      expected_revision: historicalUser.revision, nickname: historicalUser.nickname, is_enabled: true,
      rate_limit_rpm: historicalUser.rate_limit_rpm, max_concurrent_requests: historicalUser.max_concurrent_requests,
    }, adminAccess), "enable retained User for the isolated browser fixture");
  }
  const resetApproval = expectOk(await api("POST", "/api/auth/reauth", { scope: "user_password_reset", method: "password", password: adminPassword }, adminAccess), "password reset approval");
  const historicalReset = expectOk(await api("POST", `/api/admin/user/${historicalId}/password/reset`, { expected_credential_revision: historicalUser.credential_revision, approval_ticket: resetApproval.approval_ticket }, adminAccess), "historical User password");
  const initialKeyPolicy = expectOk(await api("GET", "/api/admin/user-key-policy", undefined, adminAccess), "Key policy");
  expectOk(await api("PUT", "/api/admin/user-key-policy", { expected_revision: initialKeyPolicy.revision, max_keys_per_user: 2 }, adminAccess), "set browser Key limit");
  const aliceLogin = expectOk(await api("POST", "/api/auth/login/password", { username: "consolealice", password: alice.password }), "Alice login");
  const bobLogin = expectOk(await api("POST", "/api/auth/login/password", { username: "consolebob", password: bob.password }), "Bob login");
  const historicalLogin = expectOk(await api("POST", "/api/auth/login/password", { username: historicalUser.username, password: historicalReset.password }), "historical login");
  assert.equal((await api("GET", "/api/admin/user-groups", undefined, aliceLogin.access_token)).status, 403);
  const aliceModels = expectOk(await api("GET", "/api/me/models", undefined, aliceLogin.access_token), "Alice catalog");
  const bobModels = expectOk(await api("GET", "/api/me/models", undefined, bobLogin.access_token), "Bob no-group catalog");
  assert.equal(bobModels.total, 0);
  const retained = expectOk(await api("GET", "/api/me/request-records", undefined, historicalLogin.access_token), "retained self records");
  assert.ok(retained.total > 0, "a revoked historical Key remains readable to its User");
  assert.equal((await api("GET", `/api/me/request-records/${retained.items[0].request_id}`, undefined, aliceLogin.access_token)).status, 404, "other User UUID is hidden");

  const debug = createServer(); await new Promise((resolve) => debug.listen(0, "127.0.0.1", resolve)); const debugPort = debug.address().port; await new Promise((resolve) => debug.close(resolve));
  chrome = spawn(process.env.CHROME_BIN || "/usr/bin/google-chrome", ["--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run", "--no-default-browser-check", `--remote-debugging-port=${debugPort}`, `--user-data-dir=${join(temporary, "chrome")}`, "--lang=en-US", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  async function debugJson(path, init) { for (let n = 0; n < 100; n += 1) { try { const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init); if (response.ok) return response.json(); } catch { /* Starting. */ } await delay(100); } throw new Error("Chrome did not start"); }
  await debugJson("/json/version");
  const target = await debugJson(`/json/new?${encodeURIComponent("about:blank")}`, { method: "PUT" });
  tab = new Cdp(target.webSocketDebuggerUrl);
  await tab.send("Page.enable"); await tab.send("Runtime.enable"); await tab.send("Network.enable");
  await tab.send("Page.navigate", { url: `${base}/app/login` });
  await tab.send("Page.bringToFront");
  const waitFor = async (expression, label) => { for (let n = 0; n < 160; n += 1) { try { if (await tab.eval(expression)) return; } catch { /* Navigation. */ } await delay(100); } throw new Error(`timeout ${label}: url=${await tab.eval("location.href")} body=${await tab.eval("document.body?.innerText.slice(0, 400)")} requests=${JSON.stringify(tab.requests.slice(-5))} exceptions=${JSON.stringify(tab.errors.slice(-3))}`); };
  const navigate = async (path) => { await tab.send("Page.navigate", { url: `${base}${path}` }); };
  const fill = async (selector, value) => {
    assert.equal(await tab.eval(`(() => { const input = document.querySelector(${JSON.stringify(selector)}); if (!input) return false; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`), true, `field ${selector}`);
  };
  async function login(username, password) {
    await waitFor("Boolean(document.querySelector('input[autocomplete=username]'))", "login form");
    await fill("input[autocomplete=username]", username); await fill("input[autocomplete=current-password]", password);
    await tab.eval("document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
    await waitFor("location.pathname === '/app/account'", `${username} account`);
  }
  await login("admin", adminPassword);
  await navigate("/app/admin/user-groups");
  await waitFor("document.body.innerText.includes('Browser access')", "group management screen");
  await navigate("/app/account");
  await waitFor("Boolean(document.querySelector('[data-self-home]'))", "admin account home");
  await tab.eval("document.querySelector('button[aria-label=\"Account menu\"]').click()");
  await waitFor("Boolean(document.querySelector('[role=menuitem]'))", "identity menu");
  await tab.eval("[...document.querySelectorAll('[role=menuitem]')].find((node) => node.textContent.includes('Log out this session')).click()");
  await waitFor("location.pathname === '/app/login'", "admin logout");
  await login("consolealice", alice.password);
  const userRequestStart = tab.requests.length;
  await waitFor("Boolean(document.querySelector('[data-self-overview]'))", "Alice home overview");
  for (const route of ["records", "models", "keys"]) {
    await navigate(`/app/account/${route}`);
    await waitFor(`Boolean(document.querySelector('[data-self-${route}]'))`, `Alice ${route} page`);
  }
  await waitFor("document.body.innerText.includes('Keys in use')", "Key count");
  await tab.eval("[...document.querySelectorAll('button')].find((node) => node.textContent.trim() === 'Create Key').click()");
  await waitFor("Boolean(document.querySelector('#self-key-name'))", "self Key create form");
  await fill("#self-key-name", "browser-first");
  await tab.eval("document.querySelector('#self-key-create').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("document.body.innerText.includes('Save this Key now') && Boolean(document.querySelector('[role=dialog] textarea'))", "one-time Key secret");
  const secretInspection = await tab.eval("[...document.querySelectorAll('[role=dialog]')].map((dialog) => ({ title: dialog.querySelector('[data-slot=dialog-title]')?.textContent ?? '', lengths: [...dialog.querySelectorAll('textarea')].map((node) => node.value.length) }))");
  assert.equal(secretInspection.some((dialog) => dialog.title.includes("Save this Key now") && dialog.lengths.some((length) => length > 20)), true, JSON.stringify(secretInspection));
  const issuedSecret = await tab.eval("[...document.querySelectorAll('[role=dialog] textarea')].find((node) => node.value.length > 20)?.value ?? ''");
  assert.ok(issuedSecret.length > 20, "the one-time Key response is visible only in the live dialog");
  const secretInBrowserStorage = await tab.eval(`(() => {
    const secret = ${JSON.stringify(issuedSecret)};
    const values = (storage) => Array.from({ length: storage.length }, (_, index) => storage.getItem(storage.key(index)) ?? "");
    return [...values(localStorage), ...values(sessionStorage)].some((value) => value.includes(secret));
  })()`);
  assert.equal(secretInBrowserStorage, false, "one-time Key secret must not enter browser storage");
  await navigate("/app/account/records");
  await waitFor("location.pathname === '/app/account/records' && !document.querySelector('[role=dialog] textarea')", "leaving the one-time Key dialog clears secret");
  expectOk(await api("POST", "/api/me/keys", { name: "browser-second" }, aliceLogin.access_token), "second Key");
  const loweredPolicy = expectOk(await api("GET", "/api/admin/user-key-policy", undefined, adminAccess), "Key policy before lower");
  expectOk(await api("PUT", "/api/admin/user-key-policy", { expected_revision: loweredPolicy.revision, max_keys_per_user: 1 }, adminAccess), "lower Key limit");
  const overLimit = expectOk(await api("GET", "/api/me/keys", undefined, aliceLogin.access_token), "over-limit Keys");
  assert.equal(overLimit.total, 2);
  assert.equal((await api("POST", `/api/me/keys/${overLimit.items[0].id}/rotate`, { expected_revision: overLimit.items[0].revision }, aliceLogin.access_token)).status, 409, "N>L rejects rotation");
  await navigate("/app/account/keys");
  await waitFor("document.body.innerText.includes('Above the current limit')", "over-limit Key UI");
  assert.equal(await tab.eval("[...document.querySelectorAll('[data-self-keys] button')].filter((node) => node.textContent.trim() === 'Rotate').every((node) => node.disabled)"), true);
  expectOk(await api("POST", `/api/me/keys/${overLimit.items[0].id}/revoke`, { expected_revision: overLimit.items[0].revision }, aliceLogin.access_token), "revoke to release slot");
  await navigate("/app/account/keys");
  await waitFor("document.body.innerText.includes('1 of 1 Keys in use')", "Key slot released");
  assert.equal(await tab.eval("[...document.querySelectorAll('[data-self-keys] button')].some((node) => node.textContent.trim() === 'Rotate' && !node.disabled)"), true);
  await navigate("/app/account/models");
  await waitFor("Boolean(document.querySelector('[data-self-models]'))", "Alice models");
  const visibleModelCount = await tab.eval("document.querySelectorAll('[data-self-models] article').length");
  const paidModelCount = aliceModels.items.filter((item) => item.billing === "PAID").length;
  const priceEntryCount = await tab.eval("[...document.querySelectorAll('[data-self-models] article button')].filter((node) => node.textContent.trim() === 'Price details').length");
  assert.equal(priceEntryCount, visibleModelCount, "every visible model exposes the main-call and tool wallet explanation");
  if (visibleModelCount > 0) {
    await tab.eval("Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (value) => { window.__copiedModelName = value; } } })");
    await tab.eval("[...document.querySelectorAll('[data-self-models] article:first-child button')].find((node) => node.textContent.trim() === 'Copy').click()");
    await waitFor("typeof window.__copiedModelName === 'string'", "direct model name copy");
    const copiedName = await tab.eval("window.__copiedModelName");
    assert.ok(aliceModels.items.some((item) => item.direct_names.includes(copiedName)), "only a server-authorized direct identity is copied");
  }
  if (paidModelCount > 0) {
    const focused = await tab.eval("(() => { const button = [...document.querySelectorAll('[data-self-models] button')].find((node) => node.textContent.includes('Price details')); const wasActive = document.activeElement === button; button.blur(); button.focus(); return { wasActive, active: document.activeElement === button, disabled: button.disabled, expanded: button.getAttribute('aria-expanded') }; })()");
    await delay(150);
    const focusState = await tab.eval("(() => { const button = [...document.querySelectorAll('[data-self-models] button')].find((node) => node.textContent.includes('Price details')); return { expanded: button.getAttribute('aria-expanded') }; })()");
    assert.equal(focusState.expanded, "true", `price focus did not open: ${JSON.stringify({ ...focused, ...focusState })}`);
    await waitFor("Boolean(document.querySelector('[data-slot=popover-content]'))", "keyboard price popover");
    await tab.eval("document.activeElement.blur()");
  }
  await tab.send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  for (const route of ["", "/records", "/models", "/keys"]) {
    await navigate(`/app/account${route}`);
    await waitFor(`location.pathname === '/app/account${route}' && Boolean(document.querySelector('.app-page'))`, `mobile ${route || 'home'}`);
    assert.equal(await tab.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true, `mobile ${route || 'home'} must fit viewport`);
    if (route === "/models" && paidModelCount > 0) {
      await tab.send("Emulation.setTouchEmulationEnabled", { enabled: true });
      const point = await tab.eval("(() => { const button = [...document.querySelectorAll('[data-self-models] button')].find((node) => node.textContent.includes('Price details')); button.scrollIntoView({ block: 'center' }); const rect = button.getBoundingClientRect(); return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 }; })()");
      await tab.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [point] });
      await tab.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
      await waitFor("Boolean(document.querySelector('[data-slot=popover-content]'))", "touch price popover");
      await tab.send("Emulation.setTouchEmulationEnabled", { enabled: false });
    }
  }
  assert.deepEqual(tab.requests.slice(userRequestStart).filter((url) => url.includes("/api/admin/")), [], "User browser made no admin requests");
  await tab.eval("document.querySelector('button[aria-label=\"Account menu\"]').click()");
  await waitFor("Boolean(document.querySelector('[role=menuitem]'))", "Alice identity menu");
  await tab.eval("[...document.querySelectorAll('[role=menuitem]')].find((node) => node.textContent.includes('Log out this session')).click()");
  await waitFor("location.pathname === '/app/login'", "Alice logout");
  await login("consolebob", bob.password);
  await navigate("/app/account/models");
  await waitFor("document.body.innerText.includes('No visible models')", "Bob no-group model state");
  assert.equal(await tab.eval("document.body.innerText.includes('Browser access')"), false, "Alice group content cannot survive account switch");
  await tab.eval("document.querySelector('button[aria-label=\"Account menu\"]').click()");
  await waitFor("Boolean(document.querySelector('[role=menuitem]'))", "Bob identity menu");
  await tab.eval("[...document.querySelectorAll('[role=menuitem]')].find((node) => node.textContent.includes('Log out this session')).click()");
  await waitFor("location.pathname === '/app/login'", "Bob logout");
  await login(historicalUser.username, historicalReset.password);
  await navigate("/app/account/records");
  await waitFor("document.querySelectorAll('[data-self-record-item]').length > 0", "retained mobile records");
  await tab.eval("document.querySelector('[data-self-record-item]').click()");
  await waitFor("document.body.innerText.includes('Request overview') && document.body.innerText.includes('API Key used')", "retained record overview");
  assert.deepEqual(tab.errors, [], `browser exceptions: ${JSON.stringify(tab.errors)}`);
  assert.equal(serverLog.includes(alice.password) || serverLog.includes(bob.password) || serverLog.includes(historicalReset.password), false, "one-time passwords must not enter server logs");
  assert.equal(serverLog.includes(issuedSecret), false, "one-time Key secret must not enter server logs");
  console.log(JSON.stringify({ passed: true, real_router: true, migrated_sqlite: true, catalog_cache: redisUrl ? "redis" : "memory", default_group: true, users: 3, pages: 4, historical_detail: true, mobile: true, no_admin_user_requests: true }));
} catch (error) {
  console.error(error);
  console.error(`related_events=${JSON.stringify(serverLog.split("\n").filter((line) => /cache.reload_finished|models_catalog_self_heal_failed/i.test(line)).map((line) => line.slice(0, 1000)).slice(-4))}`);
  console.error(`server_exit=${server.exitCode}; logs_omitted=true`);
  process.exitCode = 1;
} finally {
  tab?.close(); chrome?.kill("SIGTERM"); server.kill("SIGTERM");
  await Promise.race([new Promise((resolve) => server.once("exit", resolve)), delay(20_000)]);
  if (server.exitCode === null) server.kill("SIGKILL");
  if (process.env.CYDER_KEEP_BROWSER_SOURCE) console.error(`fixture_path=${temporary}`);
  else rmSync(temporary, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
