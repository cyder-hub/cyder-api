#!/usr/bin/env node
// Real Current31 serve, migrated V24 facts and Chrome; all Providers disabled.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, database, root, wait } from "./helpers/productionConsole.mjs";

const app = await productionConsole({ phase3Records: true });
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
const report = { result: "pending", chrome: app.version, current_steps: 31, checks: [], million_scale: "SKIPPED_NOT_REQUIRED" };
const samples = app.recordSamples.samples;
const sample = name => samples.find(row => row.name === name);
const actors = Object.fromEntries(app.recordSamples.accounts.map(actor => [actor.role, actor]));
const path = row => `/app/admin/record?request_id=${row.request_id}&record_tab=diagnostics`;
const frames = async () => {
  await page.eval("new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))");
  await page.wait("[...document.querySelectorAll('[data-vaul-drawer]')].every(node=>node.getAnimations().every(animation=>animation.playState!=='running'))", "drawer animation settled");
};
const financial = () => database(app.dbPath, String.raw`import sqlite3,json,sys,hashlib
c=sqlite3.connect(sys.argv[1]);tables=['request_record','request_record_data','request_record_tool','request_artifact','credit_account','credit_transaction','fx_rate_fact']
def dump(t):
 rows=c.execute('SELECT * FROM '+t+' ORDER BY 1').fetchall()
 return hashlib.sha256(json.dumps(rows,default=lambda v:v.hex(),separators=(',',':')).encode()).hexdigest()
print(json.dumps({'steps':c.execute('SELECT count(*) FROM __diesel_schema_migrations').fetchone()[0],'tables':c.execute("SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'__diesel_schema_migrations'").fetchone()[0],'formats':c.execute('SELECT record_format_version,count(*) FROM request_record_data GROUP BY 1 ORDER BY 1').fetchall(),'hashes':{t:dump(t) for t in tables}}));c.close()`);
let page;
const drawerStyleViolations = [];
const trackSecurity = event => {
  const message = JSON.parse(event.data);
  if (message.method === 'Log.entryAdded' && message.params.entry.source === 'security' && message.params.entry.text.includes('style-src-elem')) drawerStyleViolations.push(message.params.entry.text);
};
try {
  const before = financial();
  assert.equal(before.steps, 31); assert.equal(before.tables, 43); assert.deepEqual(before.formats, [[24, 10]]);
  page = await app.tab(); await page.viewport(1440, 1000);
  page.ws.addEventListener('message', trackSecurity); await page.send('Log.enable');
  await page.login(actors.admin.username, actors.admin.password);
  const access = app.ok(await app.api("POST", "/api/auth/login/password", { username: actors.admin.username, password: actors.admin.password }), "admin login").access_token;
  const mixed = "/app/admin/record?limit=2&request_transform_status=LOSSY&response_transform_status=NOT_EXECUTED";
  await page.navigate(mixed);
  await page.wait("document.querySelectorAll('tr[data-record-id]').length===2", "two independently filtered rows");
  const rows = () => page.eval("[...document.querySelectorAll('tr[data-record-id]')].map(node=>node.dataset.recordId)");
  const first = await rows();
  const selected = app.ok(await app.api("GET", "/api/admin/request-records?request_transform_status=LOSSY&response_transform_status=NOT_EXECUTED&page=1&page_size=2", undefined, access), "mixed status list");
  assert.equal(selected.total, 3); assert.deepEqual(first, selected.items.map(row => row.request_id));
  assert.deepEqual(await page.eval("[...document.querySelectorAll('thead th')].map(node=>node.textContent.trim())"), [messages.recordPage.table.model, messages.recordPage.table.operation, messages.recordPage.table.user, messages.recordPage.table.outcome, messages.recordPage.table.usage, messages.recordPage.table.duration, messages.recordV22.metrics.VALUATION, messages.recordPage.table.time, messages.common.actions]);
  const begin = page.requests.length;
  await page.click('[data-table-pagination] [data-slot="pagination-next"]');
  await page.wait("document.querySelectorAll('tr[data-record-id]').length===1", "second filtered page");
  const second = await rows(); assert.ok(!first.includes(second[0]));
  const request = page.requests.slice(begin).find(item => new URL(item.url).pathname === "/api/admin/request-records");
  const query = new URL(request.url).searchParams;
  assert.equal(query.get("request_transform_status"), "LOSSY"); assert.equal(query.get("response_transform_status"), "NOT_EXECUTED"); assert.equal(query.get("page"), "2"); assert.ok(query.get("snapshot_at"));
  await page.click('[data-table-pagination] [data-slot="pagination-previous"]'); await page.wait("document.querySelectorAll('tr[data-record-id]').length===2", "cached previous page");
  assert.deepEqual(await rows(), first);
  await page.navigate(mixed); await page.wait("document.querySelectorAll('tr[data-record-id]').length===2", "reload preserves both filters");
  report.checks.push("real two-state SQL filter, compact desktop columns, numbered pagination with snapshot, URL reload and cached previous page");

  const show = async name => {
    const row = sample(name); await page.navigate(path(row));
    await page.wait(`document.querySelector('[data-processing-basics]')?.textContent.includes(${JSON.stringify(row.request_id)})`, `saved ${name} diagnostics`);
    assert.deepEqual(await page.eval("[...document.querySelectorAll('[data-transform-side]')].map(node=>node.dataset.transformStatus)"), [row.request, row.response]);
    return row;
  };
  const start = page.requests.length;
  const partial = await show("partial");
  assert.deepEqual(await page.eval("[...document.querySelectorAll('[data-transform-side]')].map(node=>node.dataset.diagnosticAvailability)"), ["PARTIAL", "COMPLETE"]);
  assert.match(await page.eval("document.querySelector('[data-transform-default-explanation]').textContent"), /1,024/);
  assert.match(await page.eval("document.querySelector('[data-transform-event]').textContent"), /3/);
  assert.equal(await page.eval("!!document.querySelector('[data-diagnostic-reason]') && !!document.querySelector('[data-processing-protection] [data-saved-patch]') && !!document.querySelector('[data-processing-upstream]')"), true);
  assert.equal(page.requests.slice(start).some(item => new URL(item.url).pathname === `/api/admin/request-records/${partial.request_id}` || /\/artifacts(?:\/|$)|\/cost-facts/.test(new URL(item.url).pathname)), false);
  report.checks.push("direct diagnostic URL reads independent saved facts without billing/body fetch; reliable states survive partial collection; safe max_tokens default and occurrence count explained");
  await show("history22");
  assert.deepEqual(await page.eval("[...document.querySelectorAll('[data-transform-side]')].map(node=>node.dataset.diagnosticAvailability)"), ["HISTORICAL_NOT_COLLECTED", "HISTORICAL_NOT_COLLECTED"]);
  assert.equal(await page.eval("document.querySelectorAll('[data-transform-event]').length"), 0);
  await show("empty"); assert.equal(await page.eval("document.querySelectorAll('[data-no-transform-events]').length"), 2);
  await show("passthrough"); await show("lossy_not_executed"); await show("missing");
  assert.deepEqual(await page.eval("[...document.querySelectorAll('[data-transform-side]')].map(node=>node.dataset.diagnosticAvailability)"), ["UNAVAILABLE", "UNAVAILABLE"]);
  report.checks.push("authentic V22 unknown/history differs from V23 complete empty, passthrough, lossy/not-executed and unavailable saved diagnostics");
  await show("many"); assert.equal(await page.eval("document.querySelectorAll('[data-transform-event]').length"), 25);
  await page.click('[data-transform-side] [data-slot="pagination-last"]');
  await page.wait("document.querySelectorAll('[data-transform-event]').length===6", "all 131 events reachable");
  assert.match(await page.eval("[...document.querySelectorAll('[data-transform-event]')].at(-1).textContent"), /130/);
  await page.screenshot("phase3-record-events-desktop");
  await page.viewport(390, 844); await frames();
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
  assert.equal(await page.eval("document.querySelector('[data-vaul-drawer-direction=bottom]')!==null"), true);
  await page.screenshot("phase3-record-path-mobile");
  await page.click('[role=dialog] button', messages.common.close); await page.wait("!new URLSearchParams(location.search).has('request_id')", "close mobile record");
  await page.wait("[...document.querySelectorAll('div[data-record-id]')].some(node=>node.getClientRects().length)", "mobile record cards");
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
  report.checks.push("131 saved events accessible through bounded rendering; desktop/right and mobile/bottom drawer, mobile record cards and no page overflow");

  for (const name of ['partial', 'history22']) {
    const row = sample(name);
    const metadata = app.ok(await app.api('GET', `/api/admin/request-records/${row.request_id}/artifacts`, undefined, access), `${name} artifact metadata`);
    assert.equal(metadata.record_format_version, 24);
    for (const [width, height] of [[1440,1000], [390,844]]) {
      await page.viewport(width,height);
      const start = page.requests.length;
      await page.navigate(`/app/admin/record?request_id=${row.request_id}&record_tab=payload`);
      await page.wait("Boolean(document.querySelector('[data-payload-workbench]'))", `${name} payload metadata is usable at ${width}`);
      assert.equal(await page.eval(`document.querySelector('[data-payload-panel]').textContent.includes(${JSON.stringify(messages.recordPage.payload.metadataErrorTitle)})`), false);
      await page.wait("getComputedStyle(document.querySelector('[data-vaul-drawer]')).willChange.includes('transform')", 'external drawer CSS is applied under the production CSP');
      await frames();
      assert.equal(await page.eval("(()=>{const r=document.querySelector('[data-vaul-drawer]').getBoundingClientRect();return r.top>=0 && r.bottom<=innerHeight+1 && r.height>=innerHeight*0.8-1;})()"),true,'the open drawer fills the viewport without remaining offscreen');
      assert.equal(await page.eval('document.documentElement.scrollWidth<=innerWidth+1'),true);
      assert.equal(page.requests.slice(start).some(request=>/\/artifacts\/[^/]+\/content/.test(new URL(request.url).pathname)),false,'metadata does not automatically fetch payload bodies');
      await page.screenshot(`phase3-payload-${name}-${width}`);
    }
  }
  assert.deepEqual(drawerStyleViolations, [], 'record and payload drawers must not violate style-src-elem');
  page.ws.removeEventListener('message', trackSecurity);
  report.checks.push('Migrated V24 payload metadata remains usable on desktop/mobile without eager body reads; external drawer CSS applies under the unchanged production CSP without inline-style violations');
  await page.viewport(1440, 1000); await page.navigate("/app/admin/record");
  await page.wait("!!document.querySelector('[data-record-filter=request_transform_status]')", "status filters");
  const advanced = async () => {
    assert.equal(await page.eval(`(() => { const node=[...document.querySelectorAll('button')].find(node=>node.textContent.trim().startsWith(${JSON.stringify(messages.recordPage.filter.advancedFilters)})); if(!node)return false;node.id='phase3-browser-advanced';return true; })()`), true);
    await page.click("#phase3-browser-advanced");
  };
  await advanced();
  const draftField = `(() => { const label=[...document.querySelectorAll('[role=dialog] label')].find(node=>node.textContent.includes(${JSON.stringify(messages.recordPage.filter.clientRequestIdLabel)})); const input=label?.querySelector('input') ?? (label?.htmlFor ? document.getElementById(label.htmlFor) : null); if(!input)return false;input.id='phase3-browser-client-draft';return true; })()`;
  await page.wait(draftField, "client request draft field"); await page.fill("#phase3-browser-client-draft", "unapplied-private-draft");
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await page.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await page.wait("!document.querySelector('[role=dialog]')", "close unapplied advanced draft");
  await page.select('[data-record-filter=request_transform_status] [role=combobox]', messages.recordV23.statuses.LOSSY);
  await page.select('[data-record-filter=response_transform_status] [role=combobox]', messages.recordV23.statuses.NOT_EXECUTED);
  await page.wait("new URLSearchParams(location.search).get('response_transform_status')==='NOT_EXECUTED' && document.querySelectorAll('tr[data-record-id]').length===3", "immediate independent selections");
  assert.equal(await page.eval("new URLSearchParams(location.search).has('client_request_id')"), false);
  await advanced(); await page.wait(draftField, "retained draft");
  assert.equal(await page.eval("document.querySelector('#phase3-browser-client-draft').value"), "unapplied-private-draft");
  await page.click('[role=dialog] button', messages.recordPage.filter.resetButton); await page.wait("!document.querySelector('[role=dialog]')", "explicit reset");
  report.checks.push("discrete two-side selection applies immediately and preserves unapplied private text draft; explicit reset clears it");

  await page.logout(); await page.login(actors.manager.username, actors.manager.password);
  const managerStart = page.requests.length; await show("partial");
  assert.equal(page.requests.slice(managerStart).some(item => /\/api\/admin\/user(?:\/|$)|\/api-key/.test(new URL(item.url).pathname)), false);
  await page.click('[role=dialog] button', messages.common.close);
  await page.wait("!document.querySelector('[role=dialog]')", "manager close");
  let held = null; const cancelled = new Set();
  const old = sample("many");
  const listener = event => {
    const value = JSON.parse(event.data);
    if (value.method === "Fetch.requestPaused") held = value.params;
    if (value.method === "Network.loadingFailed" && value.params.canceled) cancelled.add(value.params.requestId);
  };
  page.ws.addEventListener("message", listener);
  await page.send("Fetch.enable", { patterns: [{ urlPattern: `*${old.request_id}/diagnostics`, requestStage: "Response" }] });
  await page.navigate(path(old)); await wait(() => held !== null, "real diagnostic response paused before delivery");
  await page.click('[role=dialog] button', messages.common.close);
  await page.wait("!document.querySelector('[role=dialog]')", "close pending diagnostic");
  await wait(() => cancelled.has(held.networkId), "real request abort on close");
  try { await page.send("Fetch.continueRequest", { requestId: held.requestId }); } catch (error) { assert.match(String(error), /Invalid InterceptionId|Invalid interception|not found/); }
  await page.send("Fetch.disable"); page.ws.removeEventListener("message", listener);
  await show("empty"); assert.equal(await page.eval("document.querySelectorAll('[data-transform-event]').length"), 0);
  report.checks.push("manager reads controlled diagnostics without general User/Key queries; closing a real paused HTTP response cancels it and late completion cannot replace another record");

  await page.click('[role=dialog] button', messages.common.close); await page.wait("!document.querySelector('[role=dialog]')", "close before account change");
  held = null; cancelled.clear(); page.ws.addEventListener("message", listener);
  await page.send("Fetch.enable", { patterns: [{ urlPattern: `*${partial.request_id}/diagnostics`, requestStage: "Response" }] });
  await page.navigate(path(partial)); await wait(() => held !== null, "old manager response paused for actual User switch");
  const other = await app.tab(); await other.navigate("/app/account"); await other.wait("!!document.querySelector('[data-self-home]')", "second tab shares manager session");
  await other.logout(); await other.login(actors.user.username, actors.user.password);
  await page.send("Page.bringToFront"); await wait(() => cancelled.has(held.networkId), "old User request cancelled across actual session switch");
  try { await page.send("Fetch.continueRequest", { requestId: held.requestId }); } catch (error) { assert.match(String(error), /Invalid InterceptionId|Invalid interception|not found/); }
  await page.send("Fetch.disable"); page.ws.removeEventListener("message", listener);
  await page.wait("!document.querySelector('[data-transform-side]')", "late old manager facts absent after User switch");
  const userAccess = app.ok(await app.api("POST", "/api/auth/login/password", { username: actors.user.username, password: actors.user.password }), "user login").access_token;
  const userStart = page.requests.length;
  await page.navigate(path(partial)); await page.wait("location.pathname==='/app/forbidden'", "ordinary User denied management");
  assert.equal(page.requests.slice(userStart).some(item => new URL(item.url).pathname.startsWith("/api/admin/request-records")), false);
  assert.equal((await app.api("GET", `/api/admin/request-records/${partial.request_id}/diagnostics`, undefined, userAccess)).status, 403);
  assert.equal((await app.api("GET", `/api/admin/request-records/${partial.request_id}/artifacts`, undefined, userAccess)).status, 403);
  await page.navigate(`/app/account/records?request_id=${partial.request_id}`);
  await page.wait(`document.querySelector('[role=dialog]')?.textContent.includes(${JSON.stringify(partial.request_id)})`, "own safe personal record");
  assert.equal(await page.eval("document.querySelector('[data-transform-events]')!==null || document.querySelector('[data-processing-upstream]')!==null"), false);
  const own = app.ok(await app.api("GET", `/api/me/request-records/${partial.request_id}`, undefined, userAccess), "own record");
  assert.equal("transform" in own, false); assert.equal("provider_credential_id" in own, false); assert.equal("cost_amount_picos" in own.billing, false);
  await page.viewport(390, 844); await frames(); assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true); await page.screenshot("phase3-personal-record-mobile");
  report.checks.push("real cross-tab manager-to-User login switch aborts paused old HTTP and clears old facts; ordinary User has no management dispatch and receives403 for diagnostics/Artifact; own native V24 projection retains wallet view without transform/internal cost/credentials");
  assert.deepEqual(financial(), before); assert.deepEqual(page.errors, []);
  report.checks.push("saved evidence JSON, all request graph rows, exact wallet/transactions and FX facts remain byte-identical after all browser reads");
  report.result = "passed";
  console.log(JSON.stringify({ ...report, artifactDir: app.artifactDir }));
} catch (error) {
  report.error = String(error);
  if (page) try {
    writeFileSync(join(app.artifactDir, "phase3-records-failure-dom.json"), JSON.stringify({ page: await page.eval("({href:location.href,text:document.body.textContent})"), requests: page.requests, errors: page.errors }, null, 2), { mode: 0o600 });
    await page.screenshot("phase3-records-failure");
  } catch {}
  console.error(JSON.stringify({ error: String(error), artifactDir: app.artifactDir })); throw error;
} finally {
  writeFileSync(join(app.artifactDir, "database-refactor-phase3-records-report.json"), JSON.stringify(report, null, 2) + "\n", { mode: 0o600 });
  page?.close(); await app.close();
}
