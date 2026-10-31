#!/usr/bin/env node
// Product/router/Vue/Chrome and real local upstream, with memory or Redis governance.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { randomUUID } from "node:crypto";
import { productionConsole, createCurrentRateCard, database, root, wait } from "./helpers/productionConsole.mjs";

const redisUrl = process.argv.find(value => value.startsWith("--redis-url="))?.slice(12) ?? null;
const app = await productionConsole({ phase3Records: true, redisUrl, runtimeRedis: Boolean(redisUrl) });
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
const label = messages.providerEditPage.diagnostics;
const actors = Object.fromEntries(app.recordSamples.accounts.map(actor => [actor.role, actor]));
const report = { result: "pending", chrome: app.version, runtime: redisUrl ? "redis" : "memory", checks: [], million_scale: "SKIPPED_NOT_REQUIRED" };
let mode = "complete", fault = null, page, pid, owner, access;
const calls = [], active = new Set(); let maximum = 0;
const upstream = createServer(async (request, response) => {
  try {
    assert.equal(request.url, "/v1/chat/completions");
    assert.equal(request.headers.authorization, "Bearer synthetic-phase3-diagnostics-never-external");
    let raw = ""; for await (const chunk of request) raw += chunk;
    const body = JSON.parse(raw); calls.push({ model: body.model, stream: body.stream === true });
    active.add(response); maximum = Math.max(maximum, active.size); response.on("close", () => active.delete(response));
    if (mode === "pending") {
      response.writeHead(200, { "Content-Type": body.stream ? "text/event-stream" : "application/json" });
      response.write(body.stream ? `data: ${JSON.stringify({ id: "pending-stream", object: "chat.completion.chunk", created: 1, model: body.model, choices: [{ index: 0, delta: { content: "pending" }, finish_reason: null }] })}\n\n` : '{"id":"pending-nonstream",');
      return;
    }
    response.writeHead(200, { "Content-Type": "application/json" });
    response.end(JSON.stringify({ id: "phase3-formal", object: "chat.completion", created: 1, model: body.model, choices: [{ index: 0, message: { role: "assistant", content: "DIAGNOSTIC_OK" }, finish_reason: "stop" }], usage: { prompt_tokens: 2, completion_tokens: 1, total_tokens: 3 } }));
  } catch (error) { fault = String(error); response.writeHead(500); response.end(); }
});
await new Promise(resolve => upstream.listen(0, "127.0.0.1", resolve));
const facts = () => database(app.dbPath, String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]);pid=int(sys.argv[2]);uid=int(sys.argv[3]);q='SELECT r.request_id,r.request_source,r.status,d.request_transform_status,d.response_transform_status,CAST(d.primary_wallet_amount_picos AS TEXT),d.record_format_version FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.provider_id=? ORDER BY r.record_id';rows=c.execute(q,(pid,)).fetchall();debits=c.execute('SELECT r.request_id,CAST(c.amount_picos AS TEXT) FROM credit_transaction c JOIN request_record r ON r.record_id=c.request_record_id WHERE c.user_id=? AND c.kind=\'COST_DEBIT\' ORDER BY c.id',(uid,)).fetchall();print(json.dumps({'rows':rows,'debits':debits,'wallet':str(c.execute('SELECT available_amount_picos FROM credit_account WHERE user_id=?',(uid,)).fetchone()[0])}));c.close()`, [String(pid), String(owner)]);
try {
  const login = async role => app.ok(await app.api("POST", "/api/auth/login/password", { username: actors[role].username, password: actors[role].password }), `${role} login`);
  access = (await login("admin")).access_token; owner = actors.user.user_id;
  const manager = (await login("manager")).access_token, user = (await login("user")).access_token;
  const group = app.ok(await app.api("POST", "/api/admin/user-groups", { name: "Phase3 formal access", default_action: "ALLOW", rules: [], is_enabled: true }, access), "group");
  app.ok(await app.api("PATCH", `/api/admin/user/${owner}/groups`, { add_group_ids: [group.state.id], remove_group_ids: [] }, access), "consumer membership");
  app.ok(await app.api("POST", `/api/admin/user/${owner}/wallet/adjustments`, { operation_id: randomUUID(), operation: "ADD", amount_micros: 1_000_000, reason: "Synthetic phase3 diagnostic funding" }, access), "funding");
  const provider = app.ok(await app.api("POST", "/api/admin/provider", { name: "Phase3 real diagnostics", provider_key: "phase3-diagnostics", channel_type: "OPENAI_COMPATIBLE", channel_config: { channel_type: "OPENAI_COMPATIBLE", config: { base_url: `http://127.0.0.1:${upstream.address().port}/v1`, use_proxy: false, generation_api_policy: { default_api: "chat_completions", disabled_apis: [] } } } }, manager), "provider"); pid = provider.id;
  const credential = app.ok(await app.api("POST", `/api/admin/provider/${pid}/credentials`, { api_key: "synthetic-phase3-diagnostics-never-external", description: "loopback only" }, manager), "credential");
  const card = await createCurrentRateCard(app, access, { name: "Phase3 exact request charge", scene: "CONVERSATION", currency_code: "USD", pricing_schema_version: 5, pricing: { standard: { tier_mode: "NONE", base: { min_basis_quantity: "0", items: [{ selector: { kind: "REQUEST_COUNT" }, unit_price: { mode: "FLAT", amount_picos: "3000000000" }, charge_trigger: "UPSTREAM_SUCCESS" }] }, tiers: [] }, scheduled: null } });
  const models = [];
  for (let n = 1; n <= 5; n++) models.push(app.ok(await app.api("POST", "/api/admin/model", { provider_id: pid, public_name: `diagnostic-${n}`, upstream_model_name: `synthetic-${n}`, capabilities: ["CONVERSATION"], is_enabled: true, direct_access_enabled: true, billing_profiles: [{ scene: "CONVERSATION", accounting_mode: "WALLET_AND_COST", rate_card_id: card.id }] }, manager), "model"));
  const key = app.ok(await app.api("POST", "/api/me/keys", { name: "Phase3 selected consumer" }, user), "consumer Key");
  const settings = app.ok(await app.api("GET", "/api/admin/model-diagnostics/settings", undefined, access), "settings");
  app.ok(await app.api("PUT", "/api/admin/model-diagnostics/settings", { expected_revision: settings.revision, default_api_key_id: key.key.id }, access), "selected consumer");
  const backend = app.ok(await app.api("GET", "/api/admin/system/overview", undefined, access), "actual backend").runtime_state_backend;
  assert.equal(backend.runtime_configured_backend, report.runtime); assert.equal(backend.runtime_effective_backend, report.runtime); assert.equal(backend.fallback_reason, null);
  report.backend = backend;
  const opening = BigInt(facts().wallet);
  const endpoint = `/api/admin/provider/${pid}/diagnostics/execute`;
  const listPath = `/app/admin/provider/edit/${pid}`;
  page = await app.tab(); await page.viewport(1440, 1000); await page.login(actors.manager.username, actors.manager.password);
  const modelsTab = async () => { await page.navigate(listPath); await page.wait("!!document.querySelector('[role=tab]')", "provider tabs"); await page.click("[role=tab]", messages.providerEditPage.tabs.models); await page.wait(`document.body.textContent.includes(${JSON.stringify(label.checkAllModels)})`, "models tab"); };
  const bulk = async () => { await page.click("button", label.checkAllModels); await page.wait(`document.querySelector('[role=dialog]')?.textContent.includes(${JSON.stringify(label.maxRequests)})`, "real preview"); await page.click('[role=dialog] button', label.start); };
  await modelsTab(); await bulk();
  await page.wait("document.querySelectorAll('[data-diagnostic-status=success]').length>=5", "five real persisted successes");
  await wait(() => facts().rows.length === 5 && active.size === 0, "five actual Store commits");
  const completed = facts(); assert.equal(calls.length, 5);
  assert.ok(completed.rows.every(row => row[1] === "ADMIN_DIAGNOSTIC" && row[2] === "SUCCESS" && row[3] === "PASSTHROUGH" && row[4] === "PASSTHROUGH" && row[5] === "3000000000" && row[6] === 24));
  assert.equal(opening - BigInt(completed.wallet), 15_000_000_000n);
  report.checks.push("real preview/PREPARE, five UI dispatches and native V24 source/two states, exact five charges and wallet delta; preview closes without cancelling execution");
  const ordinary = await fetch(app.base + "/ai/chat/completions", { method: "POST", headers: { Authorization: `Bearer ${key.api_key}`, "Content-Type": "application/json" }, body: JSON.stringify({ model: "phase3-diagnostics/diagnostic-1", messages: [{ role: "user", content: "ordinary same selected Key" }] }) });
  assert.equal(ordinary.status, 200); await ordinary.json(); await wait(() => facts().rows.length === 6, "ordinary same-Key commit");
  assert.equal(facts().rows.filter(row => row[1] === "STANDARD").length, 1);

  mode = "pending"; const leaveStart = calls.length;
  await bulk(); await wait(() => active.size === 3, "three actual in-flight slots before leaving");
  assert.equal(calls.length - leaveStart, 3); await page.click('a[href="/app/admin/provider"]');
  await page.wait("!!document.querySelector('[role=alertdialog][data-state=open]')", "actual route-leave confirmation");
  await page.click('[role=alertdialog] button', messages.common.confirm);
  await page.wait("location.pathname==='/app/admin/provider'", "leave running provider");
  await wait(() => facts().rows.length === 9 && active.size === 0, "leave drains three cancelled facts");
  assert.equal(calls.length - leaveStart, 3); assert.equal(facts().rows.slice(-3).every(row => row[2] === "CANCELLED"), true);
  report.checks.push("ordinary same selected Key remains STANDARD; leaving page stops queued models, physically aborts all three local upstream calls and commits three CANCELLED graphs exactly once");

  await page.navigate(`${listPath}?diagnostic=advanced&model_id=${models[0].id}`);
  await page.wait("!!document.querySelector('[role=dialog] [role=checkbox]')", "advanced native selection");
  await page.click('[role=dialog] [role=combobox]'); await page.wait("!!document.querySelector('[role=option]')", "upstream credential options");
  const option = await page.eval("[...document.querySelectorAll('[role=option]')].find(node=>node.textContent.includes('loopback only'))?.textContent.trim()"); assert.ok(option); await page.click("[role=option]", option);
  await page.wait(`!![...document.querySelectorAll('[role=dialog] button')].find(node=>node.textContent.trim()===${JSON.stringify(label.start)}&&!node.disabled)`, "prepared preview ready");
  const closeStart = calls.length; await page.click('[role=dialog] button', label.start);
  await wait(() => active.size === 3, "advanced owns three real active requests");
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await page.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await page.wait("!!document.querySelector('[role=alertdialog][data-state=open]')", "explicit close confirmation"); await page.click('[role=alertdialog] button', messages.common.confirm);
  await page.wait("!document.querySelector('[role=dialog]')", "run closed");
  await wait(() => facts().rows.length === 12 && active.size === 0, "close commits three cancellations");
  assert.equal(calls.length - closeStart, 3); assert.equal(facts().rows.slice(-3).every(row => row[2] === "CANCELLED"), true);
  await page.viewport(390, 844); assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true); await page.screenshot("phase3-diagnostic-cancel-mobile");
  report.checks.push("actual advanced result close confirms and cancels three in-flight cases, prevents queued and second tool dispatch, mobile remains bounded");

  await page.viewport(1440, 1000); await modelsTab();
  let failedNetwork = 0;
  const broken = event => { const value = JSON.parse(event.data); if (value.method === "Fetch.requestPaused") { failedNetwork++; void page.send("Fetch.failRequest", { requestId: value.params.requestId, errorReason: "ConnectionReset" }); } };
  page.ws.addEventListener("message", broken); await page.send("Fetch.enable", { patterns: [{ urlPattern: `*${endpoint}`, requestStage: "Request" }] });
  const disconnectedStart = calls.length; await bulk();
  await page.wait("!document.querySelector('[data-diagnostic-status=running]') && !document.querySelector('[data-diagnostic-status=queued]')", "connection failure stops page queue");
  assert.ok(failedNetwork >= 1 && failedNetwork <= 3); assert.equal(calls.length, disconnectedStart);
  await page.send("Fetch.disable"); page.ws.removeEventListener("message", broken);
  await page.navigate(listPath); await page.wait("!!document.querySelector('[role=tab]')", "refresh clean provider view");
  assert.equal(await page.eval("[...Object.values(localStorage),...Object.values(sessionStorage)].some(value=>/execution_credential|CONVERSATION_TEXT_NON_STREAMING|synthetic-phase3/.test(value))"), false);
  report.checks.push("real browser transport failure halts remaining queue; refresh does not restore plans/results and browser storage contains no execution credential or report");

  const saved = facts(); assert.equal(saved.rows.length, 12); assert.equal(new Set(saved.rows.map(row => row[0])).size, 12);
  const ids = new Set(saved.rows.map(row => row[0])), debits = saved.debits.filter(row => ids.has(row[0]));
  assert.equal(new Set(debits.map(row => row[0])).size, debits.length);
  const charged = saved.rows.reduce((sum, row) => sum + BigInt(row[5]), 0n);
  assert.equal(debits.reduce((sum, row) => sum - BigInt(row[1]), 0n), charged); assert.equal(opening - BigInt(saved.wallet), charged);
  assert.equal(maximum, 3); assert.equal(fault, null); assert.deepEqual(page.errors, []);
  report.saved = { requests: saved.rows.length, debits: debits.length, charged_picos: charged.toString(), maximum_in_flight: maximum };
  const prepare = async () => {
    const selection = { intent: "PREVIEW", entry_kind: "MODEL_QUICK", model_id: models[0].id, provider_credential_id: credential.id };
    const preview = app.ok(await app.api("POST", `/api/admin/provider/${pid}/diagnostics/plan`, selection, manager), "current access preview");
    const prepared = app.ok(await app.api("POST", `/api/admin/provider/${pid}/diagnostics/plan`, { ...selection, intent: "PREPARE", preview_fingerprint: preview.fingerprint }, manager), "current access prepare");
    return { execution_credential: prepared.items.find(item => item.executable).execution_credential };
  };
  const preparedAccess = await prepare(), beforeDenied = calls.length;
  app.ok(await app.api("PATCH", `/api/admin/user/${owner}/groups`, { add_group_ids: [], remove_group_ids: [group.state.id] }, access), "revoke current model access");
  const denied = app.ok(await app.api("POST", endpoint, preparedAccess, manager), "prepared call rechecks current User groups").result;
  assert.equal(denied.status, "FAILED"); assert.deepEqual(denied.request_statuses, ["ERROR"]); assert.deepEqual(denied.persistence_statuses, ["INSERTED"]);
  assert.equal(denied.request_ids.length, 1);
  const rejected = app.ok(await app.api("GET", `/api/admin/request-records/${denied.request_ids[0]}/diagnostics`, undefined, manager), "saved permission rejection");
  assert.equal(rejected.request_source, "ADMIN_DIAGNOSTIC"); assert.equal(rejected.request_transform_status, "NOT_EXECUTED"); assert.equal(rejected.response_transform_status, "NOT_EXECUTED");
  assert.equal(calls.length, beforeDenied); assert.equal(facts().wallet, saved.wallet);
  app.ok(await app.api("PATCH", `/api/admin/user/${owner}/groups`, { add_group_ids: [group.state.id], remove_group_ids: [] }, access), "restore current access");
  const preparedKey = await prepare();
  app.ok(await app.api("POST", `/api/me/keys/${key.key.id}/revoke`, { expected_revision: key.key.revision }, user), "revoke prepared consumer Key");
  assert.equal((await app.api("POST", endpoint, preparedKey, manager)).status, 422);
  assert.equal(calls.length, beforeDenied); assert.deepEqual(facts(), saved);
  report.checks.push("prepared execution rechecks current User Group permission: one real undispatched NOT_EXECUTED/NOT_EXECUTED error and no charge; revoked prepared consumer Key rejects422 before dispatch");
  report.result = "passed"; console.log(JSON.stringify({ ...report, artifactDir: app.artifactDir }));
} catch (error) {
  report.error = String(error);
  if (page) try { writeFileSync(join(app.artifactDir, "phase3-diagnostics-failure-dom.json"), JSON.stringify({ page: await page.eval("({href:location.href,text:document.body.textContent})"), requests: page.requests, errors: page.errors, calls, active: active.size, fault }, null, 2), { mode: 0o600 }); await page.screenshot("phase3-diagnostics-failure"); } catch {}
  console.error(JSON.stringify({ error: String(error), artifactDir: app.artifactDir })); throw error;
} finally {
  writeFileSync(join(app.artifactDir, "database-refactor-phase3-diagnostics-report.json"), JSON.stringify(report, null, 2) + "\n", { mode: 0o600 });
  for (const response of active) response.destroy(); upstream.closeAllConnections(); await new Promise(resolve => upstream.close(resolve)); page?.close(); await app.close();
}
