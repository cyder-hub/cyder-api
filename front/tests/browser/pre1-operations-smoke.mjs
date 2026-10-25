#!/usr/bin/env node
// Built Vue + ordinary product serve/router. Fixtures alter only isolated fault
// conditions; every current operation result comes from a real command.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { randomUUID } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { database, delay, productionConsole, initializeFx, root, wait } from "./helpers/productionConsole.mjs";

const section = process.argv.includes("--section") ? process.argv[process.argv.indexOf("--section") + 1] : "audit";
if(section==='statistics') {const {runStatisticsSmoke}=await import('./fixtures/pre1OperationsStatistics.mjs');await runStatisticsSmoke();process.exit(0);}
if(section==='retirement') {const {runNotificationRetirementSmoke}=await import('./fixtures/phase3NotificationRetirement.mjs');await runNotificationRetirementSmoke();process.exit(0);}
assert.equal(section, "audit", "implemented sections are audit/statistics/retirement");
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8")).operationAudit;
const app = await productionConsole();
const report = { result: "pending", chrome: app.version, production_router: true, sqlite_steps: 30, sections: ["audit"], checks: [], artifactDir: app.artifactDir };
const upstreamCalls = [];
const upstream = createServer(async (request, response) => {
  let body = ""; for await (const part of request) body += part;
  upstreamCalls.push({ path: request.url }); const input = JSON.parse(body);
  response.writeHead(200, { "Content-Type": "application/json" });
  response.end(JSON.stringify({ id: "chatcmpl-current-audit", object: "chat.completion", created: 1, model: input.model, choices: [{ index: 0, message: { role: "assistant", content: "synthetic fixture result" }, finish_reason: "stop" }], usage: { prompt_tokens: 2, completion_tokens: 1, total_tokens: 3 } }));
});
await new Promise(yes => upstream.listen(0, "127.0.0.1", yes));
const snapshot = () => database(app.dbPath, String.raw`import sqlite3,json,sys,hashlib
c=sqlite3.connect(sys.argv[1]);tables=['operation_audit','credit_account','credit_adjustment_receipt','credit_transaction','credit_replenishment_plan','credit_replenishment_plan_version','credit_replenishment_cycle','fx_rate_fact'];print(json.dumps({t:hashlib.sha256(repr(c.execute('SELECT * FROM '+t+' ORDER BY 1').fetchall()).encode()).hexdigest() for t in tables}));c.close()`);
let page;
try {
  const password = "Operation result browser administrator password 123";
  const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap"), access = admin.access_token;
  await initializeFx(app, access);
  const approve = async scope => app.ok(await app.api("POST", "/api/auth/reauth", { scope, method: "password", password }, access), "approval").approval_ticket;
  const createUser = async username => app.ok(await app.api("POST", "/api/admin/user", { username, nickname: username, currency_code: "USD", opening_balance_micros: 0, approval_ticket: await approve("user_create") }, access), "create User");
  const manager = await createUser("auditmanager"), user = await createUser("audituser");
  app.ok(await app.api("POST", `/api/admin/user/${manager.user.id}/role`, { role: "manager", expected_revision: manager.user.revision, expected_credential_revision: manager.user.credential_revision, approval_ticket: await approve("user_role_change") }, access), "fixed manager role");
  const managerAccess = app.ok(await app.api("POST", "/api/auth/login/password", { username: "auditmanager", password: manager.password }), "manager login").access_token;
  const config = { channel_type: "OPENAI", config: { base_url_override: `http://127.0.0.1:${upstream.address().port}/v1`, use_proxy: false, generation_api_policy: { default_api: "chat_completions", disabled_apis: [] } } };
  const provider = app.ok(await app.api("POST", "/api/admin/provider", { provider_key: "audit-browser", name: "Audit browser Provider", is_enabled: true, channel_type: "OPENAI", channel_config: config, credential_selection_mode: "QUEUE" }, managerAccess), "manager Provider");
  const credential = app.ok(await app.api("POST", `/api/admin/provider/${provider.id}/credentials`, { api_key: "synthetic-audit-browser-private-key", description: "Synthetic loopback fixture" }, managerAccess), "manager credential");
  const createModel = async name => app.ok(await app.api("POST", "/api/admin/model", { provider_id: provider.id, public_name: name, upstream_model_name: `synthetic-${name}`, capabilities: ["CONVERSATION"], is_enabled: true, direct_access_enabled: true, billing_profiles: [] }, managerAccess), "manager model");
  const first = await createModel("audit-model-first"), second = await createModel("audit-model-second");
  const batch = async (targets, enabled) => app.ok(await app.api("POST", "/api/admin/model/batch-update", { kind: "MODEL_STATE", targets, patch: { is_enabled: enabled } }, managerAccess), "real current batch");
  await batch([{ model_id: first.id, expected_revision: 0 }], true); // all Noop
  await batch([{ model_id: first.id, expected_revision: 0 }, { model_id: second.id, expected_revision: 999 }], false); // applied + conflict
  await batch([{ model_id: first.id, expected_revision: 0 }, { model_id: second.id, expected_revision: 999 }], true); // all failed
  await batch([{ model_id: second.id, expected_revision: 0 }], false);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);mid=int(sys.argv[2]);c.executescript(f"CREATE TRIGGER audit_browser_item_fault BEFORE INSERT ON model_version WHEN NEW.model_id={mid} BEGIN SELECT RAISE(ABORT,'isolated model commit failure'); END;");c.close()`, [String(second.id)]);
  await batch([{ model_id: first.id, expected_revision: 1 }, { model_id: second.id, expected_revision: 1 }], true); // known applied + unconfirmed commit
  database(app.dbPath, "import sqlite3,sys;c=sqlite3.connect(sys.argv[1]);c.execute('DROP TRIGGER audit_browser_item_fault');c.close()");

  const beforeImport = app.ok(await app.api("GET", "/api/admin/operation-records?limit=1", undefined, access), "before import record count").total;
  app.ok(await app.api("POST", `/api/admin/provider/${provider.id}/models/import`, { expected_provider_revision: 0, upstream_ids: [...Array.from({length: 11}, (_, index) => `audit-page-${index}`), ""] }, managerAccess), "twelve-item native import");
  assert.equal(app.ok(await app.api("GET", "/api/admin/operation-records?limit=1", undefined, access), "after import record count").total, beforeImport + 1, "one parentless result for the complete import");
  const group = app.ok(await app.api("POST", "/api/admin/user-groups", { name: "Audit browser Group", default_action: "ALLOW", rules: [] }, managerAccess), "manager Group");
  app.ok(await app.api("PATCH", `/api/admin/user/${user.user.id}/groups`, { add_group_ids: [group.state.id], remove_group_ids: [] }, managerAccess), "manager membership");
  // A real posted wallet result survives its final read failure.
  const admission = database(app.dbPath, "import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT * FROM user_admission_policy WHERE user_id=?',(int(sys.argv[2]),)).fetchone()));c.close()", [String(user.user.id)]);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);uid=int(sys.argv[2]);c.executescript(f"CREATE TRIGGER audit_browser_saved_fault AFTER INSERT ON credit_adjustment_receipt WHEN NEW.user_id={uid} BEGIN DELETE FROM user_admission_policy WHERE user_id={uid}; END;");c.close()`, [String(user.user.id)]);
  const walletResponse = await app.api("POST", `/api/admin/user/${user.user.id}/wallet/adjustments`, { operation_id: randomUUID(), operation: "ADD", amount_micros: 10, reason: "synthetic private reason never appears in audit" }, access);
  assert.equal(walletResponse.status, 503); assert.equal(walletResponse.code, 1548);
  database(app.dbPath, String.raw`import sqlite3,sys,json
c=sqlite3.connect(sys.argv[1]);c.execute('DROP TRIGGER audit_browser_saved_fault');c.execute('INSERT INTO user_admission_policy VALUES(?,?,?,?,?,?)',json.loads(sys.argv[2]));c.commit();c.close()`, [JSON.stringify(admission)]);
  app.ok(await app.api("POST", `/api/admin/provider/${provider.id}/credentials/${credential.id}/reveal`, undefined, access, { "X-Cyder-Approval": await approve("secret_governance") }), "authorized secret release");
  const beforeCheck = snapshot();
  app.ok(await app.api("POST", `/api/admin/provider/${provider.id}/check`, { draft_model: { upstream_model_name: "synthetic-audit-model" }, provider_credential: "synthetic-audit-browser-private-key" }, managerAccess), "temporary check excluded from records");
  assert.deepEqual(snapshot(), beforeCheck); assert.equal(upstreamCalls.length, 1);
  for (let index = 0; index < 54; index++) {
    const policy = app.ok(await app.api("GET", "/api/admin/user-key-policy", undefined, access), "policy read");
    app.ok(await app.api("PUT", "/api/admin/user-key-policy", { expected_revision: policy.revision, max_keys_per_user: index % 2 ? 5 : 6 }, access), "policy write");
  }
  let native = app.ok(await app.api("GET", "/api/admin/operation-records?limit=100", undefined, access), "current result list");
  assert.ok(native.total > 50 && native.total <= 100);
  assert.doesNotMatch(JSON.stringify(native), /synthetic-audit-browser-private-key|synthetic private reason|actor_role|stages|parent_operation_id/);
  assert.ok(native.items.every(item => typeof item.id === "string" && typeof item.actor_user_id === "string"));
  const wallet = native.items.find(item => item.operation_kind === "USER_WALLET_ADJUST"), secret = native.items.find(item => item.operation_kind === "PROVIDER_CREDENTIAL_REVEAL");
  const membership = native.items.find(item => item.operation_kind === "USER_GROUP_MEMBERS_REPLACE");
  const imported = native.items.find(item => item.operation_kind === "MODEL_IMPORT"); assert.ok(imported); assert.deepEqual(imported.batch_counts, { modified: 11, noop: 0, failed: 1, unknown: 0 });
  const batches = native.items.filter(item => item.operation_kind === "MODEL_BATCH_UPDATE");
  const noop = batches.find(item => item.result === "SUCCESS" && item.batch_counts.modified === 0);
  const partial = batches.find(item => item.result === "PARTIAL"), unknown = batches.find(item => item.result === "UNKNOWN"), failed = batches.find(item => item.result === "FAILED");
  assert.ok(noop && partial && unknown && failed && wallet && secret && membership);
  assert.deepEqual(unknown.batch_counts, { modified: 1, noop: 0, failed: 0, unknown: 1 });
  assert.equal(wallet.result, "SUCCESS"); assert.equal(wallet.post_commit_failure_count, 1);
  const walletDetail = app.ok(await app.api("GET", `/api/admin/operation-records/${wallet.id}`, undefined, access), "wallet exact detail");
  assert.equal(walletDetail.record.detail_json.content.post_commit_failure, "RESULT_READ_FAILED");
  const receipt = walletDetail.record.detail_json.content.changes.financial[0]; assert.equal(receipt.kind, "WALLET_ADJUSTMENT"); assert.ok(receipt.transaction_id);
  assert.ok(!Object.hasOwn(walletDetail.record.detail_json.content.changes, "amount_picos"));
  assert.equal(app.ok(await app.api("GET", `/api/admin/operation-records/${secret.id}`, undefined, access), "release result").record.detail_json.content.kind, "SECRET_RELEASED");
  // A deleted business root must retain its exact ID and show unavailable.
  const deleted = app.ok(await app.api("POST", "/api/admin/provider", { provider_key: "audit-deleted", name: "Audit deleted Provider", is_enabled: true, channel_type: "OPENAI", channel_config: config, credential_selection_mode: "QUEUE" }, managerAccess), "temporary Provider");
  app.ok(await app.api("DELETE", `/api/admin/provider/${deleted.id}`, { expected_revision: 0 }, managerAccess), "delete Provider");
  native = app.ok(await app.api("GET", "/api/admin/operation-records?limit=100", undefined, access), "final current result list");
  const deletedRecord = native.items.find(item => item.operation_kind === "PROVIDER_DELETE" && item.target_id === String(deleted.id)); assert.ok(deletedRecord); assert.equal(deletedRecord.target.available, false);
  const before = snapshot(); await app.restart(); assert.deepEqual(snapshot(), before); assert.equal(upstreamCalls.length, 1);
  report.checks.push("real producers: four batch results, all Noop 0 changes, paged 12-item import, exact versions, wallet applied/read-failed receipt, released secret, member selector, deleted root; restart adds no phases or replay");

  page = await app.tab(); await page.viewport(1440, 1000); await page.login("admin", password);
  await page.navigate("/app/admin/operation-records"); await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "admin first cursor page");
  const firstIds = await page.eval("[...document.querySelectorAll('[data-audit-id]')].map(node=>node.dataset.auditId)");
  await page.click("[data-audit-next]"); await page.wait(`document.querySelector('[data-audit-count]')?.textContent.includes('page 2') && document.querySelectorAll('[data-audit-id]').length===${native.total - 50}`, "next cursor page");
  const secondIds = await page.eval("[...document.querySelectorAll('[data-audit-id]')].map(node=>node.dataset.auditId)"); assert.equal(new Set([...firstIds, ...secondIds]).size, native.total);
  await page.click("[data-audit-previous]"); await page.wait("document.querySelector('[data-audit-count]')?.textContent.includes('page 1')", "previous cursor page");
  await page.select("#audit-kind", messages.kinds.USER_WALLET_ADJUST); await page.wait("document.querySelectorAll('[data-audit-id]').length===1", "kind filter");
  await page.click(`[data-audit-id='${wallet.id}'] button`); await page.wait("Boolean(document.querySelector('[data-audit-result=SUCCESS]'))", "applied wallet result");
  const walletText = await page.eval("document.querySelector('[data-audit-detail]').textContent");
  assert.ok(walletText.includes(messages.postCommit.RESULT_READ_FAILED) && walletText.includes(receipt.adjustment_receipt_id) && walletText.includes(receipt.transaction_id));
  assert.doesNotMatch(walletText, /synthetic private reason|synthetic-audit-browser-private-key|USD 0\.00001/);
  assert.equal(await page.eval("Boolean(document.querySelector('[data-audit-detail] a[href^=\"/app/admin/user/\"]'))"), true);
  await page.wait("(() => { const n=document.querySelector('[data-audit-detail]'); if(!n)return false; const r=n.getBoundingClientRect(); return r.left>=0 && r.right<=innerWidth+1 && r.width>=600 && n.getAnimations().every(a=>a.playState!=='running'); })()", "settled desktop sheet bounds");
  await page.screenshot("audit-admin-financial-reference");
  for (const item of [noop, partial, unknown, failed]) {
    await page.navigate(`/app/admin/operation-records?operation_id=${item.id}`); await page.wait(`Boolean(document.querySelector('[data-audit-result=${item.result}]')) && Boolean(document.querySelector('[data-audit-batch]'))`, `batch ${item.result}`);
    const text = await page.eval("document.querySelector('[data-audit-detail]').textContent"); assert.ok(text.includes(messages.meanings[item.result]));
    if (item === noop) assert.ok(text.includes(messages.modified.replace("{count}", "0")) && text.includes(messages.outcomes.NOOP));
    if (item === partial) assert.ok(text.includes(messages.outcomes.APPLIED) && text.includes(messages.outcomes.FAILED) && text.includes(messages.versionTitle));
    if (item === unknown) assert.ok(text.includes(messages.outcomes.APPLIED) && text.includes(messages.outcomes.UNKNOWN));
  }

  await page.navigate(`/app/admin/operation-records?operation_id=${imported.id}`);
  await page.wait("document.querySelectorAll('[data-audit-outcome]').length===10 && Boolean(document.querySelector('[data-audit-batch-next]'))", "first native batch item page");
  const detailReads = page.requests.filter(item => new URL(item.url).pathname === `/api/admin/operation-records/${imported.id}`).length;
  await page.click("[data-audit-batch-next]"); await page.wait("document.querySelectorAll('[data-audit-outcome]').length===2 && Boolean(document.querySelector('[data-audit-outcome=FAILED]'))", "second native batch item page");
  assert.ok(await page.eval(`document.querySelector('[data-audit-outcome=FAILED]').textContent.includes(${JSON.stringify(messages.unavailable)})`));
  await page.click("[data-audit-batch-previous]"); await page.wait("document.querySelectorAll('[data-audit-outcome]').length===10", "previous item page");
  assert.equal(page.requests.filter(item => new URL(item.url).pathname === `/api/admin/operation-records/${imported.id}`).length, detailReads, "item pagination reuses the validated detail without new reads");
  await page.wait("document.querySelector('[data-audit-detail]').getAnimations().every(a=>a.playState!=='running')", "settled batch sheet");
  await page.screenshot("audit-admin-batch-result");
  await page.navigate(`/app/admin/operation-records?operation_id=${secret.id}`); await page.wait(`document.querySelector('[data-audit-detail]')?.textContent.includes(${JSON.stringify(messages.secretReleased)})`, "release semantics");
  assert.equal(await page.eval("document.body.textContent.includes('synthetic-audit-browser-private-key')"), false);
  await page.navigate(`/app/admin/operation-records?operation_id=${deletedRecord.id}`); await page.wait(`document.querySelector('[data-audit-detail]')?.textContent.includes('#${deleted.id}') && document.querySelector('[data-audit-detail]')?.textContent.includes(${JSON.stringify(messages.unavailable)})`, "deleted object exact ID");
  assert.equal(await page.eval("Boolean(document.querySelector('[data-audit-detail] a[href*=\"provider/edit\"]'))"), false);
  await page.navigate("/app/admin/operation-records"); await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "discrete filters");
  await page.click("#audit-more"); await page.fill("#audit-from", "2100-01-01T00:00:00");
  for (const type of ["keyDown", "keyUp"]) await page.send("Input.dispatchKeyEvent", { type, key: "Escape", code: "Escape" });
  await page.select("#audit-actor", `auditmanager #${manager.user.id}`); await page.wait(`new URLSearchParams(location.search).get('actor_user_id')==='${manager.user.id}' && !document.querySelector('[role=status]')`, "actor immediate filter");
  assert.equal(await page.eval("new URLSearchParams(location.search).has('from_ms')"), false);
  await page.select("#audit-kind", messages.kinds.MODEL_BATCH_UPDATE);
  await page.select("#audit-result", messages.results.PARTIAL); await page.wait("document.querySelectorAll('[data-audit-id]').length===1", "result immediate filter");
  const options = app.ok(await app.api("GET", `/api/admin/operation-records/options?actor_user_id=${manager.user.id}&kind=MODEL_BATCH_UPDATE&result=PARTIAL`, undefined, access), "filtered target options");
  const option = options.targets.find(item => item.target.kind === "PHYSICAL_MODEL" && item.target.id === String(first.id)); assert.ok(option);
  const label = `${option.association.name} · ${messages.targets.PHYSICAL_MODEL} #${first.id}`;
  await page.select("#audit-target", label); await page.wait("new URLSearchParams(location.search).has('target') && document.querySelectorAll('[data-audit-id]').length===1", "explicit batch item target filter");
  await page.click("#audit-more"); assert.equal(await page.eval("document.querySelector('#audit-from').value"), "2100-01-01T00:00");
  await page.fill("#audit-to", "2101-01-01T00:00:00"); await page.click("#audit-apply-time"); await page.wait("Boolean(document.querySelector('[data-audit-empty]')) && new URLSearchParams(location.search).has('from_ms')", "time apply produces real empty scope");
  assert.ok(await page.eval(`document.querySelector('#audit-kind').textContent.includes(${JSON.stringify(messages.kinds.MODEL_BATCH_UPDATE)}) && document.querySelector('#audit-result').textContent.includes(${JSON.stringify(messages.results.PARTIAL)}) && document.querySelector('#audit-target').textContent.includes('#${first.id}')`), "active empty-scope selections stay consistent with the URL");
  for (const type of ["keyDown", "keyUp"]) await page.send("Input.dispatchKeyEvent", { type, key: "Escape", code: "Escape" });
  await page.click("[data-audit-clear]"); await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "clear empty scope");
  // Restore the actual table without rewriting a saved result.
  database(app.dbPath, "import sqlite3,sys;c=sqlite3.connect(sys.argv[1]);c.execute('ALTER TABLE operation_audit RENAME TO audit_browser_read_shadow');c.commit();c.close()");
  await page.click("[data-audit-clear]"); await page.wait("Boolean(document.querySelector('[data-audit-error]'))", "read failure UI"); assert.equal(await page.eval("document.querySelectorAll('[data-audit-id]').length"), 0);
  database(app.dbPath, "import sqlite3,sys;c=sqlite3.connect(sys.argv[1]);c.execute('ALTER TABLE audit_browser_read_shadow RENAME TO operation_audit');c.commit();c.close()");
  await page.click("[data-audit-error] button"); await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "read retry");
  await page.click("button", messages.retryOptions); await page.wait("!document.body.textContent.includes('Filter options could not be loaded')", "options retry");
  await page.viewport(390, 844); await page.screenshot("audit-admin-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
  assert.equal(await page.eval("document.querySelector('[data-slot=table-container]').scrollWidth<=document.querySelector('[data-slot=table-container]').clientWidth+1"), true);
  await page.navigate(`/app/admin/operation-records?operation_id=${partial.id}`); await page.wait("Boolean(document.querySelector('[data-audit-result=PARTIAL]'))", "mobile batch detail");
  await delay(550); await page.screenshot("audit-admin-mobile-detail");
  assert.equal(await page.eval("(() => {const r=document.querySelector('[data-audit-detail]').getBoundingClientRect();return r.left>=0&&r.right<=innerWidth+1&&r.bottom<=innerHeight+1&&document.documentElement.scrollWidth<=innerWidth+1})()"), true);
  report.checks.push("desktop and 390px: stable cursor, kind/actor/result/item-target, unapplied time draft, exact finance/version/secret/deletion display, four batch results, empty/error/retry");

  await page.navigate("/app/admin/operation-records"); await page.wait("document.querySelectorAll('[data-audit-id]').length===50", "account switch baseline");
  const paused = [], onPaused = event => { const value = JSON.parse(event.data); if (value.method === "Fetch.requestPaused") paused.push(value.params); };
  page.ws.addEventListener("message", onPaused); await page.send("Fetch.enable", { patterns: [{ urlPattern: `${app.base}/api/admin/operation-records*`, requestStage: "Response" }] });
  await page.click("[data-audit-clear]"); await wait(() => paused.length >= 2, "held native list/options"); assert.ok(paused.every(item => item.responseStatusCode === 200));
  await page.logout(); for (const item of paused) { try { await page.send("Fetch.continueResponse", { requestId: item.requestId }); } catch {} }
  await page.send("Fetch.disable"); page.ws.removeEventListener("message", onPaused); assert.equal(await page.eval("document.querySelectorAll('[data-audit-id]').length"), 0);
  await page.login("auditmanager", manager.password); await page.navigate("/app/admin/operation-records");
  const managerNative = app.ok(await app.api("GET", "/api/admin/operation-records?limit=100", undefined, managerAccess), "manager visible scope");
  await page.wait(`document.querySelectorAll('[data-audit-id]').length===${managerNative.total}`, "manager current scope");
  const ids = await page.eval("[...document.querySelectorAll('[data-audit-id]')].map(node=>node.dataset.auditId)"); assert.deepEqual(new Set(ids), new Set(managerNative.items.map(item => item.id))); assert.ok(!ids.includes(wallet.id));
  assert.equal(await page.eval("location.search"), "");
  await page.navigate(`/app/admin/operation-records?operation_id=${membership.id}`); await page.wait(`document.querySelector('[data-audit-detail]')?.textContent.includes('audituser') && Boolean(document.querySelector('[data-audit-changes]'))`, "manager membership minimal User label");
  assert.equal(await page.eval("Boolean(document.querySelector('[data-audit-detail] a[href^=\"/app/admin/user/\"]'))"), false);
  await page.wait("(() => { const n=document.querySelector('[data-audit-detail]'); if(!n)return false;const r=n.getBoundingClientRect();return r.top>=0&&r.right<=innerWidth+1&&r.bottom<=innerHeight+1&&n.getAnimations().every(a=>a.playState!=='running'); })()", "settled manager membership sheet");
  await page.screenshot("audit-manager-membership");
  await page.navigate(`/app/admin/operation-records?operation_id=${wallet.id}`); await page.wait(`document.querySelector('[data-audit-detail]')?.textContent.includes(${JSON.stringify(messages.detailError)})`, "manager forbidden wallet safe failure");
  assert.equal(await page.eval("Boolean(document.querySelector('[data-audit-detail] a[href^=\"/app/admin/user/\"]'))"), false);
  await page.navigate("/app/admin/operation-records"); await page.wait(`document.querySelectorAll('[data-audit-id]').length===${managerNative.total}`, "manager list restored");
  await page.screenshot("audit-manager-mobile"); assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
  await page.logout(); await page.login("audituser", user.password); assert.equal(await page.eval("Boolean(document.querySelector('a[href=\"/app/admin/operation-records\"]'))"), false);
  const previous = page.requests.length; await page.navigate("/app/admin/operation-records"); await page.wait("location.pathname==='/app/forbidden'", "ordinary User denied");
  assert.equal(page.requests.slice(previous).filter(item => new URL(item.url).pathname.startsWith("/api/admin/operation-records")).length, 0); assert.equal(await page.eval("document.querySelectorAll('[data-audit-id]').length"), 0);
  assert.deepEqual(snapshot(), before, "read-only UI and account changes preserve audit and financial facts"); assert.equal(upstreamCalls.length, 1); assert.equal(page.errors.length, 0);
  report.checks.push("held responses cannot cross account switch; manager member label has no User jump; manager finance excluded; ordinary User has no entry or API; eight operation/financial table hashes unchanged");
  report.result = "passed"; report.records = native.total; report.managerRecords = managerNative.total; report.upstreamExecutions = upstreamCalls.length; console.log(JSON.stringify(report));
} finally {
  writeFileSync(join(app.artifactDir, "operations-report.json"), JSON.stringify(report, null, 2) + "\n", { mode: 0o600 });
  await app.close(); upstream.closeAllConnections(); await new Promise(yes => upstream.close(yes));
}
