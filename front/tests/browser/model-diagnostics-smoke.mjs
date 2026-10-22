#!/usr/bin/env node

// Formal model diagnostics browser acceptance. Runs only against the built UI,
// a local mocked Manager API, and local Chrome; it never calls a provider.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(fileURLToPath(new URL("../../", import.meta.url)));
const distRoot = join(root, "dist");
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const temporaryRoot = mkdtempSync(join(tmpdir(), "cyder-model-diagnostics-smoke-"));
statSync(join(distRoot, "index.html"));

const models = Array.from({ length: 5 }, (_, index) => ({
  id: 11 + index, version_id: 111 + index, provider_id: 7, revision: 1,
  public_name: `diagnostic-model-${index + 1}`, upstream_model_name: `upstream-${index + 1}`,
  is_enabled: true, direct_access_enabled: false,
  capabilities: ["CONVERSATION"], default_image_tool_model_id: null, billing_profiles: [],
  channel_operations: [{ operation: "CONVERSATION", executable: true, failure: null }],
}));
const credentials = Array.from({ length: 2 }, (_, index) => ({
  id: 21 + index, provider_id: 7, credential_form: "API_KEY", description: `upstream-${index + 1}`,
  key_prefix: `sk-up-${index + 1}`, key_last4: `000${index + 1}`, is_enabled: true,
  created_at: 1, updated_at: 2,
}));
const consumerKeys = [{
  id: 31, current_version_id: 311, revision: 1, name: "diagnostic-consumer",
  description: null, key_prefix: "cyder", key_last4: "0031", is_enabled: true,
  expires_at: null, created_at: 1, updated_at: 2,
}];
const provider = {
  id: 7, current_version_id: 71, revision: 3, provider_key: "openai-main", name: "OpenAI Main",
  balance_query_config: null, is_enabled: true, deleted_at: null, created_at: 1, updated_at: 2,
  credential_selection_mode: "QUEUE", channel_type: "OPENAI", config_structure_version: 2,
  channel_config: { channel_type: "OPENAI", config: { base_url_override: null, use_proxy: false,
    generation_api_policy: { default_api: "responses", disabled_apis: ["chat_completions"] } } },
};
const definition = {
  config_structure_version: 2, channel_type: "OPENAI", rules_version: 5,
  credential_form: "API_KEY", config_shape: "KNOWN_API_ROOT", options_shape: "NONE",
  default_base_url: "https://api.openai.com/v1", allows_base_url_override: true,
  model_discovery: { supported: true, public_catalog: false },
  apis: [
    { id: "responses", request_contract: "RESPONSES", operations: ["CONVERSATION"], supports_streaming: true, is_default_generation: true, auth: "BEARER_API_KEY", endpoint: "/responses", constraint_policy: "OPENAI", response_adapter: "RESPONSES" },
    { id: "chat_completions", request_contract: "CHAT_COMPLETIONS", operations: ["CONVERSATION"], supports_streaming: true, is_default_generation: false, auth: "BEARER_API_KEY", endpoint: "/chat/completions", constraint_policy: "OPENAI", response_adapter: "CHAT_COMPLETIONS" },
  ],
};
const caseRequests = new Map([
  ["CONVERSATION_TEXT_NON_STREAMING", 1], ["CONVERSATION_TEXT_STREAMING", 1],
  ["CONVERSATION_TOOL_NON_STREAMING", 2], ["CONVERSATION_TOOL_STREAMING", 2],
  ["CONVERSATION_MULTI_TURN", 2], ["CONVERSATION_VISION", 1], ["CONVERSATION_REASONING", 1],
]);
const state = {
  settings: { default_api_key_id: null, default_api_key: null, availability: "UNCONFIGURED", revision: 1, updated_at: 1 },
  cdpMessages: [], httpPaths: [], active: 0, maximum: 0, executeCount: 0, aborted: 0, planIntents: [], browserErrors: [], executeDelay: 500,
};

function json(res, status, data) {
  res.writeHead(status, { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" });
  res.end(JSON.stringify(status < 400 ? { code: 0, data } : data));
}
function readBody(req) {
  return new Promise((resolve) => { let value = ""; req.on("data", (chunk) => { value += chunk; }); req.on("end", () => resolve(value ? JSON.parse(value) : {})); });
}
function plan(body) {
  const selectedModels = body.entry_kind === "ALL_MODELS" ? models : [models.find((item) => item.id === body.model_id) ?? models[0]];
  const selections = body.entry_kind === "MODEL_ADVANCED"
    ? body.api_case_selections ?? body.api_ids.map((api_id) => ({ api_id, case_ids: body.case_ids }))
    : [{ api_id: "responses", case_ids: ["CONVERSATION_TEXT_NON_STREAMING"] }];
  const items = selectedModels.flatMap((model) => selections.flatMap(({ api_id: api, case_ids: cases }) => cases.map((caseId) => ({
    case_id: caseId, model_id: model.id, model_version_id: model.version_id, model_name: model.public_name,
    provider_credential_id: body.provider_credential_id ?? 21,
    api: { channel_type: "OPENAI", api_id: api }, executable: true,
    max_requests: caseRequests.get(caseId) ?? 1, involved_images: caseId === "CONVERSATION_VISION" ? 1 : 0,
    ...(body.intent === "PREPARE" ? { execution_credential: `${api}:${caseId}:${model.id}:${Date.now()}:${body.entry_kind}` } : {}),
  }))));
  return {
    intent: body.intent, entry_kind: body.entry_kind, provider_id: 7, provider_version_id: 71,
    fingerprint: "browser-preview-fingerprint", max_requests: items.reduce((sum, item) => sum + item.max_requests, 0),
    involved_images: items.reduce((sum, item) => sum + item.involved_images, 0),
    consumer: { api_key_id: 31, name: "diagnostic-consumer", key_prefix: "cyder", key_last4: "0031" }, items,
  };
}

const mime = new Map([[".html", "text/html; charset=utf-8"], [".js", "text/javascript; charset=utf-8"], [".css", "text/css; charset=utf-8"], [".svg", "image/svg+xml"], [".woff2", "font/woff2"]]);
const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const path = url.pathname; state.httpPaths.push(path); state.httpPaths = state.httpPaths.slice(-50);
  if (path === "/api/auth/bootstrap/status") return json(res, 200, { initialized: true });
  if (path === "/api/auth/access") return json(res, 200, { access_token: "browser-token", subject: { user_id: 1, username: "admin", nickname: "Administrator", role: "admin", is_enabled: true }, reauth: { scope: "secret_governance", method: "password", verified_until: 4_000_000_000 } });
  if (path === "/api/admin/performance-logs/status") return json(res, 200, { collector: { enabled: false, state: "DISABLED", losses: { queue_full: 0, byte_limit: 0, invalid_event: 0, after_close: 0, io_unconfirmed: 0, shutdown_unconfirmed: 0 }, tail_loss_unknown: true }, files: 0, disk_bytes: 0, available_file_time_range: { from_ms: null, to_ms: null, basis: "FILE_CREATION_UTC" }, export_active: false, max_compressed_bytes: 67108864, max_source_files: 256 });
  if (path === "/api/admin/provider/channel-definitions") return json(res, 200, [definition]);
  if (path === "/api/admin/provider/summary/list") return json(res, 200, [{ id: 7, provider_key: provider.provider_key, name: provider.name, is_enabled: true, channel_type: "OPENAI", balance_query_available: false }]);
  if (path === "/api/admin/provider/balance-query/options") return json(res, 200, { auth_types: ["BEARER_API_KEY"], currency_registry: { published_at: "2026-09-22T00:00:00Z", snapshot_at: "2026-09-22T00:00:00Z", active_codes: ["USD"] } });
  if (path === "/api/admin/provider/7/detail") return json(res, 200, { provider, models, provider_credentials: credentials, request_patch_variants: [] });
  if (path === "/api/admin/model/list") return json(res, 200, models);
  if (path === "/api/admin/user") return json(res, 200, { items: [{ id: 11, username: "diagnostics", nickname: "Diagnostics", role: "user", has_password: true, credential_revision: 1, is_enabled: true, wallet: { currency_code: "USD", available_amount_micros: 1_000_000 } }], total: 1 });
  if (path === "/api/admin/user/11/keys") return json(res, 200, { items: [{ ...consumerKeys[0], user_id: 11, credential_id: 311, can_reveal: false }], total: 1 });
  if (path === "/api/admin/model-diagnostics/settings" && req.method === "GET") return json(res, 200, state.settings);
  if (path === "/api/admin/model-diagnostics/settings" && req.method === "PUT") {
    const body = await readBody(req);
    state.settings = { default_api_key_id: body.default_api_key_id, default_api_key: consumerKeys[0], availability: "AVAILABLE", revision: state.settings.revision + 1, updated_at: Date.now() };
    return json(res, 200, state.settings);
  }
  if (path === "/api/admin/provider/7/diagnostics/plan") {
    const body = await readBody(req);
    state.planIntents.push(body.intent);
    return json(res, 200, plan(body));
  }
  if (path === "/api/admin/provider/7/diagnostics/execute") {
    const body = await readBody(req);
    state.active += 1; state.executeCount += 1; state.maximum = Math.max(state.maximum, state.active);
    const executionIndex = state.executeCount;
    let settled = false;
    res.on("close", () => {
      if (!settled) {
        settled = true;
        state.aborted += 1;
        state.active -= 1;
      }
    });
    await new Promise((resolve) => setTimeout(resolve, state.executeDelay));
    if (settled) return;
    settled = true;
    state.active -= 1;
    const caseId = body.execution_credential.split(":")[1];
    const result = { status: "SUCCEEDED", assertion_status: "PASSED", request_ids: [`request-${executionIndex}`], request_statuses: ["SUCCESS"], persistence_statuses: ["INSERTED"], billing_confirmed: true, known_costs: [{ currency: "USD", amount_picos: executionIndex === 1 ? "1" : "900719925474099300000" }], unknown_cost_request_count: executionIndex % 4 === 0 ? 1 : 0, component_count: 1, input_tokens: 2, output_tokens: 1, elapsed_ms: state.executeDelay, error: null, failure_code: null };
    if (body.execution_credential.endsWith(":MODEL_ADVANCED") && caseId === "CONVERSATION_TEXT_NON_STREAMING") {
      result.status = "FAILED"; result.assertion_status = "FAILED";
      result.persistence_statuses = ["FAILED"]; result.billing_confirmed = false;
    }
    if (body.execution_credential.endsWith(":MODEL_ADVANCED") && caseId === "CONVERSATION_TEXT_STREAMING") {
      delete result.assertion_status; delete result.request_statuses;
      delete result.persistence_statuses; delete result.billing_confirmed;
    }
    return json(res, 200, { case_id: caseId, result });
  }
  if (path.startsWith("/api/")) return json(res, 200, []);
  const prefix = "/app/";
  if (path.startsWith(prefix) && path !== prefix) {
    const candidate = join(distRoot, normalize(path.slice(prefix.length)));
    try { if (statSync(candidate).isFile()) { res.writeHead(200, { "content-type": mime.get(extname(candidate)) ?? "application/octet-stream" }); return res.end(readFileSync(candidate)); } } catch {}
  }
  res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  res.end(readFileSync(join(distRoot, "index.html")));
});

await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const appPort = server.address().port;
const probe = createServer(); await new Promise((resolve) => probe.listen(0, "127.0.0.1", resolve));
const debugPort = probe.address().port; await new Promise((resolve) => probe.close(resolve));
const chrome = spawn(chromeBinary, ["--headless=new", "--disable-gpu", "--disable-dev-shm-usage", "--disable-background-networking", "--no-proxy-server", "--no-first-run", "--no-default-browser-check", `--remote-debugging-port=${debugPort}`, "--remote-debugging-address=127.0.0.1", `--user-data-dir=${join(temporaryRoot, "profile")}`, "--lang=en-US", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
let chromeStderr = ""; chrome.stderr.on("data", (chunk) => { chromeStderr += chunk; });
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function poll(path, init) { const deadline = Date.now() + 10_000; while (Date.now() < deadline) { try { const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init); if (response.ok) return response.json(); } catch {} await delay(80); } throw new Error(`CDP timeout ${path}`); }
class Cdp {
  constructor(url) { this.ws = new WebSocket(url); this.id = 0; this.pending = new Map(); this.ready = new Promise((resolve, reject) => { this.ws.onopen = resolve; this.ws.onerror = reject; }); this.ws.onmessage = (event) => { const message = JSON.parse(event.data); state.cdpMessages.push({ id: message.id, method: message.method, error: message.error, url: message.params?.request?.url, failure: message.params?.errorText }); state.cdpMessages = state.cdpMessages.slice(-20); if (!message.id) { if (message.method === "Runtime.exceptionThrown") state.browserErrors.push(message.params?.exceptionDetails?.text ?? "exception"); if (message.method === "Runtime.consoleAPICalled" && message.params?.type === "error") state.browserErrors.push(message.params.args?.map((arg) => arg.value ?? arg.description).join(" ")); return; } const pending = this.pending.get(message.id); if (!pending) return; this.pending.delete(message.id); message.error ? pending.reject(new Error(message.error.message)) : pending.resolve(message.result); }; }
  async send(method, params = {}) {
    await this.ready; const id = ++this.id;
    const value = new Promise((resolve, reject) => {
      const timer = setTimeout(() => { this.pending.delete(id); reject(new Error(`CDP command timeout: ${method} ${params.url ?? ""}`)); }, method === "Page.navigate" ? 60_000 : 15_000);
      this.pending.set(id, { resolve: value => { clearTimeout(timer); resolve(value); }, reject: error => { clearTimeout(timer); reject(error); } });
    });
    state.cdpMessages.push({ sentId: id, sentMethod: method }); this.ws.send(JSON.stringify({ id, method, params })); return value;
  }
  close() { for (const item of this.pending.values()) item.reject(new Error("CDP session closed")); this.pending.clear(); this.ws.close(); }
}

let cdp;
const evidence = {};
try {
  await poll("/json/version");
  const target = await poll("/json/new?about:blank", { method: "PUT" });
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await Promise.all([cdp.send("Page.enable"), cdp.send("Runtime.enable"), cdp.send("Network.enable")]);
  const evaluate = async (expression) => { const result = await cdp.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (result.exceptionDetails) throw new Error(result.exceptionDetails.text); return result.result.value; };
  const waitFor = async (expression, label, timeout = 15_000) => { const deadline = Date.now() + timeout; while (Date.now() < deadline) { if (await evaluate(expression)) return; await delay(70); } throw new Error(`timeout: ${label}\n${await evaluate("document.body.innerText")}`); };
  const textNode = (selector, text) => `[...document.querySelectorAll(${JSON.stringify(selector)})].find((node) => node.textContent?.trim().includes(${JSON.stringify(text)}))`;
  const click = async (expression) => {
    const point = await evaluate(`(() => { const node=${expression}; if(!node)return null; node.scrollIntoView({block:'center'}); const rect=node.getBoundingClientRect(); return {x:rect.left+rect.width/2,y:rect.top+rect.height/2}; })()`);
    if (!point) return false;
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", x: point.x, y: point.y, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: point.x, y: point.y, button: "left", clickCount: 1 });
    return true;
  };
  const clickText = (selector, text) => click(textNode(selector, text));
  const key = async (name, code, number) => { await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: name, code, windowsVirtualKeyCode: number }); await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: name, code, windowsVirtualKeyCode: number }); };
  const viewport = async (width, height, mobile) => { await cdp.send("Emulation.setDeviceMetricsOverride", { width, height, screenWidth: width, screenHeight: height, deviceScaleFactor: 1, mobile }); await cdp.send("Emulation.setTouchEmulationEnabled", { enabled: mobile, maxTouchPoints: 1 }); };
  const navigate = async (path, width = 1440, height = 900, mobile = false) => { await cdp.send("Page.bringToFront"); await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/app/admin/${path}` }); await waitFor("document.readyState === 'complete'", path); await viewport(width, height, mobile); };

  assert.equal((await fetch(`http://127.0.0.1:${appPort}/app/admin/settings`)).status, 200, "fixture HTTP readiness");
  await waitFor("document.readyState === 'complete'", "initial browser target");
  await navigate("settings#model-diagnostics", 390, 844, true);
  await waitFor("document.body.innerText.includes('Diagnostic consumer')", "settings diagnostics");
  assert.equal(await evaluate("(() => { const node=document.querySelector('#diagnostic-consumer-key'); node?.focus(); return document.activeElement===node; })()"), true);
  await key("Enter", "Enter", 13);
  await waitFor(`Boolean(${textNode("[role=option]", "diagnostic-consumer")})`, "consumer option");
  await evaluate(`(() => { const node=${textNode("[role=option]", "diagnostic-consumer")}; node?.focus(); return document.activeElement===node; })()`);
  await key("Enter", "Enter", 13);
  assert.deepEqual(await evaluate(`(() => { const node=${textNode("button", "Save Changes")}; if(!node)return null; node.click(); return {disabled:node.disabled}; })()`), { disabled: false });
  await waitFor("document.body.innerText.includes('Available')", "saved diagnostic consumer");
  assert.equal(state.settings.default_api_key_id, 31);
  evidence.settings = { saved: true, viewport: 390 };

  await navigate("provider/edit/7", 1440, 900, false);
  await waitFor("location.pathname === '/app/admin/provider/edit/7' && document.body.innerText.includes('Provider configuration')", "provider detail loaded");
  await waitFor(`Boolean(${textNode("[role=tab]", "Models")})`, "provider tabs");
  await evaluate(`(() => { const tab=${textNode("[role=tab]", "Models")}; if (!tab) return false; tab.focus(); return true; })()`);
  await key("Enter", "Enter", 13);
  await waitFor(`Boolean(${textNode("button", "Check all models")})`, "bulk model diagnostic");
  await clickText("button", "Check all models");
  await waitFor("document.body.innerText.includes('Maximum requests') && document.body.innerText.includes('5')", "bulk preview");
  const beforeBulkStartPlans = state.planIntents.length;
  assert.deepEqual(await evaluate(`(() => { const nodes=[...document.querySelectorAll('button')].filter((node)=>node.textContent?.trim().includes('Start diagnostic')); const node=nodes.at(-1); if(!node)return null; node.click(); return {disabled:node.disabled}; })()`), { disabled: false });
  await waitFor("document.body.innerText.includes('Diagnostic finished: 5 succeeded')", "bulk completion", 20_000);
  assert.equal(state.maximum, 3, "browser dispatch must use exactly three global slots");
  assert.equal(state.executeCount, 5);
  assert.deepEqual(state.planIntents.slice(beforeBulkStartPlans), ["PREPARE"], "bulk start must prepare the displayed preview without silently re-previewing");
  evidence.bulk = { requests: state.executeCount, maximumInFlight: state.maximum };

  await evaluate(`(() => { const node=${textNode("button", "More")}; if(!node)return false; node.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,button:0,pointerType:'mouse'})); node.click(); return true; })()`);
  await waitFor(`Boolean(${textNode("[role=menuitem]", "Advanced diagnostic")})`, "advanced menu item");
  await clickText("[role=menuitem]", "Advanced diagnostic");
  await waitFor("document.body.innerText.includes('Disabled by policy') && document.body.innerText.includes('Up to 2 request(s)')", "advanced defaults");
  const checked = await evaluate("document.querySelectorAll('[role=dialog] [role=checkbox][data-state=checked]').length");
  assert.equal(checked, 10, "two APIs each select their four default conversation cases");
  await evaluate(`(() => { const node=${textNode("button", "Select one enabled upstream credential")}; node?.focus(); return document.activeElement===node; })()`);
  await key("Enter", "Enter", 13);
  await waitFor(`Boolean(${textNode("[role=option]", "upstream-1")})`, "advanced credential option");
  await evaluate(`(() => { const node=${textNode("[role=option]", "upstream-1")}; node?.focus(); return document.activeElement===node; })()`);
  await key("Enter", "Enter", 13);
  await waitFor("document.body.innerText.includes('Maximum requests:') || document.body.innerText.includes('Maximum requests')", "advanced preview");
  const beforeAdvancedStartPlans = state.planIntents.length;
  const beforeAdvanced = state.executeCount;
  assert.deepEqual(await evaluate(`(() => { const nodes=[...document.querySelectorAll('button')].filter((node)=>node.textContent?.trim().includes('Start diagnostic')); const node=nodes.at(-1); if(!node)return null; node.click(); return {disabled:node.disabled}; })()`), { disabled: false });
  await waitFor(`Boolean(${textNode("button", "Run again")})`, "advanced completed", 20_000);
  assert.equal(state.planIntents[beforeAdvancedStartPlans], "PREPARE", "advanced start must prepare the displayed preview fingerprint");
  await evaluate("document.querySelector('[role=dialog] details')?.setAttribute('open', '')");
  assert.equal(await evaluate("document.body.innerText.includes('Request outcome') && document.body.innerText.includes('Diagnostic assertion') && document.body.innerText.includes('Billing evidence')"), true);
  assert.equal(await evaluate("document.body.innerText.includes('900719925.4740993') && document.body.innerText.includes('unknown/incomplete')"), true);
  assert.equal(await evaluate("Boolean(document.querySelector('[role=dialog] details:first-of-type [data-diagnostic-receipt=RECEIVED]')) && Boolean(document.querySelector('[role=dialog] details:first-of-type [data-diagnostic-assertion=FAILED]')) && Boolean(document.querySelector('[role=dialog] details:first-of-type [data-diagnostic-billing=UNCONFIRMED]'))"), true);
  assert.equal(await evaluate("document.querySelector('[role=dialog] details:first-of-type').innerText.includes('Successful request') && document.querySelector('[role=dialog] details:first-of-type').innerText.includes('Evidence write failed')"), true);
  assert.equal(await evaluate("document.querySelectorAll('[role=dialog] [data-diagnostic-dispatch=UNKNOWN]').length"), 8);
  await evaluate("document.querySelector('[role=dialog] details:nth-of-type(2)')?.setAttribute('open', '')");
  assert.equal(await evaluate("Boolean(document.querySelector('[role=dialog] details:nth-of-type(2) [data-diagnostic-assertion=UNKNOWN]')) && Boolean(document.querySelector('[role=dialog] details:nth-of-type(2) [data-diagnostic-billing=UNKNOWN]'))"), true);
  await viewport(390, 844, true);
  assert.equal(await evaluate("document.documentElement.scrollWidth <= innerWidth+1"), true);
  const artifactDir = join(tmpdir(), "cyder-pre1-03-task37", "browser-artifacts"); mkdirSync(artifactDir, { recursive: true, mode: 0o700 });
  const screenshot = await cdp.send("Page.captureScreenshot", { format: "png" }); writeFileSync(join(artifactDir, "diagnostic-results-mobile.png"), Buffer.from(screenshot.data, "base64"), { mode: 0o600 });
  await viewport(1440, 900, false);
  evidence.results = { separateFactAxes: true, missingFieldsUnknown: true, artifactDir, cases: state.executeCount - beforeAdvanced, requestLinks: await evaluate("document.querySelectorAll('a[href*=" + JSON.stringify("request_id") + "]').length") };

  const beforeCancel = state.executeCount;
  await evaluate(`(() => { const node=${textNode("button", "Run again")}; node?.click(); return Boolean(node); })()`);
  await waitFor(`Boolean(${textNode("button", "Interrupt")})`, "advanced rerun running");
  { const deadline = Date.now() + 5_000; while (state.active < 3 && Date.now() < deadline) await delay(20); }
  assert.equal(state.active, 3, "advanced cancellation observes three real in-flight HTTP requests");
  await evaluate(`(() => { const node=${textNode("button", "Interrupt")}; node?.click(); return Boolean(node); })()`);
  await waitFor(`Boolean(${textNode("button", "Back to configuration")})`, "advanced interrupted");
  const afterCancel = state.executeCount; await delay(900);
  assert.equal(state.executeCount, afterCancel, "interrupt prevents future dispatch");
  assert.ok(afterCancel - beforeCancel <= 3, "only active slots may have started before interrupt");
  assert.equal(state.aborted, 3, "all active browser requests must be physically aborted");
  await evaluate("document.querySelector('[role=dialog] details')?.setAttribute('open', '')");
  assert.equal(await evaluate("Boolean(document.querySelector('[role=dialog] [data-diagnostic-receipt=UNKNOWN]')) && document.querySelector('[role=dialog]').innerText.includes('does not confirm')"), true, "interrupted active request retains dispatch/billing uncertainty");
  console.log(JSON.stringify({ stage: "cancel_verified" }));
  evidence.cancel = { started: afterCancel - beforeCancel, aborted: state.aborted };

  state.executeDelay = 2_000;
  const beforeClose = state.executeCount;
  await evaluate(`(() => { const node=${textNode("button", "Run again")}; node?.click(); return Boolean(node); })()`);
  await waitFor(`Boolean(${textNode("button", "Interrupt")})`, "rerun active");
  { const deadline = Date.now()+5_000; while(state.active < 3 && Date.now()<deadline) await delay(20); }
  assert.equal(state.active, 3, "close confirmation observes three held execution requests");
  await key("Escape", "Escape", 27);
  await waitFor("document.body.innerText.includes('Interrupt this diagnostic?')", "close confirmation");
  await evaluate(`(() => { const node=${textNode("[role=alertdialog] button", "Cancel")}; node?.click(); return Boolean(node); })()`);
  await waitFor("!document.querySelector('[role=alertdialog]')", "cancelled confirmation fully unmounted");
  assert.equal(await evaluate("document.body.innerText.includes('Advanced diagnostic · diagnostic-model-1')"), true);
  await key("Escape", "Escape", 27);
  await waitFor("Boolean(document.querySelector('[role=alertdialog][data-state=open]')) && document.body.innerText.includes('Interrupt this diagnostic?')", "new open close confirmation");
  await evaluate(`(() => { const node=${textNode("[role=alertdialog][data-state=open] button", "Confirm")}; node?.click(); return Boolean(node); })()`);
  await waitFor("!document.body.innerText.includes('Interrupt this diagnostic?') && !document.querySelector('[role=dialog]')", "confirmed diagnostic window close");
  await waitFor(`Boolean(${textNode("button", "Check all models")} && !${textNode("button", "Check all models")}.disabled)`, "controller no longer running");
  { const deadline = Date.now() + 5_000; while (state.active > 0 && Date.now() < deadline) await delay(20); }
  assert.equal(state.active, 0, "closing advanced diagnostic drains active requests");
  await delay(500);
  assert.equal(state.executeCount-beforeClose,3,"confirmed close prevents queued dispatch");
  assert.equal(state.aborted,6,"confirmed close physically aborts all three held requests");
  state.executeDelay=500; evidence.close={started:3,aborted:3,windowClosed:true};
  console.log(JSON.stringify({ stage: "navigating_model_library" }));
  await navigate("model", 390, 844, true);
  console.log(JSON.stringify({ stage: "model_library_loaded" }));
  await waitFor("Boolean(document.querySelector('[data-diagnostic-status=unchecked]'))", "model library quick icon");
  const libraryPath = await evaluate("location.pathname");
  const beforeLibraryQuick = state.executeCount;
  await evaluate("document.querySelector('[data-diagnostic-status=unchecked]')?.click()");
  { const deadline = Date.now() + 10_000; while (state.executeCount === beforeLibraryQuick && Date.now() < deadline) await delay(20); }
  assert.equal(state.executeCount, beforeLibraryQuick + 1, "model library quick icon runs in place");
  assert.equal(await evaluate("location.pathname"), libraryPath);
  await waitFor("Boolean(document.querySelector('[data-diagnostic-status=success]'))", "model library quick result");
  assert.equal(await evaluate("document.body.innerText.includes('Run quick diagnostic')"), false);
  const mobile = await evaluate("({ width: document.documentElement.scrollWidth, viewport: innerWidth })");
  assert.ok(mobile.width <= mobile.viewport + 1, JSON.stringify(mobile));
  evidence.mobile = mobile;
  await viewport(1440, 900, false);
  await evaluate("(() => { const node=document.querySelector('button[aria-label=More]'); node?.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,button:0,pointerType:'mouse'})); node?.click(); return Boolean(node); })()");
  await waitFor(`Boolean(${textNode("[role=menuitem]", "Advanced diagnostic")})`, "model library advanced action");
  await clickText("[role=menuitem]", "Advanced diagnostic");
  await waitFor("document.body.innerText.includes('Advanced diagnostic · diagnostic-model-1')", "model library advanced dialog");
  assert.equal(await evaluate("location.pathname"), libraryPath, "model library advanced dialog stays in place");
  evidence.library = { quickRequests: state.executeCount - beforeLibraryQuick, path: libraryPath };
  assert.deepEqual(state.browserErrors, [], JSON.stringify(state.browserErrors));
  console.log(JSON.stringify({ passed: true, mode: "model-diagnostics", evidence }, null, 2));
} catch (error) {
  console.error(error?.stack ?? String(error));
  console.error(JSON.stringify({ state: { ...state, settings: state.settings }, chrome: chromeStderr.slice(-1500) }));
  process.exitCode = 1;
} finally {
  cdp?.close(); chrome.kill("SIGTERM"); server.close(); await delay(150); rmSync(temporaryRoot, { recursive: true, force: true });
}
