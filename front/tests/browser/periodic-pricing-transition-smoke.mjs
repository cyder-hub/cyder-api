#!/usr/bin/env node
// Current V4 UI, actual product routes/SQLite, and the retained calendar interaction fixture.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, extname, normalize } from "node:path";
import { productionConsole, root, wait } from "./helpers/productionConsole.mjs";
import { addPricingTier as addTier, createEmptyPricingV4Editor, buildPricingV4Payload } from "../../src/pages/rate-card/composables/pricingProfileV4Editor.ts";

const temporary = mkdtempSync(join(tmpdir(), "cyder-phase1-pricing-component-"));
const dist = join(temporary, "dist"), frontRoot = join(root, "front");
const build = spawnSync("rtk", ["npm", "--prefix", frontRoot, "exec", "--", "vite", "build", "--config", "tests/browser/fixtures/periodic-pricing-editor.config.ts"], { cwd: frontRoot, env: { ...process.env, CYDER_SCHEDULE_SMOKE_OUT_DIR: dist }, encoding: "utf8", timeout: 120000 });
assert.equal(build.status, 0, `calendar fixture build: ${build.stderr.slice(-800)}`);
const mime = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml" };
const staticServer = createServer((request, response) => {
  const path = new URL(request.url, "http://127.0.0.1").pathname;
  const file = join(dist, path === "/" ? "index.html" : normalize(path).replace(/^\/+/, ""));
  try { assert.ok(file.startsWith(dist + "/")); assert.ok(statSync(file).isFile()); response.writeHead(200, { "content-type": mime[extname(file)] ?? "application/octet-stream" }); response.end(readFileSync(file)); }
  catch { response.writeHead(404); response.end(); }
});
await new Promise(yes => staticServer.listen(0, "127.0.0.1", yes));
const componentUrl = `http://127.0.0.1:${staticServer.address().port}`;
const env = await productionConsole({ controlledClock: true });
const { api, ok } = env;
const report = { task: 30, passed: false, production_router: true, checks: [], controlled_clock: "isolated child starts one day behind; forward-only advance to realtime; monotonic clock unchanged" };
let tab;
try {
  const password = "Phase1 pricing administrator password 123";
  let access = ok(await api("POST", "/api/auth/bootstrap", { password }), "bootstrap").access_token;
  const now = Date.now();
  const calendarPayload = { timezone: "America/New_York", rules: [{ rule_key: "weekend", name: "Weekend hour", day_kind: "SATURDAY_AND_SUNDAY", intervals: [{ start_minute: 60, end_minute: 120 }] }], include_dates: [{ date: "2026-12-31", rule_key: "weekend" }], exclude_dates: ["2026-11-02"] };
  let calendar = ok(await api("POST", "/api/admin/pricing-schedule/", { name: "Current calendar", description: null, effective_from: now - 120000, payload: calendarPayload }, access), "calendar seed through real API");
  const image = createEmptyPricingV4Editor("IMAGE_GENERATION");
  image.mode = "SCHEDULED"; image.scheduleId = calendar.id; image.effectiveFromUtc = new Date(now - 60000).toISOString();
  addTier(image); image.tiers[0].threshold = "100";
  for (const band of [image.base, ...image.tiers]) for (const item of band.items) { item.flatPrimaryAmount = "0.000000000001"; item.flatAlternateAmount = "0.000000000002"; }
  for (const band of [image.base, ...image.tiers]) {
    const item = band.items.find(item => item.selectorId === "image_final"); item.mode = "SPEC_TABLE";
    Object.assign(item.specRows[0], { width: "1024", height: "1024", primaryAmount: "0.123456789012", alternateAmount: "0.023456789012" });
    item.specDefaultEnabled = true; item.specPrimaryDefaultAmount = "0.345678901234"; item.specAlternateDefaultAmount = "0.045678901234";
  }
  const built = buildPricingV4Payload(image, "IMAGE_GENERATION", now - 86400000); assert.equal(built.ok, true);
  let card = ok(await api("POST", "/api/admin/rate-card", { name: "Current V4 images", description: null, scene: "IMAGE_GENERATION", currency_code: "USD", pricing_schema_version: 4, effective_from: built.effectiveFrom, schedule_id: built.scheduleId, pricing: built.pricing }, access), "V4 scheduled spec/tier card");
  const originalPrice = structuredClone(card.versions[0].pricing);
  const provider = ok(await api("POST", "/api/admin/provider", { name: "Pricing Provider", provider_key: "pricing-provider", channel_type: "OPENAI", channel_config: { channel_type: "OPENAI", config: { base_url_override: "http://127.0.0.1:9/v1", use_proxy: false, generation_api_policy: { default_api: "chat_completions", disabled_apis: [] } } } }, access), "Provider");
  const model = ok(await api("POST", "/api/admin/model", { provider_id: provider.id, public_name: "pricing-model", upstream_model_name: "synthetic", capabilities: ["CONVERSATION"], is_enabled: true, direct_access_enabled: true, billing_profiles: [] }, access), "new model default");
  const adjustment = ok(await api("POST", "/api/admin/pricing-adjustment", { model_id: model.id, name: "Active adjustment", description: null, factor_ppm: 1250000, starts_at: now - 30000, ends_at: now + 3600000 }, access), "scheduled adjustment");
  env.advanceToRealTime();
  access = ok(await api("POST", "/api/auth/login/password", { username: "admin", password }), "fresh session after clock advance").access_token;
  tab = await env.tab(); const cdp = tab;
  await tab.send("Emulation.setTimezoneOverride", { timezoneId: "America/Los_Angeles" });
  await tab.viewport(1440, 1000);
  await tab.send("Page.navigate", { url: componentUrl });
  const evaluate = expression => tab.eval(expression), waitFor = (expression, label) => tab.wait(expression, label);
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

  report.checks.push("calendar cross-year/leap-day multi-select, timezone labels, keyboard removal/selection, exclude precedence and 375px popup");
  await tab.viewport(1440, 1000); await tab.login("admin", password);
  const writes = [];
  tab.ws.addEventListener("message", event => { const value = JSON.parse(event.data); if (value.method === "Network.requestWillBeSent" && value.params.request.method !== "GET") { const request = value.params.request; if (request.url.includes("/api/admin/")) writes.push({ path: new URL(request.url).pathname, body: request.postData ? JSON.parse(request.postData) : null }); } });
  // Both repeated local hours on the DST fall-back day use the same declared rule.
  for (const instant of ["2026-11-01T05:30:00Z", "2026-11-01T06:30:00Z"]) {
    const preview = ok(await api("POST", "/api/admin/pricing-schedule/preview", { pricing_at: Date.parse(instant), version_id: calendar.versions[0].id, payload: null }, access), "actual DST preview");
    assert.equal(preview.matched, true); assert.equal(preview.timezone, "America/New_York"); assert.match(preview.local_datetime, /01:30/);
  }
  report.checks.push("real server DST repeated-hour previews use the selected calendar version");
  await tab.navigate(`/app/admin/pricing-schedule/${calendar.id}/edit`);
  await tab.wait("Boolean(document.querySelector('#schedule-meta-name'))", "calendar current detail");
  assert.equal(await tab.eval("Boolean(document.querySelector('#schedule-name-key'))"), false);
  await tab.click("button", "Publish new version");
  await tab.wait("Boolean(document.querySelector('[data-schedule-version-editor]'))", "calendar editor");
  calendar = ok(await api("PUT", `/api/admin/pricing-schedule/${calendar.id}`, { expected_revision: calendar.revision, name: "Renamed current calendar", description: null, archive: false }, access), "concurrent calendar metadata");
  await tab.click("[data-schedule-version-editor] button", "Publish new version");
  await tab.wait("document.body.innerText.includes('Your draft is preserved')", "real calendar CAS");
  await tab.click("button", "Refresh revision");
  await tab.click("[data-schedule-version-editor] button", "Publish new version");
  await wait(async () => ok(await api("GET", `/api/admin/pricing-schedule/${calendar.id}`, undefined, access), "calendar versions").versions.length === 2, "calendar publication");
  calendar = ok(await api("GET", `/api/admin/pricing-schedule/${calendar.id}`, undefined, access), "calendar readback");
  assert.deepEqual(calendar.versions.find(version => version.id === calendar.future_version_id).payload, calendarPayload);
  const futureCalendar = calendar.future_version_id;
  await tab.click(`[data-schedule-version='${futureCalendar}'] button`, "Cancel future version");
  await tab.click("[role=alertdialog] button", "Cancel future version");
  await wait(async () => ok(await api("GET", `/api/admin/pricing-schedule/${calendar.id}`, undefined, access), "cancelled calendar").future_version_id === null, "calendar cancellation");
  report.checks.push("actual calendar CAS keeps draft; explicit revision refresh/publish round-trips all dates/rules; future cancellation");

  await tab.navigate(`/app/admin/rate-card/edit/${card.id}`);
  await tab.wait("Boolean(document.querySelector('[data-rate-card-current]'))", "V4 current card");
  await tab.click("[data-rate-card-current] button", "Use as starting point");
  await tab.wait("Boolean(document.querySelector('[data-rate-card-editor]'))", "V4 reuse editor");
  await tab.click("button", "Show pricing preview");
  await tab.wait(`document.querySelector('[data-rate-card-preview]')?.textContent.includes('Shared schedule #${calendar.id}')`, "external calendar preview binding");
  await tab.click("section:has(> [data-rate-card-editor]) button", "Create Version");
  await wait(async () => ok(await api("GET", `/api/admin/rate-card/${card.id}`, undefined, access), "V4 version readback").versions.length === 2, "V4 publication");
  await tab.wait("!document.querySelector('[data-rate-card-editor]')", "saved version editor closes");
  card = ok(await api("GET", `/api/admin/rate-card/${card.id}`, undefined, access), "V4 complete readback");
  const next = card.versions.find(version => version.effective_from > Date.now());
  assert.equal(next.pricing_schema_version, 4); assert.equal(next.schedule_id, calendar.id);
  assert.deepEqual(next.pricing, originalPrice);
  const publish = writes.find(write => write.path === `/api/admin/rate-card/${card.id}/version`);
  assert.equal(publish.body.pricing_schema_version, 4); assert.equal(publish.body.schedule_id, calendar.id);
  assert.equal(Object.hasOwn(publish.body.pricing.scheduled, "schedule_id"), false);
  assert.equal(Object.hasOwn(publish.body.pricing.scheduled, "windows"), false);
  report.checks.push("V4 reuse/preview/save/actual readback preserves tiers, pico amounts, image specs/defaults and separate schedule_id");

  await tab.navigate("/app/admin/rate-card/new");
  await tab.wait("Boolean(document.querySelector('#rate-card-name'))", "new card");
  await tab.fill("#rate-card-name", "Pico card");
  const filled = await tab.eval(`(() => { const inputs = [...document.querySelectorAll('[data-rate-card-matrix] input[inputmode="decimal"]')]; for (const input of inputs) { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, '0.000000000001'); input.dispatchEvent(new Event('input', { bubbles: true })); } return inputs.length; })()`);
  assert.ok(filled >= 2); await tab.click("button", "Create Rate Card");
  await tab.wait("location.pathname.startsWith('/app/admin/rate-card/edit/')", "new V4 card saved");
  const createdId = await tab.eval("location.pathname.split('/').at(-1)");
  const created = ok(await api("GET", `/api/admin/rate-card/${createdId}`, undefined, access), "new V4 pico readback");
  assert.equal(created.versions[0].pricing_schema_version, 4);
  assert.equal(created.versions[0].pricing.standard.base.items[0].unit_price.amount_picos, 1);
  assert.equal(created.versions[0].schedule_id, null);
  report.checks.push("new ordinary V4 card stores exact one-pico prices");

  await tab.navigate(`/app/admin/model/edit/${model.id}`);
  await tab.click("[role=tab]", "Billing by scene");
  await tab.wait("Boolean(document.querySelector('[data-accounting-without-card]'))", "new model cost-only explanation");
  assert.match(await tab.eval("document.querySelector('[data-accounting-without-card]').textContent"), /Internal cost is on/);
  const beforeProfile = ok(await api("GET", `/api/admin/model/${model.id}`, undefined, access), "new model profile").billing_profiles.find(profile => profile.scene === "CONVERSATION");
  assert.equal(beforeProfile.accounting_mode, "COST_ONLY"); assert.equal(beforeProfile.rate_card_id, null);
  await tab.click("#wallet-CONVERSATION"); await tab.click("article:has([data-accounting-switches]) button", "Save Changes");
  await tab.wait("document.body.innerText.includes('Wallet debit requires an explicit Rate Card.')", "wallet requires card");
  await tab.click("#wallet-CONVERSATION"); await tab.click("#cost-CONVERSATION");
  await tab.click("article:has([data-accounting-switches]) button", "Save Changes");
  await wait(async () => ok(await api("GET", `/api/admin/model/${model.id}`, undefined, access), "valuation-only profile").billing_profiles.find(profile => profile.scene === "CONVERSATION").accounting_mode === "VALUATION_ONLY", "valuation-only save");
  await tab.wait("document.querySelector('[data-accounting-without-card]')?.textContent.includes('Valuation only')", "valuation-only without a card stays unknown");
  report.checks.push("new model COST_ONLY default and VALUATION_ONLY without a card are distinct; wallet mode requires an explicit binding");

  await tab.navigate("/app/admin/pricing-adjustment");
  await tab.wait("document.body.innerText.includes('Active adjustment')", "active adjustment");
  assert.equal(await tab.eval("document.body.innerText.includes('Interval (America/Los_Angeles)')"), true);
  const beforeStop = Date.now(); await tab.click("table button", "Stop now"); await tab.click("[role=alertdialog] button", "Confirm");
  let stopped;
  await wait(async () => { stopped = ok(await api("GET", "/api/admin/pricing-adjustment/list", undefined, access), "stopped adjustment").items.find(item => item.id === adjustment.id); return stopped.phase === "STOPPED"; }, "server-timestamped stop");
  assert.ok(stopped.stopped_at >= beforeStop && stopped.stopped_at <= Date.now());
  assert.deepEqual(writes.find(write => write.path === `/api/admin/pricing-adjustment/${adjustment.id}/stop`).body, {});
  report.checks.push("actual stop sends an empty action body and records server time");
  await tab.viewport(390, 844); assert.equal(await tab.eval("document.documentElement.scrollWidth <= innerWidth"), true);
  await tab.screenshot("phase1-pricing-mobile");
  assert.deepEqual(tab.errors, []); report.passed = true;
} catch (error) {
  if (tab) { report.failure_url = await tab.eval("location.pathname").catch(() => null); report.failure_body = await tab.eval("document.body?.innerText.slice(-1400)").catch(() => null); await tab.screenshot("phase1-task30-failure").catch(() => {}); }
  throw error;
} finally {
  writeFileSync(join(env.artifactDir, "phase1-task30-report.json"), JSON.stringify(report, null, 2));
  await env.close(); await new Promise(yes => staticServer.close(yes));
  console.log(JSON.stringify({ ...report, artifacts: env.artifactDir }));
}
