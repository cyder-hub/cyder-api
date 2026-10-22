#!/usr/bin/env node
// Built Vue + ordinary product serve/router. Fixtures alter only isolated fault
// conditions; all audit roots and stages are produced by real commands.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { randomUUID } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { database, delay, productionConsole, initializeFx, root, wait } from "./helpers/productionConsole.mjs";

const section = process.argv.includes("--section") ? process.argv[process.argv.indexOf("--section") + 1] : "audit";
if(section==='all') {const {runAllOperationsSmoke}=await import('./fixtures/pre1OperationsAll.mjs');runAllOperationsSmoke();process.exit(0);}
if(section==='statistics') {const {runStatisticsSmoke}=await import('./fixtures/pre1OperationsStatistics.mjs');await runStatisticsSmoke();process.exit(0);}
if(section==='settings') {const {runSettingsSmoke}=await import('./fixtures/pre1OperationsSettings.mjs');await runSettingsSmoke();process.exit(0);}
if(section==='events') {const {runEventsSmoke}=await import('./fixtures/pre1OperationsEvents.mjs');await runEventsSmoke();process.exit(0);}
if(section==='joint') {const {runJointOperationsSmoke}=await import('./fixtures/pre1OperationsJoint.mjs');await runJointOperationsSmoke();process.exit(0);}
assert.equal(section, "audit", "implemented sections are audit/statistics/settings/events/joint/all");
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
const auditMessages = messages.operationAudit;
const app = await productionConsole();
const report = { result: "pending", chrome: app.version, production_router: true, sqlite_steps: 29, sections: ["audit"], checks: [], artifactDir: app.artifactDir };
const upstreamCalls = [];
const upstream = createServer(async (request, response) => {
  let body = ""; for await (const part of request) body += part;
  upstreamCalls.push({ path: request.url });
  const input = JSON.parse(body);
  response.writeHead(200, { "Content-Type": "application/json" });
  response.end(JSON.stringify({ id: "chatcmpl-audit-browser", object: "chat.completion", created: 1, model: input.model, choices: [{ index: 0, message: { role: "assistant", content: "synthetic fixture result" }, finish_reason: "stop" }], usage: { prompt_tokens: 2, completion_tokens: 1, total_tokens: 3 } }));
});
await new Promise(yes => upstream.listen(0, "127.0.0.1", yes));
let page;
try {
  const password = "Operation audit browser administrator password 123";
  const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap");
  const access = admin.access_token;
  await initializeFx(app, access);
  const approve = async scope => app.ok(await app.api("POST", "/api/auth/reauth", { scope, method: "password", password }, access), "approval").approval_ticket;
  const createUser = async username => app.ok(await app.api("POST", "/api/admin/user", { username, nickname: username, currency_code: "USD", opening_balance_micros: 0, approval_ticket: await approve("user_create") }, access), "create User");
  const manager = await createUser("auditmanager"), user = await createUser("audituser");
  app.ok(await app.api("POST", `/api/admin/user/${manager.user.id}/role`, { role: "manager", expected_revision: manager.user.revision, expected_credential_revision: manager.user.credential_revision, approval_ticket: await approve("user_role_change") }, access), "assign fixed manager role");
  const managerAccess = app.ok(await app.api("POST", "/api/auth/login/password", { username: "auditmanager", password: manager.password }), "manager login").access_token;
  const config = { channel_type: "OPENAI", config: { base_url_override: `http://127.0.0.1:${upstream.address().port}/v1`, use_proxy: false, generation_api_policy: { default_api: "chat_completions", disabled_apis: [] } } };
  const provider = app.ok(await app.api("POST", "/api/admin/provider", { provider_key: "audit-browser", name: "Audit browser Provider", is_enabled: true, channel_type: "OPENAI", channel_config: config, credential_selection_mode: "QUEUE" }, managerAccess), "manager Provider");
  const credential = app.ok(await app.api("POST", `/api/admin/provider/${provider.id}/credentials`, { api_key: "synthetic-audit-browser-private-key", description: "Synthetic loopback fixture" }, managerAccess), "manager credential");
  const model = app.ok(await app.api("POST", "/api/admin/model", { provider_id: provider.id, public_name: "audit-model", upstream_model_name: "synthetic-audit-model", capabilities: ["CONVERSATION"], is_enabled: true, direct_access_enabled: true, billing_profiles: [] }, managerAccess), "manager model");
  app.ok(await app.api("POST", "/api/admin/model/batch-update", { kind: "MODEL_STATE", targets: [{ model_id: model.id, expected_revision: 0 }], patch: { is_enabled: false } }, managerAccess), "real parent and child batch");
  // Native wallet command commits, then the real read-back/synchronization fails.
  const admissionPolicy=database(app.dbPath,"import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT * FROM user_admission_policy WHERE user_id=?',(int(sys.argv[2]),)).fetchone()));c.close()",[String(user.user.id)]);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);uid=int(sys.argv[2]);c.executescript(f"CREATE TRIGGER audit_browser_saved_fault AFTER INSERT ON credit_adjustment_receipt WHEN NEW.user_id={uid} BEGIN DELETE FROM user_admission_policy WHERE user_id={uid}; END;");c.close()`, [String(user.user.id)]);
  const walletResponse = await app.api("POST", `/api/admin/user/${user.user.id}/wallet/adjustments`, { operation_id: randomUUID(), operation: "ADD", amount_micros: 10, reason: "synthetic private reason never appears in audit" }, access);
  assert.equal(walletResponse.status, 503); assert.equal(walletResponse.code, 1548);
  database(app.dbPath, String.raw`import sqlite3,sys,json
c=sqlite3.connect(sys.argv[1]);c.execute('DROP TRIGGER audit_browser_saved_fault');c.execute('INSERT INTO user_admission_policy VALUES(?,?,?,?,?,?)',json.loads(sys.argv[2]));c.commit();c.close()`, [JSON.stringify(admissionPolicy)]);
  // A real successful temporary check loses its terminal append. After a real
  // process restart it is settled UNKNOWN, with no repeat upstream execution.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);c.executescript("CREATE TRIGGER audit_browser_terminal_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence>0 AND (SELECT operation_kind FROM operation_audit WHERE id=NEW.operation_id)='PROVIDER_CHECK' BEGIN SELECT RAISE(ABORT,'isolated terminal append failure'); END;");c.close()`);
  app.ok(await app.api("POST", `/api/admin/provider/${provider.id}/check`, { draft_model: { upstream_model_name: "synthetic-audit-model" }, provider_credential: "synthetic-audit-browser-private-key" }, managerAccess), "real temporary check");
  assert.equal(upstreamCalls.length, 1);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);c.execute('DROP TRIGGER audit_browser_terminal_fault');c.commit();c.close()`);
  await app.restart(); assert.equal(upstreamCalls.length, 1);
  // Reveal uses its real approval and durable access barrier. Blocking only the
  // terminal append leaves truthful READ_STARTED, without retaining the Secret.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);c.executescript("CREATE TRIGGER audit_browser_read_terminal_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence>0 AND (SELECT operation_kind FROM operation_audit WHERE id=NEW.operation_id)='PROVIDER_CREDENTIAL_REVEAL' BEGIN SELECT RAISE(ABORT,'isolated read terminal failure'); END;");c.close()`);
  const reveal = await app.api("POST", `/api/admin/provider/${provider.id}/credentials/${credential.id}/reveal`, undefined, access, { "X-Cyder-Approval": await approve("secret_governance") });
  app.ok(reveal, "native credential reveal"); delete reveal.data;
  await delay(200);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);c.execute('DROP TRIGGER audit_browser_read_terminal_fault');c.commit();c.close()`);
  // 54 actual policy writes exercise >50 cursor pagination, without fixture rows.
  for (let index = 0; index < 54; index++) {
    const policy = app.ok(await app.api("GET", "/api/admin/user-key-policy", undefined, access), "policy read");
    app.ok(await app.api("PUT", "/api/admin/user-key-policy", { expected_revision: policy.revision, max_keys_per_user: index % 2 ? 5 : 6 }, access), "policy write");
  }
  const native = app.ok(await app.api("GET", "/api/admin/operation-records?limit=100", undefined, access), "native audit list");
  assert.ok(native.total > 50 && native.total <= 100);
  assert.doesNotMatch(JSON.stringify(native), /synthetic-audit-browser-private-key|synthetic private reason/);
  const wallet = native.items.find(item => item.kind === "USER_WALLET_ADJUST");
  const unknown = native.items.find(item => item.kind === "PROVIDER_CHECK");
  const readStarted = native.items.find(item => item.kind === "PROVIDER_CREDENTIAL_REVEAL");
  const parent = native.items.find(item => item.kind === "MODEL_BATCH_COMMAND");
  assert.deepEqual(wallet.stages.map(stage => stage.phase), ["COMMITTED", "COMMITTED_SYNC_FAILED"]);
  assert.deepEqual(unknown.stages.map(stage => stage.phase), ["STARTED", "UNKNOWN"]);
  assert.deepEqual(readStarted.stages.map(stage => stage.phase), ["READ_STARTED"]);
  const snapshot = database(app.dbPath, String.raw`import sqlite3,json,sys,hashlib
c=sqlite3.connect(sys.argv[1]);tables=['operation_audit','operation_audit_stage','credit_adjustment_receipt','credit_transaction'];print(json.dumps({t:hashlib.sha256(repr(c.execute('SELECT * FROM '+t+' ORDER BY 1').fetchall()).encode()).hexdigest() for t in tables}));c.close()`);
  report.checks.push("native producers: commit/sync-failed, UNKNOWN after restart without replay, READ_STARTED, batch parent/child, >50 records");

  page = await app.tab(); await page.viewport(1440, 1000); await page.login("admin", password);
  await page.navigate("/app/admin/operation-records");
  await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "admin first cursor page");
  const firstIds = await page.eval("[...document.querySelectorAll('[data-audit-id]')].map(node=>node.dataset.auditId)");
  await page.click("[data-audit-next]");
  await page.wait(`document.querySelector('[data-audit-count]')?.textContent.includes('page 2') && document.querySelectorAll('[data-audit-id]').length===${native.total - 50}`, "actual next cursor page");
  const secondIds = await page.eval("[...document.querySelectorAll('[data-audit-id]')].map(node=>node.dataset.auditId)");
  assert.equal(new Set([...firstIds, ...secondIds]).size, native.total); assert.equal(await page.eval("document.querySelector('[data-audit-next]').disabled"), true);
  await page.click("[data-audit-previous]"); await page.wait("document.querySelector('[data-audit-count]')?.textContent.includes('page 1')", "previous cursor page");
  await page.select("#audit-kind", auditMessages.kinds.USER_WALLET_ADJUST);
  await page.wait("document.querySelectorAll('[data-audit-id]').length===1", "operation kind scoped filter");
  await page.click(`[data-audit-id='${wallet.id}'] button`);
  await page.wait("Boolean(document.querySelector('[data-audit-stage=COMMITTED_SYNC_FAILED]'))", "native saved/sync-failed detail");
  assert.ok(await page.eval(`document.querySelector('[data-audit-detail]').textContent.includes(${JSON.stringify(auditMessages.meanings.COMMITTED)}) && document.querySelector('[data-audit-detail]').textContent.includes(${JSON.stringify(auditMessages.meanings.COMMITTED_SYNC_FAILED)})`));
  assert.ok(await page.eval("document.querySelector('[data-audit-detail]').textContent.includes('USD 0.00001')"));
  assert.equal(await page.eval("Boolean(document.querySelector('[data-audit-detail] a[href^=\"/app/admin/user/\"]'))"), true);
  await delay(550); await page.screenshot("audit-admin-saved-detail");
  for (const [item, phase] of [[unknown, "UNKNOWN"], [readStarted, "READ_STARTED"]]) {
    await page.navigate(`/app/admin/operation-records?operation_id=${item.id}`);
    await page.wait(`Boolean(document.querySelector('[data-audit-stage=${phase}]'))`, `native ${phase} detail`);
    assert.ok(await page.eval(`document.querySelector('[data-audit-detail]').textContent.includes(${JSON.stringify(auditMessages.meanings[phase])})`));
  }
  await page.navigate("/app/admin/operation-records"); await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "prepare discrete filters");
  await page.click("#audit-more"); await page.fill("#audit-from", "2100-01-01T00:00:00");
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape" });
  await page.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape" });
  await page.select("#audit-actor", `auditmanager #${manager.user.id}`);
  await page.wait(`new URLSearchParams(location.search).get('actor_user_id')==='${manager.user.id}' && !document.querySelector('[role=status]')`, "actor filter applies immediately");
  assert.equal(await page.eval("new URLSearchParams(location.search).has('from_ms')"), false, "discrete filter does not apply a pending time draft");
  await page.select("#audit-phase", auditMessages.phases.UNKNOWN); await page.wait("document.querySelectorAll('[data-audit-id]').length===1", "latest UNKNOWN phase filter");
  await page.select("#audit-target", `Provider #${provider.id}`); await page.wait("document.querySelectorAll('[data-audit-id]').length===1 && new URLSearchParams(location.search).has('target')", "stable target option filter");
  await page.click("#audit-more");
  assert.equal(await page.eval("document.querySelector('#audit-from').value"), "2100-01-01T00:00", "unapplied time draft survives discrete selections");
  await page.select("#audit-result", auditMessages.results.UNKNOWN);
  await page.wait("new URLSearchParams(location.search).get('result')==='UNKNOWN' && document.querySelectorAll('[data-audit-id]').length===1", "current result filter");
  await page.fill("#audit-to", "2101-01-01T00:00:00"); await page.click("#audit-apply-time");
  await page.wait("Boolean(document.querySelector('[data-audit-empty]')) && new URLSearchParams(location.search).has('from_ms')", "explicit absolute time apply");
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape" });
  await page.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape" });
  await page.navigate(`/app/admin/operation-records?operation_id=${parent.id}`);
  await page.wait("Boolean(document.querySelector('[data-audit-detail]')) && document.querySelector('[data-audit-detail]').textContent.includes('visible child operations')", "batch child association");
  await page.click("[data-audit-detail] button", auditMessages.children.replace("{count}", "1"));
  await page.wait("Boolean(document.querySelector('[data-audit-association]')) && document.querySelectorAll('[data-audit-id]').length===1", "filtered actual child");
  const childId = await page.eval("document.querySelector('[data-audit-id]').dataset.auditId");
  await page.click(`[data-audit-id='${childId}'] button`);
  await page.wait(`document.querySelector('[data-audit-detail]')?.textContent.includes(${JSON.stringify(auditMessages.parent)})`, "visible parent link");
  await page.click("[data-audit-detail] button", auditMessages.parent);
  await page.wait(`new URLSearchParams(location.search).get('operation_id')==='${parent.id}'`, "parent navigation");
  await page.navigate("/app/admin/operation-records?kind=NOTIFICATION_TEST");
  await page.wait("Boolean(document.querySelector('[data-audit-empty]'))", "native zero-match state");
  await page.click("[data-audit-clear]"); await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "clear filter from empty state");
  // Real database read failure, restored without changing immutable audit rows.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);c.execute('ALTER TABLE operation_audit RENAME TO audit_browser_read_shadow');c.commit();c.close()`);
  await page.click("[data-audit-clear]"); await page.wait("Boolean(document.querySelector('[data-audit-error]'))", "native read failure UI");
  assert.equal(await page.eval("document.querySelectorAll('[data-audit-id]').length"), 0);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);c.execute('ALTER TABLE audit_browser_read_shadow RENAME TO operation_audit');c.commit();c.close()`);
  await page.click("[data-audit-error] button"); await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "read-only retry recovery");
  await page.click("button", auditMessages.retryOptions); await page.wait("!document.body.textContent.includes('Filter options could not be loaded')", "options read recovery");
  await page.viewport(390, 844); await page.screenshot("audit-admin-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
  assert.equal(await page.eval("document.querySelector('[data-slot=table-container]').scrollWidth<=document.querySelector('[data-slot=table-container]').clientWidth+1"), true, "mobile table controls fit without horizontal scrolling");
  await page.navigate(`/app/admin/operation-records?operation_id=${wallet.id}`); await page.wait("Boolean(document.querySelector('[data-audit-stage=COMMITTED_SYNC_FAILED]'))", "mobile detail");
  await delay(550); await page.screenshot("audit-admin-mobile-detail"); assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
  assert.equal(await page.eval("(() => {const r=document.querySelector('[data-audit-detail]').getBoundingClientRect();return r.left>=0&&r.right<=innerWidth+1&&r.bottom<=innerHeight+1})()"), true, "settled mobile detail stays in viewport");
  report.checks.push("admin cursor pages, kind/actor/target/phase/result and explicit time filters, safe exact wallet detail, native UNKNOWN/READ_STARTED meanings, parent/child, empty/error/retry, desktop and 390px");
  await page.navigate("/app/admin/operation-records"); await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "prepare account switch");
  const paused = []; const onPaused = event => { const message = JSON.parse(event.data); if (message.method === "Fetch.requestPaused") paused.push(message.params); };
  page.ws.addEventListener("message", onPaused);
  await page.send("Fetch.enable", { patterns: [{ urlPattern: `${app.base}/api/admin/operation-records*`, requestStage: "Response" }] });
  await page.click("[data-audit-clear]"); await wait(() => paused.length >= 2, "hold real late native responses");
  assert.ok(paused.every(item => item.responseStatusCode === 200));
  await page.logout();
  for (const item of paused) { try { await page.send("Fetch.continueResponse", { requestId: item.requestId }); } catch { /* the account-bound client already cancelled it */ } }
  await page.send("Fetch.disable"); page.ws.removeEventListener("message", onPaused);
  assert.equal(await page.eval("document.querySelectorAll('[data-audit-id]').length"), 0);
  await page.login("auditmanager", manager.password); await page.navigate("/app/admin/operation-records");
  const managerNative = app.ok(await app.api("GET", "/api/admin/operation-records?limit=100", undefined, managerAccess), "manager current scope");
  await page.wait(`document.querySelectorAll('[data-audit-id]').length===${managerNative.total}`, "manager scoped page after account switch");
  const managerIds = await page.eval("[...document.querySelectorAll('[data-audit-id]')].map(node=>Number(node.dataset.auditId))");
  assert.deepEqual(new Set(managerIds), new Set(managerNative.items.map(item => item.id)));
  assert.ok(!managerIds.includes(wallet.id)); assert.equal(await page.eval("location.search"), "");
  assert.ok(!await page.eval("document.body.textContent.includes('Key Policy Update')"));
  await page.navigate(`/app/admin/operation-records?operation_id=${wallet.id}`);
  await page.wait(`document.querySelector('[data-audit-detail]')?.textContent.includes(${JSON.stringify(auditMessages.detailError)})`, "manager hidden wallet safe detail failure");
  assert.equal(await page.eval("Boolean(document.querySelector('[data-audit-detail] a[href^=\"/app/admin/user/\"]'))"), false);
  await page.navigate("/app/admin/operation-records"); await page.wait(`document.querySelectorAll('[data-audit-id]').length===${managerNative.total}`, "manager page restored");
  await page.screenshot("audit-manager-mobile"); assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
  await page.logout(); await page.login("audituser", user.password);
  assert.equal(await page.eval("Boolean(document.querySelector('a[href=\"/app/admin/operation-records\"]'))"), false);
  const beforeForbidden = page.requests.length;
  await page.navigate("/app/admin/operation-records"); await page.wait("location.pathname==='/app/forbidden'", "ordinary User route denial");
  assert.equal(page.requests.slice(beforeForbidden).filter(item => new URL(item.url).pathname.startsWith("/api/admin/operation-records")).length, 0);
  assert.equal(await page.eval("document.querySelectorAll('[data-audit-id]').length"), 0);
  const after = database(app.dbPath, String.raw`import sqlite3,json,sys,hashlib
c=sqlite3.connect(sys.argv[1]);tables=['operation_audit','operation_audit_stage','credit_adjustment_receipt','credit_transaction'];print(json.dumps({t:hashlib.sha256(repr(c.execute('SELECT * FROM '+t+' ORDER BY 1').fetchall()).encode()).hexdigest() for t in tables}));c.close()`);
  assert.deepEqual(after, snapshot, "all UI reads preserve immutable audit and financial facts");
  assert.equal(upstreamCalls.length, 1); assert.equal(page.errors.length, 0);
  report.checks.push("held real responses across logout, manager current-scope records and hidden detail, ordinary User navigation/API denial, no read audit growth or financial rewrite");
  report.result = "passed"; report.records = native.total; report.managerRecords = managerNative.total; report.upstreamExecutions = upstreamCalls.length;
  console.log(JSON.stringify(report));
} finally {
  writeFileSync(join(app.artifactDir, "operations-report.json"), JSON.stringify(report, null, 2) + "\n", { mode: 0o600 });
  await app.close(); upstream.closeAllConnections(); await new Promise(yes => upstream.close(yes));
}
