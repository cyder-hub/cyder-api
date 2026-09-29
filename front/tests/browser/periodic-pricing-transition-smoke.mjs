#!/usr/bin/env node
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, extname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const browserRoot = dirname(fileURLToPath(import.meta.url));
const frontRoot = resolve(browserRoot, "../..");
const temporaryRoot = mkdtempSync(join(tmpdir(), "cyder-periodic-editor-smoke-"));
const distRoot = join(temporaryRoot, "dist");
const appDistRoot = join(frontRoot, "dist");
const chromeProfile = join(temporaryRoot, "chrome-profile");
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const mime = new Map([[".html", "text/html"], [".js", "text/javascript"], [".css", "text/css"], [".svg", "image/svg+xml"], [".woff2", "font/woff2"]]);
const build = spawnSync("rtk", ["npm", "--prefix", frontRoot, "exec", "--", "vite", "build", "--config", "tests/browser/fixtures/periodic-pricing-editor.config.ts"], {
  cwd: frontRoot,
  env: { ...process.env, CYDER_SCHEDULE_SMOKE_OUT_DIR: distRoot },
  encoding: "utf8",
  timeout: 120_000,
});
assert.equal(build.status, 0, `component fixture build failed:\n${build.stdout}\n${build.stderr}`);
statSync(join(distRoot, "index.html"));
statSync(join(appDistRoot, "index.html"));

let fixtureSchedule = null;
let nextVersionId = 902;
let forceConflictOnce = true;
let failNextList = false;
const apiActions = [];
const rateProfile = (amount) => ({
  tier_basis: null,
  base: { min_basis_quantity: 0, items: [{ selector: { kind: "REQUEST_COUNT" }, unit_price: { mode: "FLAT", amount_picos: amount, pricing_quantity: 1 }, charge_trigger: "UPSTREAM_SUCCESS" }] },
  tiers: [],
});
const legacyCard = {
  id: 100, name: "Legacy scheduled card", description: "Price preservation fixture", scene: "CONVERSATION", currency_code: "USD", revision: 0, archived_at: null,
  versions: [{ id: 1001, version_no: 1, effective_from: Date.now() - 86_400_000, pricing_schema_version: 2, pricing: {
    standard: null, scheduled: { default_profile: rateProfile(3_000_000_000_000), alternate_profile: rateProfile(1_000_000_000_000), timezone: "Asia/Shanghai", windows: [{ day_selector: { kind: "WEEKDAYS" }, start_minute: 540, end_minute: 720 }] },
  }, payload_hash: "fixture-v2", cancelled_at: null, cancellation_reason: null, created_at: Date.now() - 86_400_000 }],
};
const retainedLegacyVersion = JSON.stringify(legacyCard.versions[0]);
let newRateCard = null;
let legacyCheckMode = "blocked";
let legacyCheckCalls = 0;
function legacyDetail(versionId, classification, archived = null) {
  return { rate_card_id: 100, rate_card_name: "Legacy scheduled card", rate_card_archived_at: archived,
    version_id: versionId, version_no: versionId, effective_from: Date.now() - 1_000, cancelled_at: classification === "CANCELLED" ? Date.now() - 500 : null,
    classification, bound_model_ids: versionId % 2 ? [] : [10], bound_model_count: versionId % 2 ? 0 : 1, rate_card_link: "/rate-card/edit/100" };
}
function legacyCheckResponse() {
  const historical = Array.from({ length: 20 }, (_, index) => legacyDetail(2000 + index, "HISTORICAL", index === 0 ? Date.now() - 1_000 : null));
  const variants = {
    blocked: { counts: { current: 1, future: 1, historical: 20, cancelled: 1 }, blocking_count: 2, configuration_transition_ready: false, details: [legacyDetail(1001, "CURRENT"), legacyDetail(1002, "FUTURE"), ...historical, legacyDetail(3001, "CANCELLED")] },
    historical: { counts: { current: 0, future: 0, historical: 1, cancelled: 0 }, blocking_count: 0, configuration_transition_ready: true, details: [legacyDetail(1001, "HISTORICAL", Date.now() - 1_000)] },
    future: { counts: { current: 0, future: 1, historical: 0, cancelled: 0 }, blocking_count: 1, configuration_transition_ready: false, details: [legacyDetail(1002, "FUTURE")] },
    plain: { counts: { current: 0, future: 0, historical: 0, cancelled: 0 }, blocking_count: 0, configuration_transition_ready: true, details: [] },
  };
  const value = variants[legacyCheckMode];
  return { checked_at: 1_780_000_000_000 + legacyCheckCalls, scan_complete: true, rate_card_count: 3, version_count: 6, legacy_version_count: value.details.length, ...value };
}
function json(response, status, value) {
  response.writeHead(status, { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" });
  response.end(JSON.stringify(status < 400 ? { code: 0, data: value } : value));
}
function hydrateSchedule() {
  if (!fixtureSchedule) return null;
  const current = fixtureSchedule.versions.filter((version) => version.cancelled_at === null && version.effective_from <= Date.now()).sort((a, b) => b.effective_from - a.effective_from)[0];
  // This UI fixture predates the one-future-slot server invariant. Expose the
  // just-published version as the cancel target for its historical scenario.
  const future = fixtureSchedule.versions.filter((version) => version.cancelled_at === null && version.effective_from > Date.now()).sort((a, b) => b.effective_from - a.effective_from)[0];
  return { ...fixtureSchedule, effective_version_id: current?.id ?? null, future_version_id: future?.id ?? null, current_version_id: fixtureSchedule.versions.at(-1)?.id ?? null };
}
const server = createServer(async (request, response) => {
  const pathname = decodeURIComponent(new URL(request.url ?? "/", "http://127.0.0.1").pathname);
  if (pathname.startsWith("/api/")) {
    const body = request.method === "POST" || request.method === "PUT" ? JSON.parse((await Array.fromAsync(request, (chunk) => chunk.toString())).join("") || "{}") : null;
    apiActions.push({ method: request.method, path: pathname, body });
    if (pathname === "/api/auth/bootstrap/status") return json(response, 200, { initialized: true });
    if (pathname === "/api/auth/access") return json(response, 200, { access_token: "pricing-smoke-access", subject: { user_id: 1, username: "admin", nickname: "Administrator", role: "admin", is_enabled: true } });
    if (pathname === "/api/admin/pricing-schedule/list") {
      if (failNextList) { failNextList = false; return json(response, 500, { code: 1500, msg: "temporary list failure" }); }
      const params = new URL(request.url, "http://127.0.0.1").searchParams;
      const items = fixtureSchedule && (params.get("include_archived") !== "false" || fixtureSchedule.archived_at === null) && (!params.get("name") || fixtureSchedule.name.toLowerCase().includes(params.get("name").toLowerCase())) ? [hydrateSchedule()] : [];
      return json(response, 200, { page: Number(params.get("page") ?? 1), page_size: 20, total: items.length, items });
    }
    if (pathname === "/api/admin/rate-card/list" && request.method === "GET") return json(response, 200, [legacyCard]);
    if (pathname === "/api/admin/rate-card/legacy-schedule-check" && request.method === "GET") {
      legacyCheckCalls++;
      if (legacyCheckMode === "failure") { await delay(150); return json(response, 503, { code: 1503, msg: "legacy scan unavailable" }); }
      return json(response, 200, legacyCheckResponse());
    }
    if (pathname === "/api/admin/rate-card" && request.method === "POST") {
      if (body.pricing_schema_version !== 3 || !body.pricing?.standard || body.pricing?.scheduled !== null)
        return json(response, 400, { code: 1001, msg: "new Rate Cards must write V3" });
      newRateCard = { id: 101, name: body.name, description: body.description, scene: body.scene, currency_code: body.currency_code, revision: 0, archived_at: null,
        versions: [{ id: 1011, version_no: 1, effective_from: body.effective_from, pricing_schema_version: 3, pricing: body.pricing, payload_hash: "new-v3", cancelled_at: null, cancellation_reason: null, created_at: Date.now() }] };
      return json(response, 200, newRateCard);
    }
    if (pathname === "/api/admin/rate-card/100" && request.method === "GET") return json(response, 200, legacyCard);
    if (pathname === "/api/admin/rate-card/101" && request.method === "GET") return json(response, 200, newRateCard);
    if (pathname === "/api/admin/rate-card/100/version" && request.method === "POST") {
      if (body.pricing_schema_version !== 3 || body.pricing?.scheduled?.schedule_id !== 900 || body.expected_revision !== legacyCard.revision)
        return json(response, 400, { code: 1001, msg: "V3 schedule reference and revision are required" });
      legacyCard.versions.push({ id: 1002, version_no: 2, effective_from: body.effective_from, pricing_schema_version: 3, pricing: body.pricing, payload_hash: "fixture-v3", cancelled_at: null, cancellation_reason: null, created_at: Date.now() });
      legacyCard.revision++;
      return json(response, 200, legacyCard);
    }
    if (pathname === "/api/admin/pricing-schedule/" && request.method === "POST") {
      fixtureSchedule = {
        id: 900, name_key: body.name_key, name: body.name, description: body.description, revision: 0,
        archived_at: null, created_at: Date.now(), updated_at: Date.now(),
        versions: [{ id: 901, version_no: 1, effective_from: body.effective_from, created_at: Date.now(), cancelled_at: null, cancellation_reason: null, schema_version: 1, payload_sha256: "fixture-v1", payload: body.payload }],
        referencing_rate_cards: [
          { rate_card_id: 10, rate_card_name: "Active card", rate_card_archived_at: null, version_id: 110, version_no: 2, effective_from: 1, cancelled_at: null, phase: "CURRENT" },
          { rate_card_id: 10, rate_card_name: "Active card", rate_card_archived_at: null, version_id: 109, version_no: 1, effective_from: 0, cancelled_at: null, phase: "HISTORICAL" },
        ], current_reference_count: 1, future_reference_count: 0,
      };
      return json(response, 200, hydrateSchedule());
    }
    if (pathname === "/api/admin/pricing-schedule/preview" && request.method === "POST") {
      return json(response, 200, { schedule_id: body.version_id ? 900 : null, version_id: body.version_id ?? null, pricing_at: body.pricing_at, timezone: "UTC", local_date: "2026-12-31", local_datetime: "2026-12-31 10:00", matched: true, reason: "INCLUDED_DATE", rule_keys: ["rule_1"] });
    }
    if (pathname === "/api/admin/pricing-schedule/900" && request.method === "GET") return json(response, 200, hydrateSchedule());
    if (pathname === "/api/admin/pricing-schedule/900" && request.method === "PUT") {
      if (body.expected_revision !== fixtureSchedule.revision) return json(response, 409, { code: 1217, symbol: "PRICING_SCHEDULE_REVISION_CONFLICT", msg: "pricing schedule revision changed" });
      Object.assign(fixtureSchedule, { name_key: body.name_key, name: body.name, description: body.description, revision: fixtureSchedule.revision + 1, updated_at: Date.now(), archived_at: body.archive ? Date.now() : fixtureSchedule.archived_at });
      return json(response, 200, hydrateSchedule());
    }
    if (pathname === "/api/admin/pricing-schedule/900/version" && request.method === "POST") {
      if (forceConflictOnce) { forceConflictOnce = false; fixtureSchedule.revision++; return json(response, 409, { code: 1217, symbol: "PRICING_SCHEDULE_REVISION_CONFLICT", msg: "pricing schedule revision changed" }); }
      if (body.expected_revision !== fixtureSchedule.revision) return json(response, 409, { code: 1217, symbol: "PRICING_SCHEDULE_REVISION_CONFLICT", msg: "pricing schedule revision changed" });
      fixtureSchedule.versions.push({ id: nextVersionId++, version_no: fixtureSchedule.versions.length + 1, effective_from: body.effective_from, created_at: Date.now(), cancelled_at: null, cancellation_reason: null, schema_version: 1, payload_sha256: "fixture-v2", payload: body.payload });
      fixtureSchedule.revision++; return json(response, 200, hydrateSchedule());
    }
    if (pathname === "/api/admin/pricing-schedule/900/version/902/cancel" && request.method === "POST") {
      if (body.expected_revision !== fixtureSchedule.revision) return json(response, 409, { code: 1217, symbol: "PRICING_SCHEDULE_REVISION_CONFLICT", msg: "pricing schedule revision changed" });
      Object.assign(fixtureSchedule.versions[1], { cancelled_at: Date.now(), cancellation_reason: body.reason }); fixtureSchedule.revision++;
      return json(response, 200, hydrateSchedule());
    }
    return json(response, 200, []);
  }
  const isApp = pathname.startsWith("/app");
  const staticRoot = isApp ? appDistRoot : distRoot;
  const relative = isApp ? pathname.slice("/app".length) : pathname;
  let path = resolve(staticRoot, `.${relative === "/" || !relative ? "/index.html" : relative}`);
  if (!path.startsWith(`${staticRoot}${sep}`)) { response.writeHead(403); response.end(); return; }
  try {
    const bytes = readFileSync(path);
    response.writeHead(200, { "content-type": `${mime.get(extname(path)) ?? "application/octet-stream"}; charset=utf-8`, "cache-control": "no-store" });
    response.end(bytes);
  } catch {
    if (isApp && !relative.startsWith("/assets/")) path = join(staticRoot, "index.html");
    else { response.writeHead(404); response.end(); return; }
    response.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" }); response.end(readFileSync(path));
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const appPort = server.address().port;
const probe = createServer();
await new Promise((done) => probe.listen(0, "127.0.0.1", done));
const debugPort = probe.address().port;
await new Promise((done) => probe.close(done));
const chrome = spawn(chromeBinary, [
  "--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run", "--no-default-browser-check",
  `--remote-debugging-port=${debugPort}`, "--remote-debugging-address=127.0.0.1", `--user-data-dir=${chromeProfile}`,
  "--lang=en-US", "--window-size=1280,900", "about:blank",
], { stdio: ["ignore", "ignore", "pipe"] });
let chromeStderr = "";
chrome.stderr.on("data", (chunk) => { chromeStderr += chunk.toString(); });
const delay = (ms) => new Promise((done) => setTimeout(done, ms));
class Cdp {
  constructor(url) {
    this.ws = new WebSocket(url); this.id = 0; this.pending = new Map();
    this.ready = new Promise((resolveReady, rejectReady) => { this.ws.onopen = resolveReady; this.ws.onerror = rejectReady; });
    this.ws.onmessage = (event) => { const message = JSON.parse(event.data); const pending = this.pending.get(message.id); if (!pending) return; this.pending.delete(message.id); message.error ? pending.reject(new Error(message.error.message)) : pending.resolve(message.result); };
  }
  async send(method, params = {}) { await this.ready; const id = ++this.id; const result = new Promise((resolveResult, rejectResult) => this.pending.set(id, { resolve: resolveResult, reject: rejectResult })); this.ws.send(JSON.stringify({ id, method, params })); return result; }
  close() { this.ws.close(); }
}
async function debugJson(path, init) {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) { try { const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init); if (response.ok) return response.json(); } catch { /* Chrome starting. */ } await delay(100); }
  throw new Error(`Chrome debugging endpoint did not start: ${chromeStderr.slice(-1500)}`);
}
let cdp;
try {
  await debugJson("/json/version");
  const target = await debugJson(`/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/`)}`, { method: "PUT" });
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await cdp.send("Page.enable"); await cdp.send("Runtime.enable");
  await cdp.send("Emulation.setTimezoneOverride", { timezoneId: "America/Los_Angeles" });
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/` });
  async function evaluate(expression) {
    const result = await cdp.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
    return result.result.value;
  }
  async function waitFor(expression, label) {
    const deadline = Date.now() + 10_000;
    while (Date.now() < deadline) { if (await evaluate(expression)) return; await delay(100); }
    throw new Error(`Timed out waiting for ${label}; body: ${String(await evaluate("document.body?.innerText")).slice(0, 1800)}`);
  }
  await waitFor("Boolean(document.querySelector('[data-schedule-editor]'))", "editor mount");
  assert.equal(await evaluate("document.querySelector('[data-schedule-preview]')?.innerText.includes('2026-12-31 10:00')"), true);
  assert.equal(await evaluate("document.querySelector('[data-schedule-preview]')?.innerText.includes('Draft')"), true);
  assert.equal(await evaluate("(() => { const buttons=[...document.querySelectorAll('[data-schedule-editor] button')].filter(b=>b.textContent.trim()==='Select dates'); buttons[1]?.click(); return buttons.length; })()"), 2);
  await waitFor("Boolean(document.querySelector('[data-slot=popover-content][data-state=open]'))", "include date calendar");
  async function showMonth(year, month) {
    assert.equal(await evaluate(`(() => { const yearSelect=document.querySelectorAll('[data-slot=native-select]')[1]; yearSelect.value=${JSON.stringify(String(year))}; yearSelect.dispatchEvent(new Event('change',{bubbles:true})); return yearSelect.value; })()`), String(year));
    await waitFor(`document.querySelectorAll('[data-slot=native-select]')[1]?.value === ${JSON.stringify(String(year))}`, `calendar year ${year}`);
    assert.equal(await evaluate(`(() => { const monthSelect=document.querySelectorAll('[data-slot=native-select]')[0]; monthSelect.value=${JSON.stringify(String(month))}; monthSelect.dispatchEvent(new Event('change',{bubbles:true})); return monthSelect.value; })()`), String(month));
    await waitFor(`document.querySelector('[data-slot=calendar-cell-trigger][data-value=${JSON.stringify(`${year}-${String(month).padStart(2, "0")}-01`)}]') !== null`, `calendar month ${year}-${month}`);
  }
  async function clickDay(date) {
    assert.equal(await evaluate(`(() => { const cell=document.querySelector('[data-slot=calendar-cell-trigger][data-value=${JSON.stringify(date)}]'); if (!cell) return false; cell.click(); return true; })()`), true, `calendar cell ${date}`);
  }
  await showMonth(2026, 12);
  await clickDay("2026-12-31");
  await waitFor("window.__scheduleSmoke.draft.value.include_dates.some(item=>item.date==='2026-12-31')", "first included date");
  assert.equal(await evaluate("Boolean(document.querySelector('[data-slot=popover-content][data-state=open]'))"), true, "multi-select keeps Popover open");
  await showMonth(2027, 1);
  await clickDay("2027-01-01");
  await waitFor("window.__scheduleSmoke.draft.value.include_dates.length === 2", "cross-year included date");
  assert.deepEqual(await evaluate("window.__scheduleSmoke.draft.value.include_dates.map(item=>item.date)"), ["2026-12-31", "2027-01-01"]);
  assert.equal(await evaluate("document.body.innerText.includes('2027-01-01 Fri')"), true, "full-year weekday label is stable in another browser timezone");
  await clickDay("2027-01-01");
  await waitFor("window.__scheduleSmoke.draft.value.include_dates.length === 1", "repeat click cancels date");
  await clickDay("2027-01-01");
  await waitFor("window.__scheduleSmoke.draft.value.include_dates.length === 2", "repeat click reselects date");
  assert.equal(await evaluate("(() => { const button=[...document.querySelectorAll('[data-slot=popover-content] button')].find(node=>node.textContent.trim()==='Done'); button?.click(); return Boolean(button); })()"), true);
  await waitFor("!document.querySelector('[data-slot=popover-content][data-state=open]')", "calendar done closes Popover");
  assert.equal(await evaluate(`(() => { const button=document.querySelector('button[aria-label="Remove 2027-01-01"]'); button?.focus(); return document.activeElement===button; })()`), true);
  await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
  await cdp.send("Input.dispatchKeyEvent", { type: "char", key: "Enter", code: "Enter", text: "\r", windowsVirtualKeyCode: 13 });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
  await waitFor("window.__scheduleSmoke.draft.value.include_dates.length === 1", "keyboard tag deletion");
  assert.equal(await evaluate("(() => { const buttons=[...document.querySelectorAll('[data-schedule-editor] button')].filter(b=>b.textContent.trim()==='Select dates'); buttons[1]?.click(); return buttons.length; })()"), 2);
  await waitFor("Boolean(document.querySelector('[data-slot=popover-content][data-state=open]'))", "include calendar reopened");
  await showMonth(2028, 2);
  assert.equal(await evaluate(`(() => { const cell=document.querySelector('[data-slot=calendar-cell-trigger][data-value="2028-02-29"]'); cell?.focus(); return document.activeElement===cell; })()`), true);
  await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
  await waitFor("window.__scheduleSmoke.draft.value.include_dates.some(item=>item.date==='2028-02-29')", "keyboard calendar selection");
  assert.equal(await evaluate("(() => { const button=[...document.querySelectorAll('[data-slot=popover-content] button')].find(node=>node.textContent.trim()==='Done'); button?.click(); return Boolean(button); })()"), true);
  await waitFor("!document.querySelector('[data-slot=popover-content][data-state=open]')", "calendar done closes Popover");
  assert.equal(await evaluate("(() => { const buttons=[...document.querySelectorAll('[data-schedule-editor] button')].filter(b=>b.textContent.trim()==='Select dates'); buttons[0]?.click(); return buttons.length; })()"), 2);
  await waitFor("Boolean(document.querySelector('[data-slot=popover-content][data-state=open]'))", "exclude calendar");
  await showMonth(2026, 12);
  await clickDay("2026-12-31");
  await waitFor("window.__scheduleSmoke.draft.value.exclude_dates.includes('2026-12-31')", "exclude date selection");
  assert.equal(await evaluate("document.body.innerText.includes('Excluded date takes precedence.')"), true);
  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 375, height: 812, deviceScaleFactor: 1, mobile: true });
  assert.equal(await evaluate("document.documentElement.scrollWidth <= innerWidth + 1"), true, "mobile editor has no horizontal overflow");
  assert.equal(await evaluate("(() => { const popup=document.querySelector('[data-slot=popover-content][data-state=open]'); const rect=popup?.getBoundingClientRect(); return !!rect && rect.left>=-1 && rect.right<=innerWidth+1; })()"), true, "mobile calendar fits viewport");
  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/app/admin/pricing-schedule` });
  await waitFor("document.body?.innerText.includes('Pricing Schedules')", "pricing schedule management page");
  await waitFor("document.body?.innerText.includes('No schedules match these filters.')", "schedule list empty state");
  async function clickButton(label, scope = "document", last = false) {
    assert.equal(await evaluate(`(() => { const root=${scope}; const buttons=[...root.querySelectorAll('button')].filter(node=>node.textContent.trim()===${JSON.stringify(label)}); const button=buttons[${last ? "buttons.length - 1" : "0"}]; button?.click(); return !!button; })()`), true, `button ${label} should exist`);
  }
  async function fill(selector, value, last = false) {
    assert.equal(await evaluate(`(() => { const inputs=[...document.querySelectorAll(${JSON.stringify(selector)})]; const input=inputs[${last ? "inputs.length - 1" : "0"}]; if (!input) return false; const setter=Object.getOwnPropertyDescriptor(input instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype,'value').set; setter.call(input,${JSON.stringify(value)}); input.dispatchEvent(new Event('input',{bubbles:true})); return true; })()`), true, `input ${selector} should exist`);
  }
  await clickButton("Create schedule");
  await waitFor("location.pathname.endsWith('/pricing-schedule/new') && Boolean(document.querySelector('[data-schedule-editor]'))", "new schedule page");
  await fill("#schedule-name-key", "operations-schedule");
  await fill("#schedule-name", "Operations schedule");
  await fill("#rule-name-0", "Business hours");
  await fill("#schedule-preview-at", "2026-12-31T10:00");
  await clickButton("Check match");
  await waitFor("Boolean(document.querySelector('[data-schedule-preview]'))", "draft preview result");
  assert.equal(apiActions.some((action) => action.path === "/api/admin/pricing-schedule/preview" && action.body?.payload?.rules?.length === 1), true);
  await clickButton("Create schedule");
  await waitFor("location.pathname.endsWith('/pricing-schedule/900/edit')", "created schedule detail");
  assert.equal(fixtureSchedule?.versions.length, 1);
  await waitFor("document.body?.innerText.includes('Rate Card references')", "reference overview");
  assert.equal(await evaluate("document.body.innerText.includes('Historical · 1')"), true, "historical reference remains visible");
  await clickButton("Publish new version");
  await waitFor("Boolean(document.querySelector('[data-schedule-version-editor]'))", "version draft editor");
  await fill("#schedule-version-effective", "2027-01-01T10:00");
  await clickButton("Add interval", "document.querySelector('[data-schedule-version-editor]')");
  await waitFor("document.querySelectorAll('[data-schedule-version-editor] input[aria-label=\"Start time\"]').length === 2", "second interval");
  await fill("[data-schedule-version-editor] input[aria-label='Start time']", "18:00", true);
  await fill("[data-schedule-version-editor] input[aria-label='End time']", "20:00", true);
  await clickButton("Publish new version", "document.querySelector('[data-schedule-version-editor]')");
  await waitFor("document.body?.innerText.includes('Your draft is preserved')", "CAS conflict guidance");
  assert.equal(await evaluate("document.querySelectorAll('[data-schedule-version-editor] input[aria-label=\"Start time\"]')[1]?.value"), "18:00", "CAS conflict preserves draft intervals");
  await clickButton("Refresh revision");
  await waitFor("document.body?.innerText.includes('Revision 1')", "refreshed revision");
  assert.equal(await evaluate("document.querySelectorAll('[data-schedule-version-editor] input[aria-label=\"Start time\"]')[1]?.value"), "18:00", "revision refresh preserves draft");
  await clickButton("Publish new version", "document.querySelector('[data-schedule-version-editor]')");
  await waitFor("!document.querySelector('[data-schedule-version-editor]') && document.querySelectorAll('[data-schedule-version]').length === 2", "published future version");
  assert.equal(fixtureSchedule.versions[1].payload.rules[0].intervals.length, 2);
  await clickButton("Preview version", "document.querySelector('[data-schedule-version=\"902\"]')");
  await waitFor("Boolean(document.querySelector('[data-version-preview]'))", "version preview result");
  assert.equal(await evaluate("document.querySelector('[data-version-preview]')?.textContent.includes('Version #2')"), true);
  await clickButton("Cancel future version", "document.querySelector('[data-schedule-version=\"902\"]')");
  await waitFor("Boolean(document.querySelector('[role=alertdialog]'))", "cancel confirmation");
  await clickButton("Cancel future version", "document.querySelector('[role=alertdialog]')");
  await waitFor("document.querySelector('[data-schedule-version=\"902\"]')?.textContent.includes('Cancelled')", "future version cancellation");
  assert.equal(fixtureSchedule.versions[1].cancelled_at !== null, true);
  assert.equal(apiActions.some((action) => action.path === "/api/admin/pricing-schedule/preview" && action.body?.version_id === 902), true);
  await fill("#schedule-meta-name", "Renamed operations schedule");
  await clickButton("Save details");
  await waitFor("document.querySelector('#schedule-meta-name')?.value==='Renamed operations schedule' && document.body?.innerText.includes('Revision 4')", "renamed schedule metadata");
  assert.equal(fixtureSchedule.name, "Renamed operations schedule");
  await clickButton("Archive");
  await waitFor("Boolean(document.querySelector('[role=alertdialog]'))", "archive confirmation");
  await clickButton("Archive", "document.querySelector('[role=alertdialog]')");
  await waitFor("document.body?.innerText.includes('Archived')", "archived schedule");
  assert.equal(fixtureSchedule.archived_at !== null, true);
  assert.equal(await evaluate("[...document.querySelectorAll('button')].some(button=>button.textContent.trim()==='Publish new version')"), false, "archive prevents publication");
  assert.equal(await evaluate("document.body.innerText.includes('Active card')"), true, "archive retains Rate Card references");
  failNextList = true;
  await clickButton("Back");
  await waitFor("document.body?.innerText.includes('Request failed with status code 500')", "schedule list failure state");
  await clickButton("Retry");
  await waitFor("document.body?.innerText.includes('Renamed operations schedule')", "schedule list retry");
  assert.equal(await evaluate("document.body.innerText.includes('Archived')"), true);
  fixtureSchedule.archived_at = null;
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/app/admin/rate-card/edit/100` });
  await waitFor("Boolean(document.querySelector('[data-rate-card-current] [data-rate-card-version-preview]'))", "legacy Rate Card detail");
  assert.equal(await evaluate("document.body.innerText.includes('Legacy inline conditions are historical and read only.')"), true);
  await clickButton("Use as starting point", "document.querySelector('[data-rate-card-current]')");
  await waitFor("Boolean(document.querySelector('[data-rate-card-editor]'))", "Rate Card V3 version editor");
  assert.equal(await evaluate("document.body.innerText.includes('This version uses legacy inline conditions.')"), true);
  assert.equal(await evaluate("!document.querySelector('#rate-card-timezone') && !document.body.innerText.includes('Custom days')"), true);
  await clickButton("Create Version", "document", true);
  await waitFor("document.body.innerText.includes('Select a shared schedule before publishing scheduled prices.')", "missing schedule validation");
  assert.equal(apiActions.some((action) => action.path === "/api/admin/rate-card/100/version"), false, "missing schedule blocks the POST");
  await waitFor("[...document.querySelectorAll('[data-rate-card-schedule-picker] button')].some(button=>button.textContent.includes('Renamed operations schedule'))", "schedule search result");
  assert.equal(await evaluate("(() => { const button=[...document.querySelectorAll('[data-rate-card-schedule-picker] button')].find(node=>node.textContent.includes('Renamed operations schedule')); button?.click(); return !!button; })()"), true);
  await waitFor("document.querySelector('[data-rate-card-schedule-picker]')?.textContent.includes('Manage schedule')", "selected schedule summary");
  await clickButton("Create Version", "document", true);
  const versionDeadline = Date.now() + 10_000;
  while (Date.now() < versionDeadline && legacyCard.revision !== 1) await delay(100);
  assert.equal(legacyCard.revision, 1, `Rate Card save did not complete: ${await evaluate("document.body.innerText.slice(-1600)")}`);
  assert.equal(JSON.stringify(legacyCard.versions[0]), retainedLegacyVersion, "legacy version stays byte-for-byte unchanged");
  assert.equal(legacyCard.versions[1].pricing_schema_version, 3);
  assert.equal(legacyCard.versions[1].pricing.scheduled.schedule_id, 900);
  assert.equal(legacyCard.versions[1].pricing.scheduled.default_profile.base.items[0].unit_price.amount_picos, 3_000_000_000_000);
  assert.equal(legacyCard.versions[1].pricing.scheduled.alternate_profile.base.items[0].unit_price.amount_picos, 1_000_000_000_000);
  await waitFor("Boolean(document.querySelector('[data-rate-card-future]'))", "future V3 Rate Card timeline");
  await clickButton("View pricing", "document.querySelector('[data-rate-card-future]')");
  await waitFor("document.body.innerText.includes('Shared schedule #900')", "V3 schedule root link in read-only preview");
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/app/admin/rate-card/new` });
  await waitFor("Boolean(document.querySelector('[data-rate-card-editor]'))", "new Rate Card V3 editor");
  await fill("#rate-card-name", "New standard card");
  const filledAmounts = await evaluate(`(() => { const inputs=[...document.querySelectorAll('[data-rate-card-matrix] input[inputmode="decimal"]')]; const setter=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set; for (const input of inputs) { setter.call(input,'0.000000000001'); input.dispatchEvent(new Event('input',{bubbles:true})); } return inputs.length; })()`);
  assert.ok(filledAmounts >= 2, "standard price matrix exposes editable amounts");
  await clickButton("Create Rate Card");
  await waitFor("location.pathname.endsWith('/rate-card/edit/101')", "new V3 Rate Card detail");
  assert.equal(newRateCard.versions[0].pricing_schema_version, 3);
  assert.equal(newRateCard.versions[0].pricing.standard.base.items[0].unit_price.amount_picos, 1);
  await clickButton("Back");
  await waitFor("location.pathname === '/app/admin/rate-card'", "Rate Card fallback returns to list");
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/app/admin/rate-card/edit/100?returnRoute=RateCard&returnName=Legacy` });
  await waitFor("Boolean(document.querySelector('[data-rate-card-current]'))", "Rate Card return to filtered list");
  await clickButton("Back");
  await waitFor("location.pathname === '/app/admin/rate-card' && new URLSearchParams(location.search).get('name') === 'Legacy'", "Rate Card filter survives return");
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/app/admin/rate-card/edit/100?returnRoute=Model&returnEdit=10` });
  await waitFor("Boolean(document.querySelector('[data-rate-card-current]'))", "Rate Card return to model editor");
  await clickButton("Back");
  await waitFor("location.pathname === '/app/admin/model' && new URLSearchParams(location.search).get('edit') === '10'", "model editor return uses named route");
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/app/admin/rate-card` });
  await waitFor("[...document.querySelectorAll('button')].some(button=>button.textContent.trim()==='Legacy schedule check')", "Rate Card check entry");
  await clickButton("Legacy schedule check");
  await waitFor("Boolean(document.querySelector('[data-legacy-check-status]'))", "legacy check result");
  assert.equal(await evaluate("document.querySelector('[data-legacy-check-status]')?.textContent.includes('Legacy schedule still current or scheduled')"), true);
  assert.equal(await evaluate("document.body.innerText.includes('2 blocking versions')"), true);
  assert.equal(await evaluate(`Boolean(document.querySelector('a[href*="/rate-card/edit/100"]'))`), true, "card detail jump is present");
  const firstSnapshot = await evaluate("document.querySelector('[data-legacy-check-status]')?.textContent");
  await clickButton("Next");
  await waitFor("document.body.innerText.includes('2 / 2')", "local detail second page");
  assert.equal(await evaluate("document.querySelector('[data-legacy-check-status]')?.textContent"), firstSnapshot, "local pagination keeps one checked_at");
  legacyCheckMode = "historical";
  await clickButton("Run check");
  await waitFor("document.querySelector('[data-legacy-check-status]')?.textContent.includes('Configuration transition ready')", "historical-only readiness");
  assert.equal(await evaluate("document.body.innerText.includes('Historical')"), true);
  legacyCheckMode = "future";
  await clickButton("Run check");
  await waitFor("document.querySelector('[data-legacy-check-status]')?.textContent.includes('1 blocking versions')", "future legacy blocker");
  legacyCheckMode = "plain";
  await clickButton("Run check");
  await waitFor("document.body.innerText.includes('No legacy periodic versions were found.')", "ordinary V2 excluded from legacy blockers");
  assert.equal(await evaluate("document.querySelector('[data-legacy-check-status]')?.textContent.includes('Configuration transition ready')"), true);
  legacyCheckMode = "failure";
  await clickButton("Run check");
  assert.equal(await evaluate("Boolean(document.querySelector('[data-legacy-check-status]'))"), false, "a new check clears stale green immediately");
  await waitFor("document.body.innerText.includes('No current readiness conclusion is available.')", "failed scan state");
  assert.equal(await evaluate("Boolean(document.querySelector('[data-legacy-check-status]'))"), false, "failure does not retain old readiness");
  legacyCheckMode = "historical";
  await clickButton("Retry");
  await waitFor("document.querySelector('[data-legacy-check-status]')?.textContent.includes('Configuration transition ready')", "retry restored fresh result");
  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 375, height: 812, deviceScaleFactor: 1, mobile: true });
  assert.equal(await evaluate("document.documentElement.scrollWidth <= innerWidth + 1"), true, "mobile legacy check has no horizontal overflow");
  assert.equal(await evaluate(`Boolean(document.querySelector('article a[href*="/rate-card/edit/100"]'))`), true, "mobile detail card keeps Rate Card link");
  console.log(JSON.stringify({ passed: true, scope: "Task 10–13 / C4", checks: ["calendar multi-select, timezone, keyboard, mobile", "schedule Manager empty/error/create/preview/CAS/version/cancel/archive", "V2 Rate Card read-only and V2-to-V3 price-preserving conversion", "new standard Rate Card V3 pico precision", "legacy check entry, four classes, local snapshot pagination, archived/unbound details", "historical-only readiness, future blocker, ordinary V2 excluded, failure clears stale green"] }));
} catch (error) {
  console.error(error);
  console.error(chromeStderr.slice(-2000));
  process.exitCode = 1;
} finally {
  cdp?.close(); chrome.kill("SIGTERM");
  await new Promise((done) => server.close(done));
  rmSync(temporaryRoot, { recursive: true, force: true });
}
