#!/usr/bin/env node
// Current31 product/router/UI and real Chrome; source28 cutover identities are private fixtures.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { rmSync } from "node:fs";
import { createServer as createHttpServer } from "node:http";
import { delay, initializeFx, createCurrentRateCard, productionConsole } from "./helpers/productionConsole.mjs";
const redisUrl=process.argv.find(value=>value.startsWith("--redis-url="))?.slice("--redis-url=".length)??null;
const app=await productionConsole({cutover:true,redisUrl});
const { base, temporary, api }=app;
const adminPassword=app.cutoverSessions.find(session=>session.role==="admin").password;
const expectOk=app.ok;
let tab;
let historyUpstream;
try {
  const admin = expectOk(await api("POST", "/api/auth/login/password", { username: "admin", password: adminPassword }), "admin login");
  const adminAccess = admin.access_token;
  const group = expectOk(await api("POST", "/api/admin/user-groups", { name: "Browser access", description: null, default_action: "ALLOW", is_enabled: true, rules: [] }, adminAccess), "create group");
  const policy = expectOk(await api("GET", "/api/admin/user-groups/default", undefined, adminAccess), "default state");
  expectOk(await api("PUT", "/api/admin/user-groups/default", { expected_revision: policy.revision, group_id: group.state.id }, adminAccess), "set default");
  async function createUser(username) {
    const approval = expectOk(await api("POST", "/api/auth/reauth", { scope: "user_create", method: "password", password: adminPassword }, adminAccess), "admin approval");
    return expectOk(await api("POST", "/api/admin/user", { username, nickname: username, currency_code: "USD", opening_balance_micros: 1_000_000, approval_ticket: approval.approval_ticket }, adminAccess), "create user");
  }
  const alice = await createUser("consolealice");
  const aliceMembership = expectOk(await api("GET", `/api/admin/user/${alice.user.id}/groups`, undefined, adminAccess), "Alice membership");
  assert.deepEqual(aliceMembership.group_ids, [group.state.id], "new User joins the current default group");
  const nextPolicy = expectOk(await api("GET", "/api/admin/user-groups/default", undefined, adminAccess), "default state after create");
  expectOk(await api("PUT", "/api/admin/user-groups/default", { expected_revision: nextPolicy.revision, group_id: null }, adminAccess), "clear default");
  const bob = await createUser("consolebob");
  const bobMembership = expectOk(await api("GET", `/api/admin/user/${bob.user.id}/groups`, undefined, adminAccess), "Bob membership");
  assert.deepEqual(bobMembership.group_ids, [], "clearing the default affects only future Users");
  const historicalId = app.cutoverSessions.find(session=>session.role==="user").user_id;
  const historicalUser = expectOk(await api("GET", `/api/admin/user/${historicalId}`, undefined, adminAccess), "historical User");
  assert.equal(historicalUser.role, "user");
  if (!historicalUser.is_enabled) {
    expectOk(await api("PUT", `/api/admin/user/${historicalId}`, {
      expected_revision: historicalUser.revision, nickname: historicalUser.nickname, is_enabled: true,
      rate_limit_rpm: historicalUser.rate_limit_rpm, max_concurrent_requests: historicalUser.max_concurrent_requests,
    }, adminAccess), "enable retained User for the isolated browser fixture");
  }
  const resetApproval = expectOk(await api("POST", "/api/auth/reauth", { scope: "user_password_reset", method: "password", password: adminPassword }, adminAccess), "password reset approval");
  const historicalReset = expectOk(await api("POST", `/api/admin/user/${historicalId}/password/reset`, { expected_credential_revision: historicalUser.credential_revision, approval_ticket: resetApproval.approval_ticket }, adminAccess), "historical User password");
  const initialKeyPolicy = expectOk(await api("GET", "/api/admin/user-key-policy", undefined, adminAccess), "Key policy");
  expectOk(await api("PUT", "/api/admin/user-key-policy", { expected_revision: initialKeyPolicy.revision, max_keys_per_user: 2 }, adminAccess), "set browser Key limit");
  const aliceLogin = expectOk(await api("POST", "/api/auth/login/password", { username: "consolealice", password: alice.password }), "Alice login");
  const bobLogin = expectOk(await api("POST", "/api/auth/login/password", { username: "consolebob", password: bob.password }), "Bob login");
  const historicalLogin = expectOk(await api("POST", "/api/auth/login/password", { username: historicalUser.username, password: historicalReset.password }), "historical login");
  assert.equal((await api("GET", "/api/admin/user-groups", undefined, aliceLogin.access_token)).status, 403);
  // Step29 intentionally clears the historical request. Produce new native
  // evidence through the real proxy, then revoke its Key before self reads.
  await initializeFx({ api, ok: expectOk }, adminAccess);
  historyUpstream = createHttpServer(async (request, response) => {
    let raw="";for await(const chunk of request)raw+=chunk;const input=JSON.parse(raw);
    assert.equal(request.url,"/v1/chat/completions");
    response.writeHead(200,{"Content-Type":"application/json"});
    response.end(JSON.stringify({id:"native-console-history",object:"chat.completion",created:1,model:input.model,choices:[{index:0,message:{role:"assistant",content:"DIAGNOSTIC_OK"},finish_reason:"stop"}],usage:{prompt_tokens:2,completion_tokens:1,total_tokens:3,prompt_tokens_details:{cached_tokens:0}}}));
  });
  await new Promise(resolve=>historyUpstream.listen(0,"127.0.0.1",resolve));
  const historyProvider=expectOk(await api("POST","/api/admin/provider",{name:"Native console history",provider_key:"native-console-history",channel_type:"OPENAI_COMPATIBLE",channel_config:{channel_type:"OPENAI_COMPATIBLE",config:{base_url:`http://127.0.0.1:${historyUpstream.address().port}/v1`,use_proxy:false,generation_api_policy:{default_api:"chat_completions",disabled_apis:[]}}}},adminAccess),"native history Provider");
  expectOk(await api("POST",`/api/admin/provider/${historyProvider.id}/credentials`,{api_key:"synthetic-console-history-key"},adminAccess),"native history credential");
  const historyCard=await createCurrentRateCard(app,adminAccess,{name:"Native history price",scene:"CONVERSATION",currency_code:"USD",pricing_schema_version:5,pricing:{standard:{tier_mode:"NONE",base:{min_basis_quantity:"0",items:[{selector:{kind:"REQUEST_COUNT"},unit_price:{mode:"FLAT",amount_picos:"3000000000"},charge_trigger:"UPSTREAM_SUCCESS"}]},tiers:[]},scheduled:null}});
  expectOk(await api("POST",`/api/admin/user/${historicalId}/wallet/adjustments`,{operation_id:randomUUID(),operation:"ADD",amount_micros:1000000,reason:"Synthetic native history funding"},adminAccess),"native history funding");
  const historyModel=expectOk(await api("POST","/api/admin/model",{provider_id:historyProvider.id,public_name:"native-history",upstream_model_name:"synthetic-native-history",capabilities:["CONVERSATION"],is_enabled:true,direct_access_enabled:true,billing_profiles:[{scene:"CONVERSATION",accounting_mode:"WALLET_AND_COST",rate_card_id:historyCard.id}]},adminAccess),"native history model");
  const historicalMembership=expectOk(await api("GET",`/api/admin/user/${historicalId}/groups`,undefined,adminAccess),"history membership");
  expectOk(await api("PATCH",`/api/admin/user/${historicalId}/groups`,{add_group_ids:[group.state.id],remove_group_ids:[]},adminAccess),"history model access");
  const historyKey=expectOk(await api("POST","/api/me/keys",{name:"Native revoked history"},historicalLogin.access_token),"history own Key");
  const historyResponse=await fetch(base+"/ai/chat/completions",{method:"POST",headers:{Authorization:`Bearer ${historyKey.api_key}`,"Content-Type":"application/json"},body:JSON.stringify({model:"native-console-history/native-history",messages:[{role:"user",content:"Synthetic native history"}]})});
  assert.equal(historyResponse.status,200);await historyResponse.json();
  for(let attempt=0;attempt<100;attempt++) {
    const rows=expectOk(await api("GET","/api/me/request-records",undefined,historicalLogin.access_token),"history committed");
    if(rows.total===1)break;
    assert.ok(attempt<99,"native history must commit before revoke");await delay(50);
  }
  expectOk(await api("POST",`/api/me/keys/${historyKey.key.id}/revoke`,{expected_revision:historyKey.key.revision},historicalLogin.access_token),"revoke native historical Key");
  // The built console is complemented by a real formal diagnostic on the
  // same product/router, using the admin-selected owned Key and fixed manager.
  const diagnosticKey=expectOk(await api("POST","/api/me/keys",{name:"Native formal diagnostic"},historicalLogin.access_token),"formal consumer Key");
  const diagnosticSettings=expectOk(await api("GET","/api/admin/model-diagnostics/settings",undefined,adminAccess),"formal settings");
  expectOk(await api("PUT","/api/admin/model-diagnostics/settings",{expected_revision:diagnosticSettings.revision,default_api_key_id:diagnosticKey.key.id},adminAccess),"admin selects formal consumer");
  const fixedManager=app.cutoverSessions.find(session=>session.role==="manager");
  const managerAccess=expectOk(await api("POST","/api/auth/login/password",{username:fixedManager.username,password:fixedManager.password}),"fixed manager formal login").access_token;
  const planPath=`/api/admin/provider/${historyProvider.id}/diagnostics/plan`;
  const selection={intent:"PREVIEW",entry_kind:"MODEL_QUICK",model_id:historyModel.id};
  const preview=expectOk(await api("POST",planPath,selection,managerAccess),"formal preview");
  const prepared=expectOk(await api("POST",planPath,{...selection,intent:"PREPARE",preview_fingerprint:preview.fingerprint},managerAccess),"formal prepare");
  const diagnosticItem=prepared.items.find(item=>item.case_id==="CONVERSATION_TEXT_NON_STREAMING");assert.ok(diagnosticItem);
  const diagnostic=expectOk(await api("POST",`/api/admin/provider/${historyProvider.id}/diagnostics/execute`,{execution_credential:diagnosticItem.execution_credential},managerAccess),"real formal execute");
  assert.equal(diagnostic.result.status,"SUCCEEDED");assert.equal(diagnostic.result.billing_confirmed,true);assert.equal(diagnostic.result.request_ids.length,1);assert.deepEqual(diagnostic.result.persistence_statuses,["INSERTED"]);
  const aliceModels = expectOk(await api("GET", "/api/me/models", undefined, aliceLogin.access_token), "Alice catalog");
  const bobModels = expectOk(await api("GET", "/api/me/models", undefined, bobLogin.access_token), "Bob no-group catalog");
  assert.equal(bobModels.total, 0);
  const retained = expectOk(await api("GET", "/api/me/request-records", undefined, historicalLogin.access_token), "retained self records");
  const revokedRecord=retained.items.find(row=>row.key_name==="Native revoked history");
  assert.ok(revokedRecord, "a revoked historical Key remains readable to its User");
  assert.equal((await api("GET", `/api/me/request-records/${revokedRecord.request_id}`, undefined, aliceLogin.access_token)).status, 404, "other User UUID is hidden");

  tab = await app.tab();
  await tab.navigate("/app/login");
  const waitFor = async (expression, label) => { for (let n = 0; n < 160; n += 1) { try { if (await tab.eval(expression)) return; } catch { /* Navigation. */ } await delay(100); } throw new Error(`timeout ${label}: url=${await tab.eval("location.href")} body=${await tab.eval("document.body?.innerText.slice(0, 400)")} requests=${JSON.stringify(tab.requests.slice(-5))} exceptions=${JSON.stringify(tab.errors.slice(-3))}`); };
  const navigate = async (path) => { await tab.send("Page.navigate", { url: `${base}${path}` }); };
  const fill = async (selector, value) => {
    assert.equal(await tab.eval(`(() => { const input = document.querySelector(${JSON.stringify(selector)}); if (!input) return false; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, ${JSON.stringify(value)}); input.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`), true, `field ${selector}`);
  };
  async function login(username, password) {
    await waitFor("Boolean(document.querySelector('input[autocomplete=username]'))", "login form");
    await fill("input[autocomplete=username]", username); await fill("input[autocomplete=current-password]", password);
    await tab.eval("document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
    await waitFor("location.pathname === '/app/account'", `${username} account`);
  }
  await login("admin", adminPassword);
  await navigate("/app/admin/user-groups");
  await waitFor("document.body.innerText.includes('Browser access')", "group management screen");
  await navigate("/app/account");
  await waitFor("Boolean(document.querySelector('[data-self-home]'))", "admin account home");
  await tab.eval("document.querySelector('button[aria-label=\"Account menu\"]').click()");
  await waitFor("Boolean(document.querySelector('[role=menuitem]'))", "identity menu");
  await tab.eval("[...document.querySelectorAll('[role=menuitem]')].find((node) => node.textContent.includes('Log out this session')).click()");
  await waitFor("location.pathname === '/app/login'", "admin logout");
  await login("consolealice", alice.password);
  const userRequestStart = tab.requests.length;
  await waitFor("Boolean(document.querySelector('[data-self-overview]'))", "Alice home overview");
  for (const route of ["records", "models", "keys"]) {
    await navigate(`/app/account/${route}`);
    await waitFor(`Boolean(document.querySelector('[data-self-${route}]'))`, `Alice ${route} page`);
  }
  await waitFor("document.body.innerText.includes('Keys in use')", "Key count");
  await tab.eval("[...document.querySelectorAll('button')].find((node) => node.textContent.trim() === 'Create Key').click()");
  await waitFor("Boolean(document.querySelector('#self-key-name'))", "self Key create form");
  await fill("#self-key-name", "browser-first");
  await tab.eval("document.querySelector('#self-key-create').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))");
  await waitFor("document.body.innerText.includes('Save this Key now') && Boolean(document.querySelector('[role=dialog] textarea'))", "one-time Key secret");
  const secretInspection = await tab.eval("[...document.querySelectorAll('[role=dialog]')].map((dialog) => ({ title: dialog.querySelector('[data-slot=dialog-title]')?.textContent ?? '', lengths: [...dialog.querySelectorAll('textarea')].map((node) => node.value.length) }))");
  assert.equal(secretInspection.some((dialog) => dialog.title.includes("Save this Key now") && dialog.lengths.some((length) => length > 20)), true, JSON.stringify(secretInspection));
  const issuedSecret = await tab.eval("[...document.querySelectorAll('[role=dialog] textarea')].find((node) => node.value.length > 20)?.value ?? ''");
  assert.ok(issuedSecret.length > 20, "the one-time Key response is visible only in the live dialog");
  const secretInBrowserStorage = await tab.eval(`(() => {
    const secret = ${JSON.stringify(issuedSecret)};
    const values = (storage) => Array.from({ length: storage.length }, (_, index) => storage.getItem(storage.key(index)) ?? "");
    return [...values(localStorage), ...values(sessionStorage)].some((value) => value.includes(secret));
  })()`);
  assert.equal(secretInBrowserStorage, false, "one-time Key secret must not enter browser storage");
  await navigate("/app/account/records");
  await waitFor("location.pathname === '/app/account/records' && !document.querySelector('[role=dialog] textarea')", "leaving the one-time Key dialog clears secret");
  expectOk(await api("POST", "/api/me/keys", { name: "browser-second" }, aliceLogin.access_token), "second Key");
  const loweredPolicy = expectOk(await api("GET", "/api/admin/user-key-policy", undefined, adminAccess), "Key policy before lower");
  expectOk(await api("PUT", "/api/admin/user-key-policy", { expected_revision: loweredPolicy.revision, max_keys_per_user: 1 }, adminAccess), "lower Key limit");
  const overLimit = expectOk(await api("GET", "/api/me/keys", undefined, aliceLogin.access_token), "over-limit Keys");
  assert.equal(overLimit.total, 2);
  assert.equal((await api("POST", `/api/me/keys/${overLimit.items[0].id}/rotate`, { expected_revision: overLimit.items[0].revision }, aliceLogin.access_token)).status, 409, "N>L rejects rotation");
  await navigate("/app/account/keys");
  await waitFor("document.body.innerText.includes('2 of 1 Keys in use')", "over-limit Key UI");
  assert.equal(await tab.eval("[...document.querySelectorAll('[data-self-keys] button')].filter((node) => node.textContent.trim() === 'Rotate').every((node) => node.disabled)"), true);
  expectOk(await api("POST", `/api/me/keys/${overLimit.items[0].id}/revoke`, { expected_revision: overLimit.items[0].revision }, aliceLogin.access_token), "revoke to release slot");
  await navigate("/app/account/keys");
  await waitFor("document.body.innerText.includes('1 of 1 Keys in use')", "Key slot released");
  assert.equal(await tab.eval("[...document.querySelectorAll('[data-self-keys] button')].some((node) => node.textContent.trim() === 'Rotate' && !node.disabled)"), true);
  await navigate("/app/account/models");
  await waitFor("Boolean(document.querySelector('[data-self-models] [data-model-card]'))", "Alice models");
  const visibleModelCount = await tab.eval("document.querySelectorAll('[data-self-models] [data-model-card]').length");
  const paidModelCount = aliceModels.items.filter((item) => item.billing !== "FREE" && item.scenes.some(scene => scene.status === "METERED")).length;
  const priceEntryCount = await tab.eval("[...document.querySelectorAll('[data-self-models] [data-model-card] button')].filter((node) => node.getAttribute('aria-label') === 'Price details').length");
  assert.equal(priceEntryCount, paidModelCount, "only metered wallet prices expose price details");
  if (visibleModelCount > 0) {
    await tab.eval("Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (value) => { window.__copiedModelName = value; } } })");
    await tab.eval("document.querySelector('[data-self-models] [data-model-card] [data-copy-model-name]').click()");
    await waitFor("typeof window.__copiedModelName === 'string'", "direct model name copy");
    const copiedName = await tab.eval("window.__copiedModelName");
    assert.ok(aliceModels.items.some((item) => item.direct_names.includes(copiedName)), "only a server-authorized direct identity is copied");
  }
  if (paidModelCount > 0) {
    const focused = await tab.eval("(() => { const button = [...document.querySelectorAll('[data-self-models] button')].find((node) => node.getAttribute('aria-label') === 'Price details'); const wasActive = document.activeElement === button; button.blur(); button.focus(); return { wasActive, active: document.activeElement === button, disabled: button.disabled, expanded: button.getAttribute('aria-expanded') }; })()");
    await delay(150);
    const focusState = await tab.eval("(() => { const button = [...document.querySelectorAll('[data-self-models] button')].find((node) => node.getAttribute('aria-label') === 'Price details'); return { expanded: button.getAttribute('aria-expanded') }; })()");
    assert.equal(focusState.expanded, "true", `price focus did not open: ${JSON.stringify({ ...focused, ...focusState })}`);
    await waitFor("Boolean(document.querySelector('[data-slot=popover-content]'))", "keyboard price popover");
    await tab.eval("document.activeElement.blur()");
  }
  await tab.send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  for (const route of ["", "/records", "/models", "/keys"]) {
    await navigate(`/app/account${route}`);
    await waitFor(`location.pathname === '/app/account${route}' && Boolean(document.querySelector('.app-page'))`, `mobile ${route || 'home'}`);
    assert.equal(await tab.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true, `mobile ${route || 'home'} must fit viewport`);
    if (route === "/models" && paidModelCount > 0) {
      await waitFor("Boolean(document.querySelector('[data-self-models] button[aria-label=\"Price details\"]'))", "mobile price trigger");
      await tab.send("Emulation.setTouchEmulationEnabled", { enabled: true });
      const point = await tab.eval("(() => { const button = [...document.querySelectorAll('[data-self-models] button')].find((node) => node.getAttribute('aria-label') === 'Price details'); button.scrollIntoView({ block: 'center' }); const rect = button.getBoundingClientRect(); return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 }; })()");
      await tab.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [point] });
      await tab.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
      await waitFor("Boolean(document.querySelector('[data-slot=popover-content]'))", "touch price popover");
      await tab.send("Emulation.setTouchEmulationEnabled", { enabled: false });
    }
  }
  assert.deepEqual(tab.requests.slice(userRequestStart).filter((entry) => entry.url.includes("/api/admin/")), [], "User browser made no admin requests");
  await tab.eval("document.querySelector('button[aria-label=\"Account menu\"]').click()");
  await waitFor("Boolean(document.querySelector('[role=menuitem]'))", "Alice identity menu");
  await tab.eval("[...document.querySelectorAll('[role=menuitem]')].find((node) => node.textContent.includes('Log out this session')).click()");
  await waitFor("location.pathname === '/app/login'", "Alice logout");
  await login("consolebob", bob.password);
  await navigate("/app/account/models");
  await waitFor("document.body.innerText.includes('No visible models')", "Bob no-group model state");
  assert.equal(await tab.eval("document.body.innerText.includes('Browser access')"), false, "Alice group content cannot survive account switch");
  await tab.eval("document.querySelector('button[aria-label=\"Account menu\"]').click()");
  await waitFor("Boolean(document.querySelector('[role=menuitem]'))", "Bob identity menu");
  await tab.eval("[...document.querySelectorAll('[role=menuitem]')].find((node) => node.textContent.includes('Log out this session')).click()");
  await waitFor("location.pathname === '/app/login'", "Bob logout");
  await login(historicalUser.username, historicalReset.password);
  await navigate("/app/account/records");
  await waitFor("document.querySelectorAll('[data-self-record-item]').length > 0", "retained mobile records");
  await tab.eval("document.querySelector('[data-self-record-item]').click()");
  await waitFor("document.body.innerText.includes('Request overview') && document.body.innerText.includes('API Key used')", "retained record overview");
  assert.deepEqual(tab.errors, [], `browser exceptions: ${JSON.stringify(tab.errors)}`);
  assert.equal(app.log().includes(alice.password) || app.log().includes(bob.password) || app.log().includes(historicalReset.password), false, "one-time passwords must not enter server logs");
  assert.equal(app.log().includes(issuedSecret), false, "one-time Key secret must not enter server logs");
  console.log(JSON.stringify({ passed: true, real_router: true, migrated_sqlite: true, catalog_cache: redisUrl ? "redis" : "memory", default_group: true, users: 3, pages: 4, historical_detail: true, formal_diagnostic: true, mobile: true, no_admin_user_requests: true }));
} catch (error) {
  console.error(error);
  console.error(`related_events=${JSON.stringify(app.log().split("\n").filter((line) => /cache.reload_finished|models_catalog_self_heal_failed/i.test(line)).map((line) => line.slice(0, 1000)).slice(-4))}`);
  console.error("product_logs_omitted=true");
  process.exitCode = 1;
 } finally {
  tab?.close();
  if(historyUpstream){historyUpstream.closeAllConnections();await new Promise(resolve=>historyUpstream.close(resolve));}
  await app.close();
  if (process.env.CYDER_KEEP_BROWSER_SOURCE) console.error(`fixture_path=${temporary}`);
  else rmSync(temporary, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
