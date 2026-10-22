#!/usr/bin/env node

// Real cyder-api process + migrated disposable SQLite source + built UI + Chrome.
// This is the current User-login V11 browser gate; it never touches operator data.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash, createHmac, randomBytes } from "node:crypto";
import { existsSync, mkdtempSync, mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createServer } from "node:net";

const root = resolve(fileURLToPath(new URL("../../../", import.meta.url)));
const binary = join(root, "target/debug/cyder-api");
const dist = join(root, "front/dist");
assert.ok(existsSync(binary), "build cyder-api before V11");
assert.ok(existsSync(join(dist, "index.html")), "build front before V11");
const temporary = mkdtempSync(join(tmpdir(), "cyder-user-login-routing-"));
const dataDir = join(temporary, "data");
const configDir = join(dataDir, "config");
const dbDir = join(dataDir, "db");
for (const path of [dataDir, configDir, dbDir]) mkdirSync(path, { recursive: true, mode: 0o700 });
symlinkSync(dist, join(temporary, "public"));
const dbPath = join(dbDir, "source.sqlite");
const source = spawnSync("cargo", ["test", "--locked", "-p", "cyder-api", "--test", "user_login_browser_fixture", "write_step17_browser_source", "--", "--ignored", "--exact", "--test-threads=1"], {
  cwd: root, env: { ...process.env, CYDER_USER_LOGIN_BROWSER_SOURCE_PATH: dbPath }, encoding: "utf8", timeout: 120_000,
});
assert.equal(source.status, 0, `step-17 source generation failed: ${source.stdout?.slice(-1000)} ${source.stderr?.slice(-500)}`);

function databaseSnapshot(path = dbPath) {
  const query = String.raw`import json,sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.row_factory=sqlite3.Row
rows=lambda sql:[list(row) for row in c.execute(sql)]
tables={row[0] for row in c.execute("SELECT name FROM sqlite_master WHERE type='table'")}
native='request_record_data' in tables
print(json.dumps({
  'markers':rows('SELECT version FROM __diesel_schema_migrations ORDER BY version'),
  'users':rows("SELECT u.id,u.username,u.nickname,u.is_enabled,p.rate_limit_rpm,p.max_concurrent_requests FROM users u JOIN user_admission_policy p ON p.user_id=u.id WHERE u.username<>'admin' ORDER BY u.id" if native else "SELECT id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests FROM users WHERE username<>'admin' ORDER BY id"),
  'keys':rows('SELECT id,user_id,name FROM api_key ORDER BY id' if native else 'SELECT id,user_id,current_name FROM api_key ORDER BY id'),
  'wallets':rows("SELECT user_id,currency_code FROM credit_account WHERE user_id IN (SELECT id FROM users WHERE username<>'admin') ORDER BY user_id"),
  'records':rows('SELECT COUNT(*) FROM request_record'),
  'usage':rows('SELECT COUNT(*) FROM request_record_data' if native else 'SELECT COUNT(*) FROM request_usage_fact'),
  'managerCredential': 'manager_credential' in tables,
  'oldSessions': rows('SELECT COUNT(*) FROM manager_auth_instance') if 'manager_auth_instance' in tables else [],
  'admin':rows("SELECT id,role,password_verifier,credential_revision FROM users WHERE username='admin'") if 'role' in {row[1] for row in c.execute('PRAGMA table_info(users)')} else [],
  'adminWallet':rows("SELECT currency_code,available_amount_picos FROM credit_account WHERE user_id=(SELECT id FROM users WHERE username='admin')" if native else "SELECT currency_code,available_amount_picos FROM credit_account JOIN credit_balance_projection ON credit_balance_projection.credit_account_id=credit_account.id WHERE credit_account.user_id=(SELECT id FROM users WHERE username='admin')") if 'role' in {row[1] for row in c.execute('PRAGMA table_info(users)')} else [],
}))`;
  const result = spawnSync("python3", ["-c", query, path], { encoding: "utf8", timeout: 10_000 });
  assert.equal(result.status, 0, `SQLite snapshot failed: ${result.stderr?.slice(-400)}`);
  return JSON.parse(result.stdout);
}
const before = databaseSnapshot();
assert.equal(before.markers.length, 17);
assert.equal(before.managerCredential, true);
assert.ok(before.oldSessions[0][0] > 0);
const listen = createServer();
await new Promise((resolve) => listen.listen(0, "127.0.0.1", resolve));
const port = listen.address().port;
await new Promise((resolve) => listen.close(resolve));
const base = `http://127.0.0.1:${port}`;
const adminPassword = "browser migration admin password";
const metricsSecret = `metrics-${randomBytes(24).toString("hex")}`;
const jwtSecret = randomBytes(48).toString("base64");
function legacyManagerToken(label, audience, tokenUse) {
  const now = Math.floor(Date.now() / 1000);
  const header = { alg: "HS256", typ: "JWT", kid: createHash("sha256").update(jwtSecret).digest("hex") };
  const claims = { aud: audience, exp: now + 600, iat: now, iss: "cyder-api", sub: "admin", token_use: tokenUse, sid: 1, jti: "legacy-browser-probe", session_version: 1, credential_epoch: "00000000-0000-0000-0000-000000000001" };
  const encoded = [header, claims].map((part) => Buffer.from(JSON.stringify(part)).toString("base64url")).join(".");
  const key = createHmac("sha256", jwtSecret).update(label).digest();
  return `${encoded}.${createHmac("sha256", key).update(encoded).digest("base64url")}`;
}
const configPath = join(configDir, "config.yaml");
writeFileSync(configPath, `host: 127.0.0.1\nport: ${port}\njwt_secret: '${jwtSecret}'\ndb_url: '${dbPath}'\nwallet:\n  default_currency: USD\nmanager_auth:\n  browser_origin: '${base}'\nsecret_encryption:\n  encryption_key: '${randomBytes(32).toString("hex")}'\nprometheus:\n  enabled: true\n  secret: '${metricsSecret}'\n`, { mode: 0o600 });
const childEnv = { ...process.env, CYDER_DATA_DIR: dataDir, CYDER_CONFIG_PATH: configPath, CYDER_MANAGER_AUTH_BROWSER_ORIGIN: base };
for (const key of ["CYDER_HOST", "CYDER_PORT", "CYDER_BASE_PATH"]) delete childEnv[key];
let serverLog = "";
function startServer(env = childEnv) {
  const process = spawn(binary, ["serve"], { cwd: temporary, env, stdio: ["ignore", "pipe", "pipe"] });
  for (const stream of [process.stdout, process.stderr]) stream.on("data", (chunk) => { serverLog = (serverLog + chunk.toString()).slice(-300_000); });
  return process;
}
let server = startServer();
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function waitForHttp(path, expected = 200, timeout = 60_000, address = base) {
  const until = Date.now() + timeout;
  while (Date.now() < until) {
    if (server.exitCode !== null) throw new Error(`server exited before ${path}: ${server.exitCode}`);
    try { const response = await fetch(`${address}${path}`); if (response.status === expected) return response; } catch { /* Startup. */ }
    await delay(100);
  }
  throw new Error(`timeout waiting for ${path} HTTP ${expected}`);
}
async function request(method, path, body, access, headers = {}) {
  const response = await fetch(`${base}${path}`, { method, headers: {
    Origin: base, "Sec-Fetch-Site": "same-origin", "X-Cyder-Auth": "1", ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    ...(access ? { Authorization: `Bearer ${access}` } : {}), ...headers,
  }, body: body === undefined ? undefined : JSON.stringify(body) });
  const type = response.headers.get("content-type") ?? "";
  const payload = type.includes("json") ? await response.json() : null;
  return { status: response.status, data: payload?.data, code: payload?.code, headers: response.headers };
}
function totpCode(secret) {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = 0, value = 0;
  const bytes = [];
  for (const char of secret.replaceAll("=", "").toUpperCase()) {
    value = (value << 5) | alphabet.indexOf(char); bits += 5;
    if (bits >= 8) { bytes.push((value >>> (bits - 8)) & 255); bits -= 8; }
  }
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(Date.now() / 30_000)));
  const digest = createHmac("sha1", Buffer.from(bytes)).update(counter).digest();
  const offset = digest.at(-1) & 15;
  return (((digest[offset] & 127) << 24 | digest[offset + 1] << 16 | digest[offset + 2] << 8 | digest[offset + 3]) % 1_000_000).toString().padStart(6, "0");
}
class Cdp {
  constructor(url) { this.ws = new WebSocket(url); this.id = 0; this.pending = new Map(); this.ready = new Promise((resolve, reject) => { this.ws.onopen = resolve; this.ws.onerror = reject; }); this.ws.onmessage = (event) => { const result = JSON.parse(event.data); if (!result.id) return; const pending = this.pending.get(result.id); if (!pending) return; this.pending.delete(result.id); result.error ? pending.reject(new Error(result.error.message)) : pending.resolve(result.result); }; }
  async send(method, params = {}) { await this.ready; const id = ++this.id; const value = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject })); this.ws.send(JSON.stringify({ id, method, params })); return value; }
  async evaluate(expression) { const result = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (result.exceptionDetails) throw new Error(result.exceptionDetails.text); return result.result.value; }
  close() { this.ws.close(); }
}
let chrome;
const tabs = [];
let userPassword = null;
let historicalPassword = null;
try {
  await waitForHttp("/api/ready");
  const after = databaseSnapshot();
  assert.equal(after.markers.length, 29);
  for (const key of ["users", "keys", "wallets"]) assert.deepEqual(after[key], before[key], `${key} identities retained across 17→29`);
  for (const key of ["records", "usage"]) assert.deepEqual(after[key], [[0]], `${key} cleared at phase1/phase2 boundary`);
  assert.equal(after.managerCredential, false);
  assert.equal(after.admin.length, 1);
  assert.equal(after.admin[0][1], "admin");
  assert.equal(after.admin[0][3], 1);
  assert.deepEqual(after.adminWallet, [["USD", 0]]);
  assert.deepEqual(after.oldSessions, []);
  assert.equal((await fetch(`${base}/`)).status, 404);
  assert.equal((await fetch(`${base}/ai/manager/ui`)).status, 404);
  assert.equal((await fetch(`${base}/ai/health`)).status, 404);
  assert.equal((await fetch(`${base}/api/health`)).status, 200);
  assert.equal((await fetch(`${base}/app/admin/user`)).status, 200);
  const index = await (await fetch(`${base}/app/login`)).text();
  const asset = /(?:src|href)="(\/app\/assets\/[^\"]+)"/.exec(index)?.[1];
  assert.ok(asset, "production HTML should reference /app assets");
  assert.equal((await fetch(`${base}${asset}`)).status, 200);
  assert.equal((await fetch(`${base}/metrics`)).status, 401);
  assert.equal((await fetch(`${base}/metrics`, { headers: { Authorization: `Bearer ${metricsSecret}` } })).status, 200);
  const oldAccess = legacyManagerToken("cyder-manager-access-v1", "cyder-manager-api", "access");
  const oldMediator = legacyManagerToken("cyder-manager-mediator-v1", "cyder-manager-mediator", "mediator_session");
  assert.equal((await request("GET", "/api/me", undefined, oldAccess)).status, 401, "old Manager Access must expire at cutover");
  assert.equal((await request("GET", "/api/admin/user", undefined, oldAccess)).status, 401);
  assert.equal((await request("POST", "/api/auth/access", {}, null, { Cookie: `cyder_session_dev=${oldMediator}` })).status, 401, "old Manager session cookie must expire at cutover");
  const adminLogin = await request("POST", "/api/auth/login/password", { username: "admin", password: adminPassword });
  assert.equal(adminLogin.status, 200, "migrated administrator password should work");
  assert.equal(adminLogin.data.subject.role, "admin");
  const adminAccess = adminLogin.data.access_token;
  const history = await request("GET", "/api/admin/user?limit=100&offset=0", undefined, adminAccess);
  assert.equal(history.status, 200);
  const historical = history.data.items.find((entry) => entry.username === "debt_fixture" && entry.role === "user" && !entry.has_password);
  assert.ok(historical, "migrated User should show no password");
  const historicalId = historical.id;
  const historicalDetail = await request("GET", `/api/admin/user/${historicalId}`, undefined, adminAccess);
  assert.equal(historicalDetail.status, 200, `historical User detail ${historicalId}: code=${historicalDetail.code}`);
  for (const path of [`/api/admin/user/${historicalId}/plan`, `/api/admin/user/${historicalId}/keys?limit=20&offset=0`]) {
    const dependent = await request("GET", path, undefined, adminAccess);
    assert.equal(dependent.status, 200, `historical User dependency ${path}: code=${dependent.code}`);
  }
  const debug = createServer(); await new Promise((resolve) => debug.listen(0, "127.0.0.1", resolve)); const debugPort = debug.address().port; await new Promise((resolve) => debug.close(resolve));
  chrome = spawn(process.env.CHROME_BIN || "/usr/bin/google-chrome", ["--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run", `--remote-debugging-port=${debugPort}`, `--user-data-dir=${join(temporary, "chrome")}`, "--lang=en-US", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  async function debugJson(path, init) { for (let n = 0; n < 100; n++) { try { const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init); if (response.ok) return response.json(); } catch { /* Chrome startup. */ } await delay(100); } throw new Error("Chrome did not start"); }
  await debugJson("/json/version");
  async function newTab(path, withoutBroadcast = false) {
    const target = await debugJson(`/json/new?${encodeURIComponent("about:blank")}`, { method: "PUT" });
    const cdp = new Cdp(target.webSocketDebuggerUrl);
    await cdp.send("Page.enable"); await cdp.send("Runtime.enable");
    if (withoutBroadcast) await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source: "window.BroadcastChannel = undefined" });
    tabs.push({ cdp, targetId: target.id });
    await cdp.send("Page.navigate", { url: `${base}${path}` });
    return cdp;
  }
  const tab = await newTab("/app/login");
  const waitFor = async (cdp, expression, label, timeout = 15_000) => { const until = Date.now() + timeout; while (Date.now() < until) { try { if (await cdp.evaluate(expression)) return; } catch { /* Navigation. */ } await delay(100); } throw new Error(`timeout ${label}: ${String(await cdp.evaluate("document.body?.innerText.slice(0, 500)"))}`); };
  const fill = async (cdp, selector, value) => { const result = await cdp.evaluate(`(() => { const input = document.querySelector(${JSON.stringify(selector)}); if (!input) return false; const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; setter.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`); assert.equal(result, true, `input ${selector}`); };
  const click = async (cdp, label) => { const result = await cdp.evaluate(`(() => { const button = [...document.querySelectorAll('button,[role=menuitem]')].find((item) => item.textContent.trim() === ${JSON.stringify(label)}); if (!button) return false; button.click(); return true; })()`); assert.equal(result, true, `action ${label}`); };
  async function browserLogin(username, password) {
    await waitFor(tab, "Boolean(document.querySelector('input[autocomplete=username]'))", "login form");
    await fill(tab, "input[autocomplete=username]", username); await fill(tab, "input[autocomplete=current-password]", password);
    await tab.evaluate("document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
    await waitFor(tab, "location.pathname === '/app/account'", `${username} account`);
  }
  await browserLogin("admin", adminPassword);
  const second = await newTab("/app/admin/user", true);
  await waitFor(second, "location.pathname === '/app/admin/user' && document.body.innerText.includes('Users')", "second admin tab");
  await tab.send("Page.navigate", { url: `${base}/app/admin/user/${historicalId}` });
  await waitFor(tab, "document.body.innerText.includes('No password configured')", "historical password status");
  await tab.send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  await click(tab, "Initialize password");
  await waitFor(tab, "Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))", "reset reauth");
  await fill(tab, "[data-modal-layer=system] input[type=password]", adminPassword); await click(tab, "Verify and continue");
  await waitFor(tab, "Boolean(document.querySelector('#issued-user-password')?.value)", "historical one-time password");
  historicalPassword = await tab.evaluate("document.querySelector('#issued-user-password').value");
  await click(tab, "I have saved the password");
  await waitFor(tab, "document.body.innerText.includes('Password configured')", "historical credential refreshed");
  await tab.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
  await tab.send("Page.navigate", { url: `${base}/app/admin/user` });
  await waitFor(tab, "document.body.innerText.includes('Users')", "admin User list");
  await click(tab, "Create user");
  await waitFor(tab, "document.querySelector('#new-currency')?.textContent.includes('USD')", "server default USD");
  await fill(tab, "#new-username", "browseruser"); await fill(tab, "#new-nickname", "Browser User");
  await tab.evaluate("document.querySelector('#create-user-form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor(tab, "Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))", "create reauth");
  await fill(tab, "[data-modal-layer=system] input[type=password]", adminPassword); await click(tab, "Verify and continue");
  await waitFor(tab, "Boolean(document.querySelector('#issued-user-password')?.value)", "created one-time password");
  userPassword = await tab.evaluate("document.querySelector('#issued-user-password').value");
  await click(tab, "I have saved the password");
  await waitFor(tab, "location.pathname.startsWith('/app/admin/user/') && document.querySelector('#detail-username')?.value === 'browseruser'", "created User detail");
  assert.equal(await tab.evaluate(`document.body.innerText.includes(${JSON.stringify(userPassword)})`), false, "plaintext cleared");
  const userLogin = await request("POST", "/api/auth/login/password", { username: "browseruser", password: userPassword });
  assert.equal(userLogin.status, 200);
  const userAccess = userLogin.data.access_token;
  for (const path of ["/api/admin/user", "/api/admin/provider/list", "/api/admin/model/list", "/api/admin/logical_model/list", "/api/admin/rate-card/list", "/api/admin/pricing-schedule/list", "/api/admin/request-records", "/api/admin/system/overview", "/api/admin/statistics/context", "/api/admin/fx-rates/status", "/api/admin/portable-config/status"]) {
    assert.equal((await request("GET", path, undefined, userAccess)).status, 403, `ordinary User must be forbidden: ${path}`);
  }
  assert.equal((await request("POST", "/api/admin/user", { username: "spoofed", role: "admin" }, userAccess)).status, 403);
  assert.equal((await request("POST", "/api/auth/reauth", { scope: "user_create", method: "password", password: userPassword }, userAccess)).status, 403);
  const ownTotp = await request("GET", "/api/auth/totp/status", undefined, userAccess);
  assert.equal(ownTotp.status, 200, "every enabled User can inspect their own TOTP");
  assert.equal(ownTotp.data.enabled, false);
  assert.equal((await request("POST", "/api/me/password", { current_password: userPassword, new_password: "another long enough password 123", user_id: 1 }, userAccess)).status, 400);
  assert.equal((await request("POST", "/api/auth/login/password", { username: "browseruser", password: userPassword, role: "admin" })).status, 400);
  const self = await request("GET", "/api/me", undefined, userAccess);
  assert.equal(self.status, 200); assert.equal(self.data.username, "browseruser");
  assert.equal((await request("GET", "/api/me?user_id=1", undefined, userAccess)).status, 400, "self endpoints reject caller owner input");
  assert.equal((await request("GET", "/ai/models", undefined, userAccess)).status, 401);
  assert.equal((await fetch(`${base}/metrics`, { headers: { Authorization: `Bearer ${userAccess}` } })).status, 401);
  await tab.evaluate("document.querySelector('button[aria-label=\"Account menu\"]')?.click()");
  await waitFor(tab, "Boolean(document.querySelector('[role=menuitem]'))", "identity menu");
  await click(tab, "Log out this session");
  await waitFor(tab, "location.pathname === '/app/login'", "admin logout");
  await tab.send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  await browserLogin("browseruser", userPassword);
  assert.equal(await tab.evaluate("document.documentElement.scrollWidth <= innerWidth + 1"), true, "mobile account fits");
  await second.send("Page.bringToFront");
  await waitFor(second, "location.pathname === '/app/account' && Boolean(document.querySelector('[data-self-home]')) && !document.body.innerText.includes('Users')", "old admin tab switched to User", 20_000);
  await tab.send("Page.bringToFront");
  await tab.send("Page.navigate", { url: `${base}/app/account/profile` });
  await waitFor(tab, "location.pathname === '/app/account/profile' && document.body.innerText.includes('browseruser')", "User profile for password change");
  await click(tab, "Change password");
  await waitFor(tab, "document.querySelectorAll('[role=dialog] input[type=password]').length === 3", "self-password dialog");
  const newPassword = "browser user changed password 123456";
  for (const [index, value] of [userPassword, newPassword, newPassword].entries()) {
    const filled = await tab.evaluate(`(() => { const input = [...document.querySelectorAll('[role=dialog] input[type=password]')][${index}]; if (!input) return false; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);
    assert.equal(filled, true, `password field ${index}`);
  }
  await tab.evaluate("[...document.querySelectorAll('[role=dialog] button')].find((button) => button.textContent.trim() === 'Change password').click()");
  await waitFor(tab, "!document.querySelector('[role=dialog]')", "self-password changed");
  assert.equal((await request("POST", "/api/auth/login/password", { username: "browseruser", password: userPassword })).status, 401);
  const changedLogin = await request("POST", "/api/auth/login/password", { username: "browseruser", password: newPassword });
  assert.equal(changedLogin.status, 200);
  const userId = changedLogin.data.subject.user_id;
  const detail = await request("GET", `/api/admin/user/${userId}`, undefined, adminAccess);
  assert.equal(detail.status, 200);
  const update = (enabled, state) => ({ expected_revision: state.revision, expected_policy_revision: state.policy_revision, nickname: state.nickname, is_enabled: enabled, rate_limit_rpm: null, max_concurrent_requests: null });
  const disabled = await request("PUT", `/api/admin/user/${userId}`, update(false, detail.data), adminAccess);
  assert.equal(disabled.status, 200);
  assert.equal((await request("GET", "/api/me", undefined, changedLogin.data.access_token)).status, 401);
  assert.equal((await request("POST", "/api/auth/login/password", { username: "browseruser", password: newPassword })).status, 401);
  const enabled = await request("PUT", `/api/admin/user/${userId}`, update(true, disabled.data), adminAccess);
  assert.equal(enabled.status, 200);
  assert.equal((await request("GET", "/api/me", undefined, changedLogin.data.access_token)).status, 401);
  assert.equal((await request("POST", "/api/auth/login/password", { username: "browseruser", password: newPassword })).status, 200);
  assert.equal(serverLog.includes(adminPassword), false, "admin password must not enter logs");
  assert.equal(serverLog.includes(userPassword), false, "issued password must not enter logs");
  assert.equal(serverLog.includes(historicalPassword), false, "reset password must not enter logs");
  assert.equal(serverLog.includes(newPassword), false, "self password must not enter logs");
  assert.equal(await tab.evaluate("Object.keys(localStorage).some((key) => /token|password|secret/i.test(key)) || Object.keys(sessionStorage).some((key) => /token|password|secret/i.test(key))"), false, "browser storage contains no credentials");
  for (const { cdp } of tabs) cdp.close();
  tabs.length = 0;
  chrome.kill("SIGTERM");
  chrome = undefined;
  const beforeRestart = databaseSnapshot();
  assert.deepEqual(beforeRestart.adminWallet, [["USD", 0]], "web login and management must not debit admin wallet");
  for (const key of ["keys", "records", "usage"]) assert.deepEqual(beforeRestart[key], after[key], `web login and management must not rewrite ${key}`);
  server.kill("SIGTERM");
  await Promise.race([new Promise((resolve) => server.once("exit", resolve)), delay(20_000)]);
  if (server.exitCode === null) throw new Error("first server did not drain before restart");
  server = startServer();
  await waitForHttp("/api/ready");
  assert.deepEqual(databaseSnapshot(), beforeRestart, "29-step restart must not rewrite source graph");
  assert.equal((await request("POST", "/api/auth/login/password", { username: "admin", password: adminPassword })).status, 200);
  assert.equal((await request("POST", "/api/auth/login/password", { username: "browseruser", password: newPassword })).status, 200);
  server.kill("SIGTERM");
  await Promise.race([new Promise((resolve) => server.once("exit", resolve)), delay(20_000)]);
  if (server.exitCode === null) throw new Error("second server did not drain before TOTP migration");
  const totpDbPath = join(dbDir, "totp-source.sqlite");
  const totpSource = spawnSync("cargo", ["test", "--locked", "-p", "cyder-api", "--test", "user_login_browser_fixture", "write_step17_browser_source", "--", "--ignored", "--exact", "--test-threads=1"], {
    cwd: root, env: { ...process.env, CYDER_USER_LOGIN_BROWSER_SOURCE_PATH: totpDbPath, CYDER_USER_LOGIN_BROWSER_TOTP: "1" }, encoding: "utf8", timeout: 120_000,
  });
  assert.equal(totpSource.status, 0, `TOTP step-17 source failed: ${totpSource.stdout?.slice(-500)} ${totpSource.stderr?.slice(-500)}`);
  assert.equal(databaseSnapshot(totpDbPath).markers.length, 17);
  const totpListen = createServer();
  await new Promise((resolve) => totpListen.listen(0, "127.0.0.1", resolve));
  const totpPort = totpListen.address().port;
  await new Promise((resolve) => totpListen.close(resolve));
  const totpBase = `http://127.0.0.1:${totpPort}`;
  const totpConfigPath = join(configDir, "totp-config.yaml");
  writeFileSync(totpConfigPath, `host: 127.0.0.1\nport: ${totpPort}\njwt_secret: '${jwtSecret}'\ndb_url: '${totpDbPath}'\nwallet:\n  default_currency: USD\nmanager_auth:\n  browser_origin: '${totpBase}'\nsecret_encryption:\n  encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n`, { mode: 0o600 });
  const totpEnv = { ...childEnv, CYDER_CONFIG_PATH: totpConfigPath, CYDER_MANAGER_AUTH_BROWSER_ORIGIN: totpBase };
  server = startServer(totpEnv);
  await waitForHttp("/api/ready", 200, 60_000, totpBase);
  assert.equal(databaseSnapshot(totpDbPath).markers.length, 29);
  async function totpRequest(path, body) {
    const response = await fetch(`${totpBase}${path}`, { method: "POST", headers: { Origin: totpBase, "Sec-Fetch-Site": "same-origin", "X-Cyder-Auth": "1", "Content-Type": "application/json" }, body: JSON.stringify(body) });
    const payload = await response.json();
    return { status: response.status, data: payload.data };
  }
  const totpLogin = await totpRequest("/api/auth/login/password", { username: "admin", password: adminPassword });
  assert.equal(totpLogin.status, 200);
  assert.equal(totpLogin.data.state, "totp_required", "migrated legacy TOTP must remain enabled");
  const confirmedTotp = await totpRequest("/api/auth/login/totp", { login_challenge: totpLogin.data.login_challenge, totp_code: totpCode("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP") });
  assert.equal(confirmedTotp.status, 200, "migrated legacy TOTP must authenticate");
  assert.equal(confirmedTotp.data.subject.role, "admin");
  const recovery = await totpRequest("/api/auth/recovery/start", { username: "admin", password: adminPassword, recovery_code: "ABCD23456789ABCDEFGH" });
  assert.equal(recovery.status, 200, "migrated legacy recovery verifier must authenticate");
  const completedRecovery = await totpRequest("/api/auth/recovery/confirm", { setup_challenge: recovery.data.setup_challenge, totp_code: totpCode(recovery.data.manual_secret) });
  assert.equal(completedRecovery.status, 200);
  assert.equal(completedRecovery.data.recovery_codes.length, 10);
  assert.equal((await totpRequest("/api/auth/recovery/start", { username: "admin", password: adminPassword, recovery_code: "ABCD23456789ABCDEFGH" })).status, 401, "legacy recovery code must be one-use");
  assert.equal(serverLog.includes("ABCD23456789ABCDEFGH"), false, "recovery code must not enter logs");
  console.log(JSON.stringify({ passed: true, source_markers: before.markers.length, target_markers: after.markers.length, retained_users: before.users.length, retained_keys: before.keys.length, cleared_source_records: before.records[0][0], retained_records: after.records[0][0], fixed_routes: true, historical_reset: true, created_once: true, admin_user_mobile: true, management_forbidden: 12, two_tabs_no_broadcast: true, self_password: true, disable_reenable: true, restart: true, migrated_totp: true, migrated_recovery: true }));
} catch (error) {
  console.error(error);
  console.error(`server exit=${server.exitCode}; log_bytes=${serverLog.length}; logs_omitted=true`);
  process.exitCode = 1;
} finally {
  for (const { cdp } of tabs) cdp.close();
  chrome?.kill("SIGTERM");
  server.kill("SIGTERM");
  await Promise.race([new Promise((resolve) => server.once("exit", resolve)), delay(20_000)]);
  if (server.exitCode === null) server.kill("SIGKILL");
  if (process.env.CYDER_KEEP_BROWSER_SOURCE) console.error(`fixture_path=${temporary}`);
  else rmSync(temporary, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
