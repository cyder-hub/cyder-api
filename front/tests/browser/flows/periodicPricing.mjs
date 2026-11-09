import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, wait } from "../helpers/nativeConsole.mjs";
import { addPricingTier as addTier, createEmptyPricingEditor, buildPricingPayload } from "../../../src/pages/rate-card/composables/pricingEditor.ts";

export async function run() {
const env = await productionConsole({ controlledClock: true });
const { api, ok } = env;
const report = { passed: false, production_router: true, checks: [], controlled_clock: "isolated child starts one day behind; forward-only advance to realtime; monotonic clock unchanged" };
let tab;
const writes = [];
try {
  const password = "pricing administrator password 123";
  let access = ok(await api("POST", "/api/auth/bootstrap", { password }), "bootstrap").access_token;
  const now = Date.now();
  const calendarPayload = { timezone: "America/New_York", rules: [{ rule_key: "weekend", name: "Weekend hour", day_kind: "SATURDAY_AND_SUNDAY", intervals: [{ start_minute: 60, end_minute: 120 }] }], include_dates: [{ date: "2026-12-31", rule_key: "weekend" }], exclude_dates: ["2026-11-02"] };
  let calendar = ok(await api("POST", "/api/admin/pricing-schedule/", { name: "Current calendar", description: null, effective_from: now - 120000, payload: calendarPayload }, access), "calendar seed through real API");
  const image = createEmptyPricingEditor("IMAGE_GENERATION");
  image.mode = "SCHEDULED"; image.scheduleId = calendar.id; image.effectiveFromUtc = new Date(now - 60000).toISOString();
  addTier(image); image.tiers[0].threshold = "100";
  for (const band of [image.base, ...image.tiers]) for (const item of band.items) { item.flatPrimaryAmount = "0.000000000001"; item.flatAlternateAmount = "0.000000000002"; }
  for (const band of [image.base, ...image.tiers]) {
    const item = band.items.find(item => item.selectorId === "image_final"); item.mode = "SPEC_TABLE";
    Object.assign(item.specRows[0], { width: "1024", height: "1024", primaryAmount: "0.123456789012", alternateAmount: "0.023456789012" });
    item.specDefaultEnabled = true; item.specPrimaryDefaultAmount = "0.345678901234"; item.specAlternateDefaultAmount = "0.045678901234";
  }
  const built = buildPricingPayload(image, "IMAGE_GENERATION", now - 86400000); assert.equal(built.ok, true);
  let card = ok(await api("POST", "/api/admin/rate-card", { name: "Native scheduled images", description: null, scene: "IMAGE_GENERATION", currency_code: "USD", effective_from: built.effectiveFrom, schedule_id: built.scheduleId, pricing: built.pricing }, access), "native scheduled spec/tier card");
  const originalPrice = structuredClone(card.versions[0].pricing);
  const provider = ok(await api("POST", "/api/admin/provider", { name: "Pricing Provider", provider_key: "pricing-provider", channel_type: "OPENAI", channel_config: { channel_type: "OPENAI", config: { base_url_override: "http://127.0.0.1:9/v1", use_proxy: false, generation_api_policy: { default_api: "chat_completions", disabled_apis: [] } } } }, access), "Provider");
  const model = ok(await api("POST", "/api/admin/model", { provider_id: provider.id, public_name: "pricing-model", upstream_model_name: "synthetic", capabilities: ["CONVERSATION"], is_enabled: true, direct_access_enabled: true, billing_profiles: [] }, access), "new model default");
  const adjustment = ok(await api("POST", "/api/admin/pricing-adjustment", { model_id: model.id, name: "Active adjustment", description: null, factor_permille: 1250, starts_at: now - 30000, ends_at: now + 3600000 }, access), "scheduled adjustment");
  env.advanceToRealTime();
  access = ok(await api("POST", "/api/auth/login/password", { username: "admin", password }), "fresh session after clock advance").access_token;
  tab = await env.tab(); const cdp = tab;
  await tab.send("Emulation.setTimezoneOverride", { timezoneId: "America/Los_Angeles" });
  await tab.viewport(1440, 1000);
  await tab.login("admin", password);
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
  // The interaction deliberately lasts beyond the editor's one-minute default.
  const calendarEffectiveAt = await tab.eval("Math.floor((Date.now()+3600000)/60000)*60000");
  const calendarLocalTime = await tab.eval(`(() => { const at = new Date(${calendarEffectiveAt}); return new Date(at.getTime()-at.getTimezoneOffset()*60000).toISOString().slice(0,16); })()`);
  await tab.fill("#schedule-version-effective", calendarLocalTime);
  const evaluate = expression => tab.eval(expression);
  async function openDates(index) {
    await tab.eval(`document.querySelectorAll('[data-schedule-editor] button').forEach(node=>{if(node.textContent.trim()==='Select dates') node.setAttribute('data-date-picker','')});document.querySelectorAll('[data-date-picker]').forEach((node,index)=>node.setAttribute('data-date-picker-index',String(index)))`);
    await tab.click(`[data-date-picker-index="${index}"]`);
    await tab.wait("!!document.querySelector('[data-slot=popover-content][data-state=open]')", "real calendar popup");
  }
  async function showMonth(year, month) {
    await evaluate(`(() => { const nodes=document.querySelectorAll('[data-slot=calendar] [role=combobox]');nodes[0].setAttribute('data-calendar-month','');nodes[1].setAttribute('data-calendar-year','');})()`);
    await tab.select('[data-calendar-year]', String(year));
    await tab.select('[data-calendar-month]', new Intl.DateTimeFormat('en-US',{month:'short',timeZone:'UTC'}).format(new Date(Date.UTC(year,month-1,1))));
    await tab.wait(`!!document.querySelector('[data-slot=calendar-cell-trigger][data-value="${year}-${String(month).padStart(2,"0")}-01"]')`, "declared calendar month");
  }
  const day = async date => { await tab.click(`[data-slot=calendar-cell-trigger][data-value="${date}"]`); };
  const done = async () => { await tab.click('[data-slot=popover-content] button', 'Done'); await tab.wait("!document.querySelector('[data-slot=popover-content][data-state=open]')", "calendar popup closes"); };
  const enter = async () => { for(const type of ['rawKeyDown','char','keyUp']) await tab.send('Input.dispatchKeyEvent',{type,key:'Enter',code:'Enter',windowsVirtualKeyCode:13,...(type==='char'?{text:'\r'}:{})}); };
  await openDates(1); await showMonth(2027,1); await day('2027-01-01');
  assert.equal(await evaluate("!!document.querySelector('[data-slot=popover-content][data-state=open]')"), true, 'multi-select remains open');
  await day('2027-01-01'); await day('2027-01-01'); await done();
  await tab.wait("!!document.querySelector('button[aria-label=\"Remove 2027-01-01\"]')", 'cross-year included date');
  assert.ok(await evaluate("document.body.innerText.includes('2027-01-01 Fri')"));
  await evaluate("document.querySelector('button[aria-label=\"Remove 2027-01-01\"]').focus()"); await enter();
  await tab.wait("!document.querySelector('button[aria-label=\"Remove 2027-01-01\"]')", 'keyboard tag removal');
  await openDates(1); await showMonth(2028,2);
  await evaluate(`document.querySelector('[data-slot=calendar-cell-trigger][data-value="2028-02-29"]').focus()`); await enter(); await done();
  await tab.wait("!!document.querySelector('button[aria-label=\"Remove 2028-02-29\"]')", 'keyboard leap-day selection');
  await openDates(0); await showMonth(2026,12); await day('2026-12-31');
  await tab.wait("document.body.innerText.includes('Excluded date takes precedence.')", 'exclude precedes include');
  await tab.viewport(375,812);
  assert.equal(await evaluate("document.documentElement.scrollWidth<=innerWidth+1"),true);
  assert.equal(await evaluate("(()=>{const r=document.querySelector('[data-slot=popover-content][data-state=open]').getBoundingClientRect();return r.left>=-1&&r.right<=innerWidth+1})()"),true);
  report.calendar_metrics = await evaluate(`(()=>{const node=document.querySelector('[data-slot=popover-content][data-state=open]'),done=[...node.querySelectorAll('button')].find(n=>n.textContent.trim()==='Done');return {viewport:[innerWidth,innerHeight,document.documentElement.clientHeight],popup:node.getBoundingClientRect().toJSON(),available:getComputedStyle(node).getPropertyValue('--reka-popover-content-available-height'),maxHeight:getComputedStyle(node).maxHeight,done:done.getBoundingClientRect().toJSON()}})()`);
  await tab.screenshot('calendar-mobile'); await done(); await tab.viewport(1440,1000);
  const expectedCalendar = {...calendarPayload, include_dates: [...calendarPayload.include_dates,{date:'2028-02-29',rule_key:'weekend'}],exclude_dates:[...calendarPayload.exclude_dates,'2026-12-31']};
  report.checks.push('real production calendar cross-year/repeat toggle/keyboard removal/leap-day/exclusion precedence and mobile popup');
  calendar = ok(await api("PUT", `/api/admin/pricing-schedule/${calendar.id}`, { expected_revision: calendar.revision, name: "Renamed current calendar", description: null, archive: false }, access), "concurrent calendar metadata");
  await tab.click("[data-schedule-version-editor] button", "Publish new version");
  await tab.wait("document.body.innerText.includes('Your draft is preserved')", "real calendar CAS");
  await tab.click("button", "Refresh revision");
  await tab.click("[data-schedule-version-editor] button", "Publish new version");
  await wait(async () => ok(await api("GET", `/api/admin/pricing-schedule/${calendar.id}`, undefined, access), "calendar versions").versions.length === 2, "calendar publication");
  calendar = ok(await api("GET", `/api/admin/pricing-schedule/${calendar.id}`, undefined, access), "calendar readback");
  assert.deepEqual(calendar.versions.find(version => version.id === calendar.future_version_id).payload, expectedCalendar);
  assert.equal(calendar.versions.find(version => version.id === calendar.future_version_id).effective_from, calendarEffectiveAt);
  const futureCalendar = calendar.future_version_id;
  await tab.click(`[data-schedule-version='${futureCalendar}'] button`, "Cancel future version");
  await tab.click("[role=alertdialog] button", "Cancel future version");
  await wait(async () => ok(await api("GET", `/api/admin/pricing-schedule/${calendar.id}`, undefined, access), "cancelled calendar").future_version_id === null, "calendar cancellation");
  report.checks.push("actual calendar CAS keeps draft; explicit revision refresh/publish round-trips all dates/rules; future cancellation");

  await tab.navigate(`/app/admin/rate-card/edit/${card.id}`);
  await tab.wait("Boolean(document.querySelector('[data-rate-card-current]'))", "native current card");
  await tab.click("[data-rate-card-current] button", "Use as starting point");
  await tab.wait("Boolean(document.querySelector('[data-rate-card-editor]'))", "native reuse editor");
  await tab.click("button", "Show pricing preview");
  await tab.wait(`document.querySelector('[data-rate-card-preview]')?.textContent.includes('Shared schedule #${calendar.id}')`, "external calendar preview binding");
  await tab.click("section:has(> [data-rate-card-editor]) button", "Create Version");
  await wait(async () => ok(await api("GET", `/api/admin/rate-card/${card.id}`, undefined, access), "native version readback").versions.length === 2, "native publication");
  await tab.wait("!document.querySelector('[data-rate-card-editor]')", "saved version editor closes");
  card = ok(await api("GET", `/api/admin/rate-card/${card.id}`, undefined, access), "native complete readback");
  const next = card.versions.find(version => version.effective_from > Date.now());
  assert.equal(next.schedule_id, calendar.id);
  assert.deepEqual(next.pricing, originalPrice);
  const publish = writes.find(write => write.path === `/api/admin/rate-card/${card.id}/version`);
  assert.equal(publish.body.schedule_id, calendar.id);
  assert.equal(Object.hasOwn(publish.body.pricing.scheduled, "schedule_id"), false);
  assert.equal(Object.hasOwn(publish.body.pricing.scheduled, "windows"), false);
  report.checks.push("native reuse/preview/save/actual readback preserves tiers, pico amounts, image specs/defaults and separate schedule_id");

  await tab.navigate("/app/admin/rate-card/new");
  await tab.wait("Boolean(document.querySelector('#rate-card-name'))", "new card");
  await tab.fill("#rate-card-name", "Pico card");
  const filled = await tab.eval(`(() => { const inputs = [...document.querySelectorAll('[data-rate-card-matrix] input[inputmode="decimal"]')]; for (const input of inputs) { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, '0.000000000001'); input.dispatchEvent(new Event('input', { bubbles: true })); } return inputs.length; })()`);
  assert.ok(filled >= 2); await tab.click("button", "Create Rate Card");
  await tab.wait("location.pathname.startsWith('/app/admin/rate-card/edit/')", "new native card saved");
  const createdId = await tab.eval("location.pathname.split('/').at(-1)");
  const created = ok(await api("GET", `/api/admin/rate-card/${createdId}`, undefined, access), "new native pico readback");
  assert.equal(created.versions[0].pricing.standard.base.items[0].unit_price.amount_picos, "1");
  assert.equal(created.versions[0].schedule_id, null);
  report.checks.push("new ordinary native card stores exact one-pico prices");

  await tab.navigate(`/app/admin/model?edit=${model.id}`);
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
  await tab.screenshot("periodic-pricing-mobile");
  assert.deepEqual(tab.errors, []); report.passed = true;
} catch (error) {
  report.error = String(error);
  report.calendar_writes = writes.filter(write => write.path.includes("pricing-schedule"));
  if (tab) try { report.failure_view = await tab.eval("({text:document.body.innerText, effective:document.querySelector('#schedule-version-effective')?.value, alerts:[...document.querySelectorAll('[role=alert]')].map(node=>node.textContent)})"); } catch {}
  if (tab) { report.failure_url = await tab.eval("location.pathname").catch(() => null); report.failure_body = await tab.eval("document.body?.innerText.slice(-1400)").catch(() => null); await tab.screenshot("periodic-pricing-failure").catch(() => {}); }
  throw error;
} finally {
  try { await env.close(); } finally {
    writeFileSync(join(env.artifactDir, "periodic-pricing-report.json"), JSON.stringify(report, null, 2));
  }
  console.log(JSON.stringify({ ...report, artifacts: env.artifactDir }));
}

}
