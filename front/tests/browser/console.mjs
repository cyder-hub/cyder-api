#!/usr/bin/env node

// Built Vue + native current SQLite fixture + three roles + a loopback mock.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, root, wait, delay, database, totp, createCurrentRateCard, initializeFx } from "./helpers/nativeConsole.mjs";
import { hostedToolFixture, assertJointStatistics } from "./fixtures/hostedTool.mjs";

import { passwords } from "./flows/passwords.mjs";
import { statistics } from "./flows/statistics.mjs";
import { catalog } from "./flows/catalog.mjs";
import { performance } from "./flows/performance.mjs";
import { tableScrolling } from "./flows/tableScrolling.mjs";
import { diagnostics } from "./flows/diagnostics.mjs";
import { management } from "./flows/management.mjs";
import { keysCreditPricing } from "./flows/keysCreditPricing.mjs";
import { sensitivePayload } from "./flows/sensitivePayload.mjs";
import { run as providerAllowance } from "./flows/providerAllowance.mjs";
import { run as providerDetail } from "./flows/providerDetail.mjs";
import { run as personalLayout } from "./flows/personalLayout.mjs";
import { run as periodicPricing } from "./flows/periodicPricing.mjs";
import { run as imageModels } from "./flows/imageModels.mjs";
import { run as recordDetails } from "./flows/records.mjs";
import { run as operations } from "./flows/operations.mjs";
import { run as shell } from "./flows/shell.mjs";

import { run as audit_provider } from "./flows/audit/provider.mjs";
import { run as audit_model } from "./flows/audit/model.mjs";
import { run as audit_user } from "./flows/audit/user.mjs";
import { run as audit_pricing } from "./flows/audit/pricing.mjs";
import { run as audit_credit } from "./flows/audit/credit.mjs";
import { run as audit_diagnosticSelection } from "./flows/audit/diagnosticSelection.mjs";

const independentFixtures = Object.entries({ providerAllowance, providerDetail, personalLayout, periodicPricing, imageModels, records: recordDetails, operations, shell });
for (const [name, run] of independentFixtures) assert.equal(typeof run, "function", `browser fixture ${name}`);

const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
const env = await productionConsole({ controlledClock: true });
const { api, ok } = env;
const report = { passed: false, browser: env.version, production_router: true, native_database: true, viewports: [[1440,1000],[390,844]], checks: [] };
const calls = [], active = new Set();
let directoryReads = 0;
let mockFailure = null, testTab = null;
const upstream = createServer(async (request, response) => {
  try {
    assert.equal(request.headers.authorization, "Bearer synthetic-joint-upstream-key");
    if (request.method === "GET" && request.url === "/v1/models") {
      directoryReads++;
      response.writeHead(directoryReads === 1 ? 503 : 200, { "Content-Type": "application/json" });
      response.end(JSON.stringify(directoryReads === 1 ? { error: { message: "Synthetic directory failure" } } : { object: "list", data: [{ id: "Browser-Alpha", object: "model", created: 1, owned_by: "synthetic" }, { id: "Browser-Beta", object: "model", created: 1, owned_by: "synthetic" }] })); return;
    }
    let body = ""; for await (const chunk of request) body += chunk;
    const input = JSON.parse(body); calls.push(input);
    if (request.url === "/v1/responses") {
      assert.equal(input.tools[0].model, "synthetic-upstream-tool");
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(JSON.stringify({ id: "resp-joint-tool", object: "response", status: "completed", model: input.model, output: [{ id: "ig-joint", type: "image_generation_call", status: "completed", result: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=" }], usage: { input_tokens: 4, output_tokens: 2, total_tokens: 6, input_tokens_details: { cached_tokens: 0 } } })); return;
    }
    assert.equal(request.url, "/v1/chat/completions");
    const text = input.messages?.at(-1)?.content;
    if (text === "failure") { response.writeHead(503, { "Content-Type": "application/json" }); response.end(JSON.stringify({ error: { message: "SECRET_UPSTREAM_OTHER_USER_INTERNAL_ROUTE", type: "server_error" } })); return; }
    if (input.stream) {
      response.writeHead(200, { "Content-Type": "text/event-stream" });
      const chunk = { id: "chatcmpl-joint-stream", object: "chat.completion.chunk", created: 1, model: input.model, choices: [{ index: 0, delta: { role: "assistant", content: "pending" }, finish_reason: null }] };
      response.write(`data: ${JSON.stringify(chunk)}\n\n`); active.add(response); response.on("close", () => active.delete(response)); return;
    }
    response.writeHead(200, { "Content-Type": "application/json" });
    response.end(JSON.stringify({ id: "chatcmpl-joint", object: "chat.completion", created: 1, model: input.model, choices: [{ index: 0, message: { role: "assistant", content: typeof text === "string" && text.includes("[browser-redacted]") ? text : JSON.stringify(input).includes("DIAGNOSTIC_OK") ? "DIAGNOSTIC_OK" : "mock completion" }, finish_reason: "stop" }], ...(text === "unknown" ? {} : { usage: { prompt_tokens: 2, completion_tokens: 1, total_tokens: 3, prompt_tokens_details: { cached_tokens: 0 }, completion_tokens_details: { reasoning_tokens: 0 } } }) }));
  } catch (error) { mockFailure = error; response.writeHead(500); response.end("synthetic fixture failure"); }
});
await new Promise((yes) => upstream.listen(0, "127.0.0.1", yes));

try {
  const adminPassword = "Native browser administrator password 123";
  const admin = ok(await api("POST", "/api/auth/bootstrap", { password: adminPassword }), "bootstrap");
  let access = admin.access_token;
  await initializeFx(env, access);
  const approve = async (scope) => ok(await api("POST", "/api/auth/reauth", { scope, method: "password", password: adminPassword }, access), scope).approval_ticket;
  async function createUser(username) { return ok(await api("POST", "/api/admin/user", { username, nickname: username, currency_code: "USD", opening_balance_micros: 1_000_000, approval_ticket: await approve("user_create") }, access), "create User"); }
  const group = ok(await api("POST", "/api/admin/user-groups", { name: "Joint access", default_action: "ALLOW", rules: [], is_enabled: true }, access), "group");
  const alice = await createUser("jointalice"), bob = await createUser("jointbob"), manager = await createUser("jointmanager");
  async function membership(id, groups) { const path = `/api/admin/user/${id}/groups`, current = ok(await api("GET", path, undefined, access), "membership"); ok(await api("PATCH", path, { add_group_ids: groups.filter(id=>!current.group_ids.includes(id)), remove_group_ids: current.group_ids.filter(id=>!groups.includes(id)) }, access), "set membership"); }
  for (const id of [admin.subject.user_id, alice.user.id, manager.user.id]) await membership(id, [group.state.id]);
  const roleInput = (user, role, approval_ticket) => ({ role, expected_revision: user.revision, expected_credential_revision: user.credential_revision, approval_ticket });
  ok(await api("POST", `/api/admin/user/${manager.user.id}/role`, roleInput(manager.user, "manager", await approve("user_role_change")), access), "manager role");
  const login = async (username, password) => ok(await api("POST", "/api/auth/login/password", { username, password }), "login");
  const actors = [{ name: "admin", password: adminPassword, role: "admin", access }, { name: "jointmanager", password: manager.password, role: "manager", access: (await login("jointmanager", manager.password)).access_token }, { name: "jointalice", password: alice.password, role: "user", access: (await login("jointalice", alice.password)).access_token }];
  let bobAccess = (await login("jointbob", bob.password)).access_token;
  const provider = ok(await api("POST", "/api/admin/provider", { name: "Joint Provider", provider_key: "joint-provider", channel_type: "OPENAI", channel_config: { channel_type: "OPENAI", config: { base_url_override: `http://127.0.0.1:${upstream.address().port}/v1`, use_proxy: false, generation_api_policy: { default_api: "chat_completions", disabled_apis: [] } } } }, actors[1].access), "manager Provider");
  ok(await api("POST", `/api/admin/provider/${provider.id}/credentials`, { api_key: "synthetic-joint-upstream-key", description: "Synthetic local mock" }, actors[1].access), "manager credential");
  const model = ok(await api("POST", "/api/admin/model", { provider_id: provider.id, public_name: "org/中文-v1", upstream_model_name: "synthetic-upstream", capabilities: ["CONVERSATION", "EMBEDDING", "RERANK", "IMAGE_GENERATION", "IMAGE_EDIT"], is_enabled: true, direct_access_enabled: true, billing_profiles: [] }, actors[1].access), "manager model");
  const logical = ok(await api("POST", "/api/admin/logical_model", { public_name: "joint-logic", target_model_id: model.id, is_enabled: true, capability_policy: { mode: "FOLLOW_TARGET" } }, actors[1].access), "Logical Model");
  ok(await api("POST", `/api/admin/provider/${provider.id}/models/${model.id}/request-patches`, { provider_id: provider.id, model_id: model.id, request_contract: "CHAT_COMPLETIONS", suffix: "fast", enabled: true, expose_in_models: true, rules: [{ placement: "BODY", target: "/temperature", operation: "SET", value_json: 0.2 }] }, actors[1].access), "manager suffix");
  const usageKey = (direction, cache) => ({ measure: "TOKEN", direction, modality: "TEXT", cache, purpose: "STANDARD", scope: "COMPONENT" });
  const card = await createCurrentRateCard(env, access, { name: "Joint wallet", scene: "CONVERSATION", currency_code: "USD", pricing: { standard: { tier_mode: "NONE", base: { min_basis_quantity: "0", items: [["INPUT","UNCACHED"],["OUTPUT","NOT_APPLICABLE"]].map(([direction, cache]) => ({ selector: { kind: "USAGE", key: usageKey(direction, cache) }, unit_price: { mode: "FLAT", amount_picos: "1000000000000000" }, charge_trigger: null })) }, tiers: [] }, scheduled: null } });
  ok(await api("PUT", `/api/admin/model/${model.id}/billing-profile/CONVERSATION`, { expected_revision: 0, accounting_mode: "WALLET_AND_COST", rate_card_id: card.id }, access), "wallet profile");
  const key = ok(await api("POST", "/api/me/keys", { name: "Alice joint Key" }, actors[2].access), "Alice Key");
  const direct = "joint-provider/org/中文-v1";
  async function proxy(text, name = direct, stream = false, signal) { return fetch(env.base + "/ai/chat/completions", { method: "POST", headers: { Authorization: `Bearer ${key.api_key}`, "Content-Type": "application/json" }, body: JSON.stringify({ model: name, messages: [{ role: "user", content: text }], stream }), signal }); }
  const success = await proxy("success"); assert.equal(success.status, 200); await success.json();
  const failure = await proxy("failure", logical.public_name); assert.equal(failure.status, 503); await failure.json();
  const unknown = await proxy("unknown", direct + "-fast"); assert.equal(unknown.status, 200); await unknown.json();
  const abort = new AbortController(), stream = await proxy("cancel", direct, true, abort.signal); assert.equal(stream.status, 200); await stream.body.getReader().read(); abort.abort();
  const toolFixture = await hostedToolFixture(env, access, actors[1].access, actors[2].access, alice.user.id, key, card.id, `http://127.0.0.1:${upstream.address().port}`);
  const beforeAdvance = Date.now(); env.advanceToRealTime();
  for (const actor of actors) actor.access = (await login(actor.name, actor.password)).access_token;
  access = actors[0].access; bobAccess = (await login("jointbob", bob.password)).access_token;
  const nextDay = await proxy("next day"); assert.equal(nextDay.status, 200); await nextDay.json();
  let records;
  await wait(async () => { records = ok(await api("GET", "/api/me/request-records", undefined, actors[2].access), "records"); return records.items.length === 6; }, "six real request terminals across two days");
  assert.equal(records.items.filter((row) => row.received_at < beforeAdvance-23*60*60*1000).length, 5, "the child wall clock changed actual ingress timestamps");
  assert.equal(records.items.filter((row) => row.received_at >= beforeAdvance).length, 1);
  assert.deepEqual(new Set(records.items.map((row) => row.status)), new Set(["SUCCESS", "ERROR", "CANCELLED"]));
  const unknownUsage = records.items.find(row => row.requested_model_name === direct + "-fast").usage;
  assert.equal(unknownUsage.status, "FINAL_PARTIAL"); assert.equal(unknownUsage.known_input_tokens, null); assert.equal(unknownUsage.known_output_tokens, null);
  assert.doesNotMatch(JSON.stringify(records), /SECRET_UPSTREAM|synthetic-upstream/);
  const ledger = ok(await api("GET", "/api/me/credit-account/transactions", undefined, actors[2].access), "actual ledger");
  assert.ok(ledger.items.some((row) => row.kind === "COST_DEBIT" && row.request_id));
  assert.equal(ok(await api("GET", "/api/me/request-records", undefined, bobAccess), "Bob records").total, 0);
  assert.equal((await api("GET", `/api/me/request-records/${records.items[0].request_id}`, undefined, bobAccess)).status, 404);
  report.statistics = await assertJointStatistics(env, actors[2].access, alice.user.id, toolFixture.toolId, 6);
  report.controlled_clock = "child process realtime only; forward advance; monotonic clocks unchanged";
  const schema = database(env.dbPath, "import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps([r[0] for r in c.execute('SELECT version FROM __diesel_schema_migrations')]))"); assert.deepEqual(schema, ["20261106000000"]);
  console.log(JSON.stringify({ phase: "completed", checks_before: report.checks.length })); report.checks.push("real success/error/cancel/unknown evidence", "actual wallet debit and owned ledger association", "Bob HTTP isolation");

  const tab = await env.tab(); testTab = tab;
  await management({ app: env, page: tab, actors, messages, provider, model, report });
  console.log(JSON.stringify({ flow: "management", passed: true, checks: report.checks.length }));
  await diagnostics({ app: env, page: tab, actors, messages, provider, model, consumerKey: key.key, report });
  console.log(JSON.stringify({ flow: "diagnostics", passed: true, checks: report.checks.length }));
  await keysCreditPricing({ app: env, page: tab, actors, messages, userId: alice.user.id, report });
  console.log(JSON.stringify({ flow: "keysCreditPricing", passed: true, checks: report.checks.length }));
  await sensitivePayload({ app: env, page: tab, actors, messages, proxy, calls, report });
  console.log(JSON.stringify({ flow: "sensitivePayload", passed: true, checks: report.checks.length }));
  await performance({ app: env, page: tab, actors, messages, report });
  console.log(JSON.stringify({ flow: "performance", passed: true, checks: report.checks.length }));

  const pageContracts = [["", "[data-self-home]"],["statistics", "[data-self-statistics-totals]"],["records", "[data-self-records]"],["models", "[data-self-models]"],["keys", "[data-self-keys]"],["sensitive-content", "[data-self-sensitive-content]"],["profile", "#security"]];
  for (const actor of actors) {
    await tab.viewport(1440, 1000); await tab.login(actor.name, actor.password);
    for (const [width, height] of report.viewports) {
      await tab.viewport(width, height);
      for (const [path, selector] of pageContracts) {
        await tab.navigate(`/app/account${path ? "/"+path : ""}`); await tab.wait(`Boolean(document.querySelector(${JSON.stringify(selector)}))`, `${actor.role} ${path || "home"}`);
        await tab.wait("!document.querySelector('[data-self-error-context=query]')", "successful self read");
        assert.equal(await tab.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true, `${actor.role}/${path} width ${width}`);
        assert.equal(await tab.eval("Boolean(document.querySelector('a[href^=\"/app/admin/user/\"]'))"), false, "no personal User-detail links");
      }
      await tab.screenshot(`${actor.role}-${width}-profile`);
    }
    if (actor.role === "manager") {
      const before = tab.requests.length; await tab.navigate("/app/admin/settings"); await tab.wait("Boolean(document.querySelector('#model-diagnostics'))", "manager diagnostic settings");
      await tab.wait(`document.querySelector('#model-diagnostics')?.innerText.includes(${JSON.stringify(messages.settingsPage.modelDiagnostics.readOnly)})`, "diagnostic read-only state");
      assert.equal(await tab.eval("Boolean(document.querySelector('#diagnostic-consumer-key'))"), false);
      assert.equal(tab.requests.slice(before).some(({ url }) => /\/api\/admin\/user(?:[/?]|$)|\/api\/admin\/.*key.*options/.test(url)), false, "manager diagnostics do not list Users or Keys");
      console.log(JSON.stringify({ phase: "completed", checks_before: report.checks.length })); report.checks.push("manager read-only diagnostics without User/Key queries");
    }
    await tab.logout();
  }
  assert.deepEqual(tab.errors, []);
  console.log(JSON.stringify({ phase: "completed", checks_before: report.checks.length })); report.checks.push("three roles/seven personal pages including profile/desktop and mobile");

  await tab.login("jointalice", alice.password);
  for (const [width, height] of report.viewports) {
    await tab.viewport(width, height); await tab.navigate("/app/account/models");
    await tab.wait("Boolean(document.querySelector('[data-open-connection]'))", "name connection entry");
    await tab.click("[data-open-connection]"); await tab.wait("Boolean(document.querySelector('[data-connection-code]'))", "guide code");
    const readCount = () => tab.requests.filter(({ url }) => url.includes("/api/me/models/connection?")).length;
    const before = readCount(), generatedBefore = calls.length;
    for (const language of ["cURL", "Python", "TypeScript"]) {
      await tab.click(`[data-connection-language] [role=radio][value="${language.toLowerCase()}"]`);
      await tab.wait("Boolean(document.querySelector('[data-connection-code]'))", `${language} source`);
      const code = await tab.eval("document.querySelector('[data-connection-code]').textContent"); assert.match(code, /CYDER_API_KEY/);
      await tab.click("[data-connection-copy]");
      try { await tab.wait(`navigator.clipboard.readText().then(value => value === ${JSON.stringify(code)})`, "native clipboard exact source"); }
      catch (error) {
        report.clipboard_observation = await tab.eval(`navigator.clipboard.readText().then(value => ({ language: ${JSON.stringify(language)}, expected_length: ${code.length}, actual_length: value.length, first_difference: [...value].findIndex((char,index) => char !== [...${JSON.stringify(code)}][index]), focused: document.hasFocus(), visibility: document.visibilityState, copied_toast: document.body.innerText.includes(${JSON.stringify(messages.selfConnection.copied)}) }))`);
        throw error;
      }
      assert.equal(await tab.eval("document.querySelectorAll('[data-connection-install], [data-connection-run]').length"), 0);
    }
    await tab.click('[data-connection-mode] [role=radio][value="stream"]');
    await tab.wait("document.querySelector('[data-connection-code]')?.textContent.includes('stream')", "stream template");
    await tab.click('[data-connection-cell] [role=radio][value="OPENAI:EMBEDDING"]');
    assert.equal(await tab.eval("document.querySelector('[data-connection-mode] [value=ordinary]')?.getAttribute('aria-checked') === 'true'"), true, "utility resets stream mode");
    assert.equal(readCount(), before, "local cell/mode/language choices do not query capabilities");
    assert.equal(calls.length, generatedBefore, "guide and clipboard do not invoke inference");
    for (const name of [direct + "-fast", "joint-logic", direct]) {
      await tab.click(`[data-connection-name] [role=radio][value="${name.replaceAll('"', '\\"')}"]`);
      await tab.wait(`document.querySelector('[data-connection-name] [aria-checked="true"]')?.value === ${JSON.stringify(name)} && Boolean(document.querySelector('[data-connection-code]'))`, "exact selected name source");
      const requests = tab.requests.filter(({ url }) => url.includes("/api/me/models/connection?")); assert.equal(new URL(requests.at(-1).url).searchParams.get("name"), name);
      const code = await tab.eval("document.querySelector('[data-connection-code]').textContent"); assert.ok(code.includes(name), "whole selected name reaches source");
    }
    assert.equal(await tab.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true, "guide fits viewport");
    await tab.screenshot(`user-${width}-guide`); await tab.click("[data-self-connection-guide] button", messages.common.close);
    await tab.wait("!document.querySelector('[data-self-connection-guide]')", "guide cleanup");
  }
  // A requested capability read retires old examples after access changes.
  await tab.viewport(1440, 1000); await tab.navigate("/app/account/models"); await tab.wait("Boolean(document.querySelector('[data-open-connection]'))", "guide before access change");
  await tab.click("[data-open-connection]"); await tab.wait("Boolean(document.querySelector('[data-connection-code]'))", "guide before current group removal");
  await membership(alice.user.id, []);
  await tab.click(`[data-connection-name] [role=radio][value="${direct + '-fast'}"]`);
  await tab.wait(`!document.querySelector('[data-connection-code]') && document.querySelector('[data-self-connection-guide] [role=alert]')?.textContent.includes(${JSON.stringify(messages.selfConnection.errors.unavailable)})`, "next capability read clears revoked model code");
  await tab.click('[data-self-connection-guide] [role=alert] button', messages.common.retry);
  await tab.wait(`!document.querySelector('[data-self-connection-guide]') && document.body.innerText.includes(${JSON.stringify(messages.selfConnection.errors.changed)})`, "explicit retry refreshes access and clears guide with safe explanation");
  assert.equal(await tab.eval("Boolean(document.querySelector('[data-open-connection]'))"), false);
  assert.equal((await api("GET", `/api/me/models/connection?name=${encodeURIComponent(direct)}`, undefined, actors[2].access)).status, 404);
  await membership(alice.user.id, [group.state.id]);
  console.log(JSON.stringify({ phase: "completed", checks_before: report.checks.length })); report.checks.push("requested capability read hides revoked code and explicit retry refreshes directory access with safe explanation");
  const errorRecord = records.items.find((row) => row.status === "ERROR");
  await tab.navigate(`/app/account/records?request_id=${errorRecord.request_id}`);
  await tab.wait("Boolean(document.querySelector('[data-self-error-context=history]'))", "historical failure guidance");
  assert.equal(await tab.eval("document.body.innerText.includes('SECRET_UPSTREAM')"), false);
  await tab.click("[data-self-error-action=CONTACT_ADMIN]");
  await tab.wait(`document.body.innerText.includes(${JSON.stringify(errorRecord.request_id)})`, "real associated Request ID");
  await tab.screenshot("user-historical-error");
  await tab.navigate("/app/account/records?request_id=ffffffff-ffff-ffff-ffff-ffffffffffff");
  await tab.wait("Boolean(document.querySelector('[data-self-error-context=query]'))", "unavailable locator");
  assert.equal(await tab.eval("Boolean(document.querySelector('[data-self-error-context=history]'))"), false);
  await tab.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await tab.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await tab.wait("!document.querySelector('[data-slot=sheet-content]')", "record drawer dismissed");
  await tab.logout();
  console.log(JSON.stringify({ phase: "completed", checks_before: report.checks.length })); report.checks.push("native clipboard/source only", "direct/suffix/Logical exact names", "local guide selection without inference", "historical/current failure separation");

  // Role changes invalidate old access while preserving the User's assets.
  const managerBefore = ok(await api("GET", `/api/admin/user/${manager.user.id}`, undefined, access), "manager before downgrade");
  const assetSnapshot = () => database(env.dbPath, "import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);u=int(sys.argv[2]);print(json.dumps({'keys':c.execute('SELECT COUNT(*) FROM api_key WHERE user_id=?',(u,)).fetchone()[0],'balance':c.execute('SELECT CAST(available_amount_picos AS TEXT) FROM credit_account WHERE user_id=?',(u,)).fetchone()[0]}))", [String(manager.user.id)]);
  const assets = assetSnapshot(); await tab.login("jointmanager", manager.password);
  await tab.navigate("/app/admin/settings"); await tab.wait("Boolean(document.querySelector('#model-diagnostics'))", "manager before role change");
  ok(await api("POST", `/api/admin/user/${manager.user.id}/role`, roleInput(managerBefore, "user", await approve("user_role_change")), access), "downgrade");
  assert.equal((await api("GET", "/api/me", undefined, actors[1].access)).status, 401);
  await tab.eval("window.dispatchEvent(new Event('focus'))"); await tab.wait("location.pathname === '/app/login'", "old browser session rejected");
  await tab.login("jointmanager", manager.password); await tab.navigate("/app/admin/settings");
  await tab.wait(`document.body.innerText.includes(${JSON.stringify(messages.account.forbiddenTitle)})`, "downgraded admin page rejected");
  assert.deepEqual(assetSnapshot(), assets);
  const managerAfter = ok(await api("GET", `/api/admin/user/${manager.user.id}`, undefined, access), "manager after downgrade");
  ok(await api("POST", `/api/admin/user/${manager.user.id}/role`, roleInput(managerAfter, "manager", await approve("user_role_change")), access), "restore manager");
  await tab.navigate("/app/login"); await tab.login("jointmanager", manager.password); await tab.logout();
  console.log(JSON.stringify({ phase: "completed", checks_before: report.checks.length })); report.checks.push("role downgrade/upgrade rejects old access and preserves wallet/Keys");

  // A second real tab holds a successful old-account response during A -> B.
  const other = await env.tab(); await tab.login("jointalice", alice.password);
  await other.navigate("/app/account/models"); await other.wait("Boolean(document.querySelector('[data-open-connection]'))", "other Alice tab");
  let paused; const held = new Promise((yes) => { paused = yes; });
  other.ws.addEventListener("message", (event) => { const msg = JSON.parse(event.data); if (msg.method === "Fetch.requestPaused") paused(msg.params.requestId); });
  await other.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/me/statistics/current", requestStage: "Response" }] });
  await other.navigate("/app/account/statistics"); const heldId = await Promise.race([held, delay(20_000).then(() => { throw new Error("statistics response interception was not reached"); })]);
  await tab.send("Page.bringToFront"); await tab.logout(); await tab.login("jointbob", bob.password);
  // Abort can invalidate a paused CDP request; either outcome must keep it off UI.
  try { await other.send("Fetch.continueResponse", { requestId: heldId }); } catch { /* Already cancelled by account verification. */ }
  await other.send("Fetch.disable"); await other.send("Page.bringToFront"); await other.eval("window.dispatchEvent(new Event('focus'))");
  await other.wait("!document.body.innerText.includes('Alice joint Key') && !document.querySelector('[data-connection-code]')", "late Alice state discarded");
  await other.navigate("/app/account/models"); await other.wait(`document.body.innerText.includes(${JSON.stringify(messages.selfModels.empty)})`, "other tab verifies Bob");
  assert.equal(await other.eval("Boolean(document.querySelector('[data-open-connection]'))"), false);
  await other.screenshot("other-tab-bob-isolation"); await other.logout();
  console.log(JSON.stringify({ phase: "completed", checks_before: report.checks.length })); report.checks.push("real multi-tab delayed response A/B isolation");

  // Chrome virtual time belongs to its target; discard it before timed auth flows.
  const statisticsTab = await env.tab();
  await statistics({ app: env, page: statisticsTab, actors, messages, report });
  await statisticsTab.send("Target.closeTarget", { targetId: (await statisticsTab.send("Target.getTargetInfo")).targetInfo.targetId });
  statisticsTab.close();
  console.log(JSON.stringify({ flow: "statistics", passed: true, checks: report.checks.length }));
  await catalog({ app: env, page: tab, actors, messages, provider, card, calls, report });
  console.log(JSON.stringify({ flow: "catalog", passed: true, checks: report.checks.length }));
  await tableScrolling({ app: env, page: tab, actors, provider, model, card, proxy, report });
  console.log(JSON.stringify({ flow: "tableScrolling", passed: true, checks: report.checks.length }));

  async function otpFields(code) {
    for (let index = 0; index < 6; index++) {
      assert.equal(await tab.eval(`(() => { const node = [...document.querySelectorAll('[data-slot=drawer-content] input, [data-slot=dialog-content] input')].filter(node => node.type !== 'hidden' && node.type !== 'password')[${index}]; if (!node) return false; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(node,${JSON.stringify(code[index])}); node.dispatchEvent(new Event('input',{bubbles:true})); return true; })()`), true, "OTP slot");
    }
  }
  for (const actor of actors) {
    await tab.viewport(actor.role === "user" ? 390 : 1440, actor.role === "user" ? 844 : 1000); await tab.login(actor.name, actor.password);
    await tab.navigate("/app/account/profile"); await tab.wait("Boolean(document.querySelector('#security'))", "personal security");
    await tab.click("#security button", messages.securityPage.totp.enable); await tab.wait("Boolean(document.querySelector('[data-slot=drawer-content] input[type=password]'))", "authenticator password");
    await tab.fill("[data-slot=drawer-content] input[type=password]", actor.password); await tab.click("[data-slot=drawer-content] button", messages.securityPage.setup.continue);
    await tab.wait("Boolean(document.querySelector('[data-slot=drawer-content] code'))", "authenticator setup");
    const secret = await tab.eval("document.querySelector('[data-slot=drawer-content] code').textContent.trim()"); assert.match(secret, /^[A-Z2-7]+$/);
    await otpFields(totp(secret)); await tab.click("[data-slot=drawer-content] button", messages.securityPage.setup.confirm);
    await tab.wait("document.querySelectorAll('[data-slot=drawer-content] li').length === 10", "one-time recovery codes");
    await tab.click("[data-slot=drawer-content] [role=checkbox]"); await tab.click("[data-slot=drawer-content] button", messages.securityPage.setup.finish);
    await tab.wait("!document.querySelector('[data-slot=drawer-content]')", "saved recovery dismissal");
    await tab.click("#security button", messages.securityPage.totp.disable); await tab.wait("Boolean(document.querySelector('[data-slot=dialog-content] input[name=totp]'))", "authenticator disable code");
    await otpFields(totp(secret, 1)); await tab.click("[data-slot=dialog-content] button", messages.securityPage.disable.action);
    await tab.wait(`!![...document.querySelectorAll('#security button')].find(node => node.textContent.trim() === ${JSON.stringify(messages.securityPage.totp.enable)})`, "authenticator disabled");
    assert.equal(await tab.eval(`document.body.innerText.includes(${JSON.stringify(secret)})`), false); assert.equal(env.log().includes(secret), false);
    await tab.logout();
  }
  assert.deepEqual(tab.errors, []); assert.deepEqual(other.errors, []);
  console.log(JSON.stringify({ phase: "completed", checks_before: report.checks.length })); report.checks.push("three roles real browser TOTP enroll/recovery acknowledgement/disable");
  await passwords({ app: env, page: tab, actors, messages, report });
  console.log(JSON.stringify({ flow: "passwords", passed: true, checks: report.checks.length }));
  report.audit_fixtures = [];
  for (const [name, run] of [["provider", audit_provider], ["model", audit_model], ["user", audit_user], ["pricing", audit_pricing], ["credit", audit_credit], ["diagnosticSelection", audit_diagnosticSelection]]) {
    await run(); report.audit_fixtures.push(name);
    console.log(JSON.stringify({ flow: `audit-${name}`, passed: true }));
  }
  report.checks.push("six independent native browser fixtures retain saved receipts, exact wallet/plan/User/model/Source/settings identities and one-write recovery under post-commit failures");
  report.independent_fixtures = [];
  for (const [name, run] of independentFixtures) {
    await run(); report.independent_fixtures.push(name);
    report.checks.push(`independent native fixture: ${name}`);
    console.log(JSON.stringify({ flow: name, passed: true }));
  }
  report.passed = true;
} catch (error) {
  if (testTab) try { await testTab.screenshot("failure"); } catch { /* Page may have closed. */ }
  report.error = String(error);
  if (testTab) writeFileSync(join(env.artifactDir, "failure-diagnostics.json"), JSON.stringify({ url: await testTab.eval("location.href").catch(() => null), requests: testTab.requests.filter(item => new URL(item.url).pathname.startsWith("/api/")), errors: testTab.errors }, null, 2), { mode: 0o600 });
  console.error(error); process.exitCode = 1;
} finally {
  for (const response of active) response.destroy();
  await new Promise((yes) => { upstream.close(yes); upstream.closeAllConnections(); });
  if (mockFailure) { console.error(mockFailure); process.exitCode = 1; report.passed = false; }
  await env.close(); writeFileSync(join(env.artifactDir, "results.json"), JSON.stringify(report, null, 2) + "\n", { mode: 0o600 });
  console.log(JSON.stringify({ ...report, artifacts: env.artifactDir }));
}
