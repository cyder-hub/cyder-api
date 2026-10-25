import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash, createHmac, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const root = resolve(fileURLToPath(new URL("../../../../", import.meta.url)));
export const delay = (ms) => new Promise((yes) => setTimeout(yes, ms));
export async function freePort() { const server = createServer(); await new Promise((yes) => server.listen(0, "127.0.0.1", yes)); const port = server.address().port; await new Promise((yes) => server.close(yes)); return port; }
export async function wait(check, label, timeout = 20_000) {
  const until = Date.now() + timeout;
  while (Date.now() < until) { if (await check()) return; await delay(100); }
  throw new Error(`timeout: ${label}`);
}
export function totp(secret, step = 0) {
  let bits = 0, value = 0; const bytes = [];
  for (const char of secret.replaceAll("=", "").toUpperCase()) { value = value << 5 | "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(char); bits += 5; if (bits >= 8) { bytes.push(value >>> bits - 8 & 255); bits -= 8; } }
  const counter = Buffer.alloc(8); counter.writeBigUInt64BE(BigInt(Math.floor(Date.now() / 30_000) + step));
  const digest = createHmac("sha1", Buffer.from(bytes)).update(counter).digest(), offset = digest.at(-1) & 15;
  return ((digest.readUInt32BE(offset) & 0x7fff_ffff) % 1_000_000).toString().padStart(6, "0");
}
export function database(path, script, args = []) {
  const result = spawnSync("python3", ["-c", script, path, ...args], { encoding: "utf8", timeout: 10_000 });
  assert.equal(result.status, 0, `isolated SQLite fixture operation: ${result.stderr.slice(-400)}`);
  return result.stdout.trim() ? JSON.parse(result.stdout) : null;
}

class Cdp {
  constructor(url, base, artifactDir) {
    this.ws = new WebSocket(url); this.id = 0; this.pending = new Map(); this.requests = []; this.errors = []; this.base = base; this.artifactDir = artifactDir;
    this.ready = new Promise((yes, no) => { this.ws.onopen = yes; this.ws.onerror = no; });
    this.ws.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) {
        if (message.method === "Network.requestWillBeSent") this.requests.push({ url: message.params.request.url, method: message.params.request.method });
        if (message.method === "Runtime.exceptionThrown") this.errors.push(message.params.exceptionDetails.text);
        return;
      }
      const pending = this.pending.get(message.id); if (!pending) return; this.pending.delete(message.id); clearTimeout(pending.timer);
      message.error ? pending.reject(new Error(message.error.message)) : pending.resolve(message.result);
    };
  }
  async send(method, params = {}) { await this.ready; const id = ++this.id; const result = new Promise((yes, no) => { const timer=setTimeout(()=>{this.pending.delete(id);no(new Error(`CDP timeout: ${method}`));},30_000); this.pending.set(id, { resolve: yes, reject: no, timer }); }); this.ws.send(JSON.stringify({ id, method, params })); return result; }
  async eval(expression) { const result = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true }); if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text); return result.result.value; }
  async wait(expression, label) { await wait(async () => { try { return await this.eval(expression); } catch { return false; } }, label); }
  async navigate(path) { await this.send("Page.navigate", { url: this.base + path }); await this.send("Page.bringToFront"); }
  async fill(selector, value) { assert.equal(await this.eval(`(() => { const node = document.querySelector(${JSON.stringify(selector)}); if (!node) return false; const prototype = node instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(prototype, 'value').set.call(node, ${JSON.stringify(value)}); node.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`), true, `field ${selector}`); }
  async click(selector, text) {
    let point, previous;
    await wait(async () => {
      point = await this.eval(`(() => { const node = [...document.querySelectorAll(${JSON.stringify(selector)})].find((node) => !node.disabled && node.getClientRects().length && ${text === undefined ? "true" : `node.textContent.trim() === ${JSON.stringify(text)}`}); if (!node) return null; node.scrollIntoView({ block: 'center', behavior: 'instant' }); const r = node.getBoundingClientRect(), x = r.left+r.width/2, y = r.top+r.height/2, hit = document.elementFromPoint(x,y); return { x, y, reachable: hit === node || node.contains(hit) }; })()`);
      const stable=point?.reachable && previous?.reachable && Math.abs(point.x-previous.x)<0.5 && Math.abs(point.y-previous.y)<0.5;
      previous=point;
      return stable;
    }, `reachable control: ${text ?? selector}`, 10_000);
    delete point.reachable;
    for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) await this.send("Input.dispatchMouseEvent", { type, ...point, ...(type === "mouseMoved" ? {} : { button: "left", clickCount: 1 }) });
  }
  async select(selector, label) { await this.click(selector); await this.wait("Boolean(document.querySelector('[role=option]'))", "select options"); await this.click("[role=option]", label); }
  async login(username, password) { await this.navigate("/app/login"); await this.wait("Boolean(document.querySelector('input[autocomplete=username]'))", "login form"); await this.fill("input[autocomplete=username]", username); await this.fill("input[autocomplete=current-password]", password); await this.click("form button[type=submit]"); await this.wait("location.pathname === '/app/account'", `${username} login`); }
  async logout() { await this.click('button[aria-label="Account menu"]'); await this.wait("Boolean(document.querySelector('[role=menuitem]'))", "account menu"); await this.click("[role=menuitem]", "Log out this session"); await this.wait("location.pathname === '/app/login'", "logout"); }
  async viewport(width, height) { await this.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: width < 768 }); }
  async screenshot(name) { const result = await this.send("Page.captureScreenshot", { format: "png", captureBeyondViewport: false }); writeFileSync(join(this.artifactDir, `${name}.png`), Buffer.from(result.data, "base64")); }
  close() { for(const pending of this.pending.values()){clearTimeout(pending.timer);pending.reject(new Error("CDP session closed"));} this.pending.clear(); this.ws.close(); }
}

export async function productionConsole({ controlledClock = false, prometheus = false, cutover = false, redisUrl = null, phase3Records = false, runtimeRedis = false } = {}) {
  const binary = join(root, "target/debug/cyder-api"), dist = join(root, "front/dist");
  assert.ok(existsSync(binary) && existsSync(join(dist, "index.html")), "build product and frontend before browser gate");
  const temporary = mkdtempSync(join(tmpdir(), "cyder-pre1-joint-console-"));
  const artifactDir = join(temporary, "artifacts"), dataDir = join(temporary, "data"), configDir = join(dataDir, "config"), dbDir = join(dataDir, "db");
  for (const path of [artifactDir, dataDir, configDir, dbDir]) mkdirSync(path, { recursive: true, mode: 0o700 });
  symlinkSync(dist, join(temporary, "public"));
  const dbPath = join(dbDir, "joint.sqlite"), base = `http://127.0.0.1:${await freePort()}`, config = join(configDir, "config.yaml");
  const jwtRoot = randomBytes(48).toString("base64");
  assert.ok(!phase3Records || !cutover);
  const encryptionKey = phase3Records ? createHash("sha256").update(jwtRoot).digest("hex") : randomBytes(32).toString("hex");
  const source = spawnSync("cargo", ["test", "--locked", "-p", "cyder-api", "--test", phase3Records ? "database_refactor_phase3_browser_fixture" : "database_refactor_phase2_browser_fixture", phase3Records ? "write_phase3_browser_source" : "write_phase2_browser_source", "--", "--ignored", "--exact", "--test-threads=1"], {
    cwd: root, env: { ...process.env, CYDER_PHASE2_BROWSER_SOURCE_PATH: dbPath, CYDER_PHASE2_BROWSER_CUTOVER: cutover ? "1" : "0", CYDER_PHASE2_BROWSER_JWT_ROOT: jwtRoot }, encoding: "utf8", timeout: 180_000,
  });
  assert.equal(source.status, 0, `isolated browser source: ${source.stderr?.slice(-500)} ${source.stdout?.slice(-500)}`);
  assert.match(source.stdout, /1 passed; 0 failed/);
  const recordSamples = phase3Records ? JSON.parse(readFileSync(dbPath.replace(/\.sqlite$/, ".records.json"), "utf8")) : null;
  const cutoverSessions = cutover ? JSON.parse(readFileSync(dbPath.replace(/\.sqlite$/, ".cutover.json"), "utf8")) : [];
  if(redisUrl)assert.match(redisUrl,/^redis:\/\/127\.0\.0\.1:(6379|55444)\/(0)?$/);
  assert.ok(!runtimeRedis || redisUrl);
  const redisConfig=redisUrl?`redis:\n  url: ${JSON.stringify(redisUrl)}\ncache:\n  catalog:\n    backend: redis\n    redis:\n      key_prefix: 'console-${randomBytes(8).toString("hex")}:'\n`:"";
  const runtimeConfig=runtimeRedis?`runtime_state:\n  backend: redis\n  fallback_to_memory: false\n  redis:\n    key_prefix: 'phase3-${randomBytes(8).toString("hex")}:'\n`:"";
  writeFileSync(config, `host: 127.0.0.1\nport: ${new URL(base).port}\njwt_secret: '${jwtRoot}'\ndb_url: '${dbPath}'\nmanager_auth:\n  browser_origin: '${base}'\nsecret_encryption:\n  encryption_key: '${encryptionKey}'\n${prometheus ? "prometheus:\n  enabled: true\n" : ""}${redisConfig}${runtimeConfig}`, { mode: 0o600 });
  const env = { ...process.env, CYDER_DATA_DIR: dataDir, CYDER_CONFIG_PATH: config, CYDER_MANAGER_AUTH_BROWSER_ORIGIN: base };
  for (const key of ["CYDER_HOST", "CYDER_PORT", "CYDER_BASE_PATH"]) delete env[key];
  let clockFile = null;
  if (controlledClock) {
    assert.equal(process.platform, "linux", "the controlled process clock requires Linux");
    const library = join(temporary, "pre1-clock.so"); clockFile = join(temporary, "clock-offset-ms");
    const result = spawnSync("cc", ["-shared", "-fPIC", "-Wall", "-Wextra", "-Werror", "-O2", "-o", library, join(root, "front/tests/browser/fixtures/pre1Clock.c")], { encoding: "utf8", timeout: 30_000 });
    assert.equal(result.status, 0, `controlled clock build: ${result.stderr}`);
    writeFileSync(clockFile, "-86400000\n", { mode: 0o600 });
    env.LD_PRELOAD = library; env.PRE1_TEST_CLOCK_OFFSET_FILE = clockFile;
  }
  let serverLog = "", server;
  function startServer() {
    server = spawn(binary, ["serve"], { cwd: temporary, env, stdio: ["ignore", "pipe", "pipe"] });
    for (const stream of [server.stdout, server.stderr]) stream.on("data", (chunk) => { serverLog += chunk.toString(); });
  }
  async function stopServer() {
    if (server.exitCode !== null) return;
    const exited = new Promise((yes) => server.once("exit", yes));
    server.kill("SIGTERM"); await Promise.race([exited, delay(20_000)]);
    if (server.exitCode === null) { server.kill("SIGKILL"); await exited; }
  }
  startServer();
  let chrome; const tabs = [];
  async function close() { for (const tab of tabs) tab.close(); chrome?.kill("SIGTERM"); await stopServer(); writeFileSync(join(artifactDir, "server.log"), serverLog, { mode: 0o600 }); }
  try {
    await wait(async () => { if (server.exitCode !== null) throw new Error(`product exited: ${server.exitCode}`); try { return (await fetch(base + "/api/ready")).status === 200; } catch { return false; } }, "production readiness", 60_000);
    const debugPort = await freePort();
    chrome = spawn(process.env.CHROME_BIN || "/usr/bin/google-chrome", ["--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--disable-background-networking", "--no-first-run", "--no-default-browser-check", `--remote-debugging-port=${debugPort}`, `--user-data-dir=${join(temporary, "chrome")}`, "--lang=en-US", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
    let version;
    await wait(async () => { try { version = await (await fetch(`http://127.0.0.1:${debugPort}/json/version`)).json(); return !!version.webSocketDebuggerUrl; } catch { return false; } }, "Chrome startup");
    const browser = new Cdp(version.webSocketDebuggerUrl, base, artifactDir);
    tabs.push(browser);
    await browser.send("Browser.grantPermissions", { origin: base, permissions: ["clipboardReadWrite", "clipboardSanitizedWrite"] });
    async function tab() { const target = await (await fetch(`http://127.0.0.1:${debugPort}/json/new?about:blank`, { method: "PUT" })).json(); const result = new Cdp(target.webSocketDebuggerUrl, base, artifactDir); for (const method of ["Page.enable", "Runtime.enable", "Network.enable"]) await result.send(method); tabs.push(result); return result; }
    async function api(method, path, body, access, extraHeaders = {}) {
      const response = await fetch(base + path, { method, headers: { Origin: base, "Sec-Fetch-Site": "same-origin", "X-Cyder-Auth": "1", ...(body === undefined ? {} : { "Content-Type": "application/json" }), ...(access ? { Authorization: `Bearer ${access}` } : {}), ...extraHeaders }, body: body === undefined ? undefined : JSON.stringify(body) });
      const payload = await response.text();
      assert.ok(payload.length > 0, `${method} ${path}: empty HTTP ${response.status}`);
      const envelope = JSON.parse(payload); return { status: response.status, data: envelope.data, code: envelope.code, error: envelope.error };
    }
    const ok = (response, label) => { assert.equal(response.status, 200, `${label}: status ${response.status}, code ${response.code}`); return response.data; };
    return { base, temporary, artifactDir, dbPath, cutoverSessions, recordSamples, tab, api, ok, close, version: version.Browser, log: () => serverLog,
      async restart() {
        await stopServer(); startServer();
        await wait(async () => { if (server.exitCode !== null) throw new Error(`restarted product exited: ${server.exitCode}`); try { return (await fetch(base + "/api/ready")).status === 200; } catch { return false; } }, "production restart readiness", 60_000);
      },
      advanceToRealTime() { assert.ok(clockFile); writeFileSync(clockFile, "0\n", { mode: 0o600 }); } };
  } catch (error) { await close(); throw error; }
}

// The source disables automatic FX before product startup; tests use only this manual fact.
export async function initializeFx(app, access) {
  const state = app.ok(await app.api("GET", "/api/admin/fx-rates/status", undefined, access), "FX status");
  assert.equal(state.automatic_enabled, false);
  if (state.current_fact_id !== null) return state;
  return app.ok(await app.api("POST", "/api/admin/fx-rates/manual", {
    expected_revision: state.revision, expected_fact_id: state.current_fact_id,
    rate_picos: "7000000000000", reason: "Synthetic loopback browser FX",
  }, access), "manual browser FX").status;
}

export async function createCurrentRateCard(app, access, input) {
  const clock=()=>app.api("GET","/api/admin/fx-rates/current",undefined,access).then(result=>app.ok(result,"server clock").as_of);
  const effective=await clock()+1000;
  const card=app.ok(await app.api("POST","/api/admin/rate-card",{...input,effective_from:effective},access),input.name);
  await wait(async()=>await clock()>=effective,"published price effective time");
  return card;
}
