import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHmac, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, symlinkSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { Cdp, delay, freePort, wait } from "./cdp.mjs";
export { delay, freePort, wait } from "./cdp.mjs";

export const root = resolve(fileURLToPath(new URL("../../../../", import.meta.url)));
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

function browserFixtureBinary(artifactDir) {
  if (process.env.CYDER_BROWSER_FIXTURE_BIN) return resolve(process.env.CYDER_BROWSER_FIXTURE_BIN);
  const build = spawnSync("cargo", ["test", "--locked", "-p", "cyder-api", "--features", "test-support", "--test", "management_http", "--no-run", "--message-format=json"], { cwd: root, encoding: "utf8", timeout: 300_000, maxBuffer: 16 * 1024 * 1024 });
  writeFileSync(join(artifactDir, "fixture-build.log"), build.stderr ?? "", { mode: 0o600 });
  assert.equal(build.status, 0, `native fixture compile failed; diagnostics: ${artifactDir}`);
  const executables = build.stdout.split("\n").filter(Boolean).map(line => JSON.parse(line)).filter(item => item.reason === "compiler-artifact" && item.target.name === "management_http" && item.executable).map(item => item.executable);
  assert.equal(executables.length, 1, "one current management HTTP test executable");
  return executables[0];
}

export async function productionConsole({ controlledClock = false } = {}) {
  const dist = join(root, "front/dist");
  assert.ok(existsSync(join(dist, "index.html")), "build production frontend before browser gate");
  const temporary = mkdtempSync(join(tmpdir(), "cyder-native-browser-"));
  const artifactDir = join(temporary, "artifacts"), dataDir = join(temporary, "data"), dbDir = join(dataDir, "db");
  for (const path of [artifactDir, dataDir, dbDir]) mkdirSync(path, { recursive: true, mode: 0o700 });
  symlinkSync(dist, join(temporary, "public"));
  const dbPath = join(dbDir, "test.sqlite"), base = `http://127.0.0.1:${await freePort()}`, config = join(temporary, "config.yaml");
  const binary = browserFixtureBinary(artifactDir);
  writeFileSync(config, `host: 127.0.0.1\nport: ${new URL(base).port}\njwt_secret: '${randomBytes(48).toString("base64")}'\ndb_url: '${dbPath}'\nmanager_auth:\n  browser_origin: '${base}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '${join(dataDir, "bodies")}'\nsecret_encryption:\n  encryption_key: '${randomBytes(32).toString("hex")}'\n`, { mode: 0o600 });
  const env = { PATH: process.env.PATH, LANG: "C.UTF-8", TZ: "UTC", CYDER_CONFIG_PATH: config };
  let clockFile = null;
  if (controlledClock) {
    assert.equal(process.platform, "linux", "isolated wall clock requires Linux");
    const library = join(temporary, "clock.so"); clockFile = join(temporary, "clock-offset-ms");
    const buildClock = spawnSync("cc", ["-shared", "-fPIC", "-Wall", "-Wextra", "-Werror", "-O2", "-o", library, join(root, "front/tests/browser/fixtures/clock.c")], { encoding: "utf8", timeout: 30_000 });
    assert.equal(buildClock.status, 0, "isolated clock library compile");
    writeFileSync(clockFile, "-86400000\n", { mode: 0o600 });
    env.LD_PRELOAD = library; env.CYDER_TEST_CLOCK_OFFSET_FILE = clockFile;
  }
  let serverLog = "", server;
  function startServer() {
    server = spawn(binary, ["--exact", "browser_fixture::serve", "--ignored", "--nocapture"], { cwd: temporary, env, stdio: ["ignore", "pipe", "pipe"] });
    for (const stream of [server.stdout, server.stderr]) stream.on("data", (chunk) => { serverLog += chunk.toString(); });
  }
  async function stopServer() {
    if (server.exitCode === null && server.signalCode === null) {
      const exited = new Promise((yes) => server.once("exit", yes));
      let timer;
      server.kill("SIGTERM"); await Promise.race([exited, new Promise(resolve => { timer = setTimeout(resolve, 20_000); })]);
      clearTimeout(timer);
      if (server.exitCode === null) { server.kill("SIGKILL"); await exited; }
    }
    assert.equal(server.exitCode, 0, "native fixture completed graceful persistence drain");
    assert.match(serverLog, /test browser_fixture::serve \.\.\. ok/);
  }
  startServer();
  let chrome; const tabs = [];
  async function close() {
    try {
    for (const tab of tabs) tab.close();
    if (chrome?.pid && chrome.exitCode === null && chrome.signalCode === null) {
      const exited = new Promise(resolve => chrome.once("exit", resolve));
      let timer;
      chrome.kill("SIGTERM");
      await Promise.race([exited, new Promise(resolve => { timer = setTimeout(resolve, 5000); })]);
      clearTimeout(timer);
      if (chrome.exitCode === null && chrome.signalCode === null) { chrome.kill("SIGKILL"); await exited; }
    }
    await stopServer();
    } finally {
    rmSync(join(temporary, "chrome"), { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); rmSync(config, { force: true });
    writeFileSync(join(artifactDir, "server.log"), serverLog, { mode: 0o600 });
    assert.ok(!chrome?.pid || chrome.exitCode !== null || chrome.signalCode !== null, "Chrome exited before profile removal");
    }
  }
  try {
    await wait(async () => { if (server.exitCode !== null) throw new Error(`native browser host exited: ${server.exitCode}`); try { return (await fetch(base + "/api/ready")).status === 200; } catch { return false; } }, "production readiness", 60_000);
    const debugPort = await freePort();
    chrome = spawn(process.env.CHROME_BIN || "/usr/bin/google-chrome", ["--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--disable-background-networking", "--no-first-run", "--no-default-browser-check", `--remote-debugging-port=${debugPort}`, `--user-data-dir=${join(temporary, "chrome")}`, "--lang=en-US", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
    let version;
    chrome.on("error", (error) => { serverLog += `Chrome startup: ${error.code}\n`; });
    await wait(async () => { try { version = await (await fetch(`http://127.0.0.1:${debugPort}/json/version`)).json(); return !!version.webSocketDebuggerUrl; } catch { return false; } }, "Chrome startup");
    const browser = new Cdp(version.webSocketDebuggerUrl, base, artifactDir);
    tabs.push(browser);
    await browser.send("Browser.grantPermissions", { origin: base, permissions: ["clipboardReadWrite", "clipboardSanitizedWrite"] });
    async function tab() { const target = await (await fetch(`http://127.0.0.1:${debugPort}/json/new?about:blank`, { method: "PUT" })).json(); const result = new Cdp(target.webSocketDebuggerUrl, base, artifactDir); for (const method of ["Page.enable", "Runtime.enable", "Network.enable"]) await result.send(method); tabs.push(result); return result; }
    async function api(method, path, body, access, extraHeaders = {}) {
      const response = await fetch(base + path, { signal: AbortSignal.timeout(30_000), method, headers: { Origin: base, "Sec-Fetch-Site": "same-origin", "X-Cyder-Auth": "1", ...(body === undefined ? {} : { "Content-Type": "application/json" }), ...(access ? { Authorization: `Bearer ${access}` } : {}), ...extraHeaders }, body: body === undefined ? undefined : JSON.stringify(body) });
      const payload = await response.text();
      assert.ok(payload.length > 0, `${method} ${path}: empty HTTP ${response.status}`);
      assert.ok((response.headers.get("content-type") ?? "").includes("json"), `${method} ${path}: expected API JSON, HTTP ${response.status}`);
      const envelope = JSON.parse(payload); return { status: response.status, data: envelope.data, code: envelope.code, error: envelope.error };
    }
    const ok = (response, label) => { assert.equal(response.status, 200, `${label}: status ${response.status}, code ${response.code}`); return response.data; };
    function seedRecords(input) {
      const path = join(dataDir, "browser-record-input.json"), samples = join(dataDir, "browser-record-samples.json");
      writeFileSync(path, JSON.stringify(input), { mode: 0o600 });
      try {
        const result = spawnSync(binary, ["--exact", "browser_fixture::seed_records", "--ignored", "--nocapture"], { cwd: temporary, env, encoding: "utf8", timeout: 30_000 });
        writeFileSync(join(artifactDir, "records-seed.log"), (result.stdout ?? "") + (result.stderr ?? ""), { mode: 0o600 });
        assert.equal(result.status, 0, `native observations seed; diagnostics: ${artifactDir}`);
        assert.match(result.stdout, /test browser_fixture::seed_records \.\.\. ok/);
        return JSON.parse(readFileSync(samples, "utf8"));
      } finally { rmSync(path, { force: true }); rmSync(samples, { force: true }); }
    }
    return { base, temporary, artifactDir, dbPath, tab, api, ok, close, seedRecords, version: version.Browser, log: () => serverLog,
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
