#!/usr/bin/env node

// Current R10.5-R10.9 provider-channel UI scenario, using the User-login
// /app and /api roots and an isolated mock API. The real authentication and
// migration release gate is user-login-routing-smoke.mjs.

// R10.5/R10.9 C5 browser acceptance (V8): provider channel option form, draft
// cache A->B->A, cancel, ordinary failure, revision conflict, stale preview and
// the final save payload, driven against the built Manager UI with mocked
// management APIs. It never contacts a real upstream or database.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(fileURLToPath(new URL("../../", import.meta.url)));
const distRoot = join(root, "dist");
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const temporaryRoot = mkdtempSync(join(tmpdir(), "cyder-r105-r109-channel-smoke-"));
const chromeProfile = join(temporaryRoot, "chrome-profile");

statSync(join(distRoot, "index.html"));

const ENFORCE_LABEL = "Enforce parameter support";
const PREVIEW_REQUIRED = "Preview the current channel type switch before saving.";
const REVISION_CONFLICT_NOTICE =
  "This Provider changed in another operation, so the latest revision was loaded. Your channel drafts were kept and the switch preview was invalidated; preview again before saving.";
const SAVE_SUCCESS = "Provider base information updated successfully.";
const SAVE_FAILED = "Failed to save provider base information";

const CHANNEL_APIS = {
  OPENAI: [
    ["responses", "RESPONSES"],
    ["chat_completions", "CHAT_COMPLETIONS"],
  ],
  ANTHROPIC: [
    ["messages", "ANTHROPIC_MESSAGES"],
    ["openai_chat", "CHAT_COMPLETIONS"],
  ],
  GEMINI: [["generate_content", "GEMINI_GENERATE_CONTENT"]],
  DEEPSEEK: [
    ["chat_completions", "CHAT_COMPLETIONS"],
    ["responses", "RESPONSES"],
  ],
  CLINEPASS: [["chat_completions", "CHAT_COMPLETIONS"]],
  XAI: [["chat_completions", "CHAT_COMPLETIONS"], ["responses", "RESPONSES"], ["images_generations", "XAI_IMAGES_GENERATIONS"], ["images_edits", "XAI_IMAGES_EDITS"]],
  NEW_API: [["chat_completions", "CHAT_COMPLETIONS"], ["responses", "RESPONSES"], ["messages", "ANTHROPIC_MESSAGES"], ["generate_content", "GEMINI_GENERATE_CONTENT"], ["images_generations", "IMAGES_GENERATIONS"], ["images_edits", "IMAGES_EDITS"], ["embeddings", "OPENAI_EMBEDDINGS"], ["rerank", "COMPATIBLE_RERANK"]],
  CLIPROXYAPI: [
    ["chat_completions", "CHAT_COMPLETIONS"],
    ["responses", "RESPONSES"],
    ["messages", "ANTHROPIC_MESSAGES"],
    ["generate_content", "GEMINI_GENERATE_CONTENT"],
    ["images_generations", "IMAGES_GENERATIONS"],
    ["images_edits", "IMAGES_EDITS"],
  ],
  SILICONFLOW: [
    ["chat_completions", "CHAT_COMPLETIONS"],
    ["messages", "ANTHROPIC_MESSAGES"],
    ["images_generations", "SILICONFLOW_IMAGES"],
    ["embeddings", "OPENAI_EMBEDDINGS"],
    ["rerank", "COMPATIBLE_RERANK"],
  ],
  VERTEX_AI: [["generate_content", "GEMINI_GENERATE_CONTENT"]],
  OPENAI_COMPATIBLE: [["chat_completions", "CHAT_COMPLETIONS"]],
  RESPONSES_COMPATIBLE: [["responses", "RESPONSES"]],
  ANTHROPIC_COMPATIBLE: [["messages", "ANTHROPIC_MESSAGES"]],
  GEMINI_COMPATIBLE: [
    ["generate_content", "GEMINI_GENERATE_CONTENT"],
    ["count_tokens", "GEMINI_COUNT_TOKENS"],
  ],
  OPENROUTER: [
    ["chat_completions", "CHAT_COMPLETIONS"],
    ["responses", "RESPONSES"],
    ["messages", "ANTHROPIC_MESSAGES"],
    ["images_generations", "OPENROUTER_IMAGES"],
    ["embeddings", "OPENAI_EMBEDDINGS"],
    ["rerank", "COMPATIBLE_RERANK"],
  ],
  OPENCODE_ZEN: [
    ["chat_completions", "CHAT_COMPLETIONS"],
    ["responses", "RESPONSES"],
    ["messages", "ANTHROPIC_MESSAGES"],
    ["generate_content", "GEMINI_GENERATE_CONTENT"],
  ],
};

const CHANNEL_TYPES = Object.keys(CHANNEL_APIS);

function channelDefinition(channelType) {
  const vertex = channelType === "VERTEX_AI";
  const compatible = channelType.endsWith("_COMPATIBLE");
  const deployment = channelType === "CLIPROXYAPI" || channelType === "NEW_API";
  return {
    config_structure_version: 2,
    channel_type: channelType,
    rules_version: 6,
    credential_form: vertex ? "VERTEX_SERVICE_ACCOUNT" : "API_KEY",
    config_shape: vertex
      ? "VERTEX_DEPLOYMENT"
      : deployment
        ? "DEPLOYMENT_ROOT"
        : compatible
          ? "COMPATIBLE_API_ROOT"
          : "KNOWN_API_ROOT",
    options_shape:
      channelType === "OPENROUTER" ? "OPENROUTER_PARAMETER_SUPPORT" : "NONE",
    default_base_url: vertex || compatible || deployment
      ? null
      : channelType === "XAI"
        ? "https://api.x.ai/v1"
        : channelType === "OPENROUTER"
          ? "https://openrouter.ai/api/v1"
        : channelType === "OPENCODE_ZEN"
          ? "https://opencode.ai/zen/v1"
          : `https://${channelType.toLowerCase()}.example/v1`,
    allows_base_url_override: !vertex,
    apis: CHANNEL_APIS[channelType].map(([id, requestContract], index) => ({
      id,
      request_contract: requestContract,
      operations: id === "images_generations"
        ? ["IMAGE_GENERATION", "IMAGE_EDIT"]
        : id === "images_edits"
          ? ["IMAGE_EDIT"]
          : id === "embeddings"
            ? ["EMBEDDING"]
            : id === "rerank"
              ? ["RERANK"]
              : id === "count_tokens"
                ? ["COUNT_TOKENS"]
                : ["CONVERSATION"],
      supports_streaming: true,
      is_default_generation: index === 0,
      auth: "BEARER_API_KEY",
      endpoint: `/${id}`,
      constraint_policy: channelType,
      response_adapter: id.toUpperCase(),
    })),
  };
}

const BASE_PROVIDER = {
  id: 7,
  current_version_id: 71,
  revision: 3,
  provider_key: "xai-main",
  name: "xAI Main",
  balance_query_config: null,
  is_enabled: true,
  deleted_at: null,
  created_at: 1,
  updated_at: 2,
  credential_selection_mode: "QUEUE",
  channel_type: "XAI",
  config_structure_version: 2,
  channel_config: {
    channel_type: "XAI",
    config: {
      base_url_override: null,
      use_proxy: false,
      generation_api_policy: { default_api: "responses", disabled_apis: [] },
    },
  },
};

const MODEL = {
  id: 11,
  version_id: 111,
  provider_id: 7,
  revision: 1,
  public_name: "gpt-4o",
  upstream_model_name: "gpt-4o",
  is_enabled: true,
  direct_access_enabled: false,
  capabilities: ["CONVERSATION"],
  default_image_tool_model_id: null,
  billing_profiles: [],
  channel_operations: [{ operation: "CONVERSATION", executable: true, failure: null }],
  provider_key: "openai-main",
  provider_name: "OpenAI Main",
  provider_enabled: true,
  provider_channel_type: "XAI",
};

const CREDENTIAL = {
  id: 21,
  provider_id: 7,
  credential_form: "API_KEY",
  description: "primary",
  key_prefix: "sk-open",
  key_last4: "0001",
  is_enabled: true,
  created_at: 1,
  updated_at: 2,
};

const state = {
  browserErrors: [],
  putRequests: [],
  putServerRevisions: [],
  previewRequests: [],
  putMode: "ok",
  previewDelayMs: 0,
};

const RECORD_ITEM = {
  record_id: 501,
  request_id: "r105-browser-request",
  api_key_id: 91,
  operation: "IMAGE_GENERATION",
  status: "SUCCESS",
  terminal_stage: "downstream_send",
  visibility: "body_started",
  error_code: null,
  requested_model_name: "public-image",
  logical_model_name: null,
  physical_model_name: "image-primary",
  upstream_model_name: "image-primary",
  known_input_tokens: null,
  known_output_tokens: null,
  received_at: Date.now(),
  request_count: 1,
  usage_completeness: "PARTIAL",
  usage_finality: "FINAL",
  settlement_status: "PARTIALLY_SETTLED",
  cost: {
    rating_status: "PARTIALLY_RATED",
    component_count: 2,
    unknown_component_count: 1,
    single_source_currency: null,
    known_source_amount_picos: null,
    usd_amount_picos: null,
  },
};
const RECORD_DETAIL = {
  ...RECORD_ITEM,
  cost_lines: [],
  usage_quantities: [],
  diagnostics: [],
  image_results: [{
    component_ordinal: 1,
    result_ordinal: 0,
    result_id: "image-final-1",
    result_class: "FINAL",
    source: "PROVIDER_RESPONSE",
    projected: true,
    width: 1024,
    width_source: "REQUEST_DECLARED",
    height: 1024,
    height_source: "PROVIDER_REPORTED",
    resolution_namespace: null,
    resolution_value: null,
    resolution_source: null,
    quality_namespace: null,
    quality_value: null,
    quality_source: null,
  }],
  cost_components: [{ component_ordinal: 0, component_role: "PRIMARY", provider_id: 7, model_id: 11, rating_status: "RATED", source_currency_code: null, source_amount_picos: 0, usd_amount_picos: 0 }, { component_ordinal: 1, component_role: "HOSTED_IMAGE_TOOL", provider_id: 7, model_id: 12, rating_status: "PARTIALLY_RATED", source_currency_code: null, source_amount_picos: null, usd_amount_picos: null }],
  credit_settlement: null,
};

function providerDetail() {
  return {
    provider: BASE_PROVIDER,
    models: [MODEL],
    provider_credentials: [CREDENTIAL],
    request_patch_variants: [],
  };
}

function previewResponse(body) {
  const target = body.target_channel_config;
  const targetDefinition = channelDefinition(target.channel_type);
  const generationApis = targetDefinition.apis.filter((api) =>
    api.operations.includes("CONVERSATION"),
  );
  const defaultMapped = generationApis.some(
    (api) => api.request_contract === "CHAT_COMPLETIONS",
  )
    ? "chat_completions"
    : generationApis[0].id;
  return {
    generation_policy_switch: {
      policy: { default_api: defaultMapped, disabled_apis: [] },
      cleared_apis: [],
      default_reset: false,
      issues: [],
    },
    provider_id: 7,
    current_channel_type: BASE_PROVIDER.channel_type,
    target_channel_type: target.channel_type,
    proposed_config: target,
    cleared_fields: [],
    expected_credential_form: targetDefinition.credential_form,
    incompatible_credential_ids: [],
    models: [
      {
        model_id: MODEL.id,
        capabilities: ["CONVERSATION"],
        operations: [
          {
            operation: "CONVERSATION",
            channel_compatible: true,
            executable: true,
            failure_reason: null,
          },
        ],
        model_enabled: true,
      },
    ],
    patches: [],
  };
}

function json(res, status, data) {
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
  });
  res.end(JSON.stringify(status < 400 ? { code: 0, data } : data));
}

const mime = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".svg", "image/svg+xml"],
  [".woff2", "font/woff2"],
]);

function readBody(req) {
  return new Promise((resolve) => {
    let payload = "";
    req.on("data", (chunk) => { payload += chunk.toString(); });
    req.on("end", () => {
      try {
        resolve(payload ? JSON.parse(payload) : {});
      } catch {
        resolve({});
      }
    });
  });
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const path = url.pathname;

  if (path === "/api/auth/bootstrap/status") {
    return json(res, 200, { initialized: true });
  }
  if (path === "/api/auth/access") {
    return json(res, 200, {
      access_token: "r105-r109-browser",
      subject: { user_id: 1, username: "admin", nickname: "Administrator", role: "admin", is_enabled: true },
      reauth: {
        scope: "secret_governance",
        method: "password",
        verified_until: Math.floor(Date.now() / 1_000) + 3_600,
      },
    });
  }
  if (path === "/api/admin/provider/channel-definitions") {
    return json(res, 200, CHANNEL_TYPES.map(channelDefinition));
  }
  if (path === "/api/admin/provider/summary/list") {
    return json(res, 200, [
      {
        id: BASE_PROVIDER.id,
        provider_key: BASE_PROVIDER.provider_key,
        name: BASE_PROVIDER.name,
        is_enabled: BASE_PROVIDER.is_enabled,
        channel_type: BASE_PROVIDER.channel_type,
        balance_query_available: false,
      },
    ]);
  }
  if (path === "/api/admin/provider/balance-query/options") {
    return json(res, 200, {
      auth_types: ["BEARER_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY", "VERTEX_OAUTH"],
      currency_registry: {
        published_at: "2026-09-21T00:00:00Z",
        snapshot_at: "2026-09-21T00:00:00Z",
        active_codes: ["CNY", "USD"],
      },
    });
  }
  if (path === "/api/admin/provider/7/detail") {
    return json(res, 200, providerDetail());
  }
  if (path === "/api/admin/provider/7/channel-switch/preview") {
    const body = await readBody(req);
    state.previewRequests.push(body);
    if (state.previewDelayMs > 0) {
      await new Promise((resolve) => setTimeout(resolve, state.previewDelayMs));
    }
    return json(res, 200, previewResponse(body));
  }
  if (path === "/api/admin/provider/7" && req.method === "PUT") {
    const body = await readBody(req);
    state.putRequests.push(body);
    state.putServerRevisions.push(BASE_PROVIDER.revision);
    if (state.putMode === "conflict") {
      // Another operator committed first: the stored revision moves on while this
      // request still carries the stale one.
      BASE_PROVIDER.revision += 1;
      BASE_PROVIDER.name = "OpenAI Main (server)";
      return json(res, 409, {
        code: 1216,
        symbol: "PROVIDER_REVISION_CONFLICT",
        msg: "Provider was updated by another operation.",
      });
    }
    if (state.putMode === "fail") {
      return json(res, 500, { code: 1100, symbol: "INTERNAL_ERROR", msg: "mock save failure" });
    }
    BASE_PROVIDER.revision += 1;
    BASE_PROVIDER.name = body.name;
    BASE_PROVIDER.is_enabled = body.is_enabled;
    BASE_PROVIDER.credential_selection_mode = body.credential_selection_mode;
    BASE_PROVIDER.channel_type = body.channel_type;
    BASE_PROVIDER.channel_config = body.channel_config;
    BASE_PROVIDER.balance_query_config = body.balance_query_config ?? null;
    return json(res, 200, BASE_PROVIDER);
  }
  if (path === "/api/admin/request-records") {
    return json(res, 200, { items: [RECORD_ITEM], next_cursor: null, page: null, page_size: null, total: null, snapshot_at: Date.now() });
  }
  if (path === "/api/admin/request-records/r105-browser-request") return json(res, 200, RECORD_DETAIL);

  if (path.startsWith("/api/")) return json(res, 200, []);

  const prefix = "/app/";
  if (path.startsWith(prefix) && path !== prefix) {
    const candidate = join(distRoot, normalize(path.slice(prefix.length)));
    try {
      if (statSync(candidate).isFile()) {
        res.writeHead(200, {
          "content-type": mime.get(extname(candidate)) ?? "application/octet-stream",
        });
        return res.end(readFileSync(candidate));
      }
    } catch {
      // Fall through to the SPA entry for client-side routes.
    }
  }
  res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  res.end(readFileSync(join(distRoot, "index.html")));
});

await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const appPort = server.address().port;
const probe = createServer();
await new Promise((resolve) => probe.listen(0, "127.0.0.1", resolve));
const debugPort = probe.address().port;
await new Promise((resolve) => probe.close(resolve));

const chrome = spawn(
  chromeBinary,
  [
    "--headless=new",
    "--disable-gpu",
    "--disable-dev-shm-usage",
    "--no-first-run",
    "--no-default-browser-check",
    `--remote-debugging-port=${debugPort}`,
    "--remote-debugging-address=127.0.0.1",
    `--user-data-dir=${chromeProfile}`,
    "--lang=en-US",
    "about:blank",
  ],
  { stdio: ["ignore", "ignore", "pipe"] },
);
let chromeStderr = "";
chrome.stderr.on("data", (chunk) => { chromeStderr += chunk.toString(); });

class Cdp {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.id = 0;
    this.pending = new Map();
    this.ready = new Promise((resolve, reject) => {
      this.ws.onopen = resolve;
      this.ws.onerror = reject;
    });
    this.ws.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) {
        if (message.method === "Runtime.exceptionThrown") {
          state.browserErrors.push(
            message.params?.exceptionDetails?.exception?.description ??
              message.params?.exceptionDetails?.text ??
              "uncaught browser exception",
          );
        }
        if (message.method === "Runtime.consoleAPICalled" && message.params?.type === "error") {
          state.browserErrors.push(
            message.params.args?.map((arg) => arg.value ?? arg.description).join(" ") ??
              "console error",
          );
        }
        return;
      }
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      if (message.error) pending.reject(new Error(message.error.message));
      else pending.resolve(message.result);
    };
  }
  async send(method, params = {}) {
    await this.ready;
    const id = ++this.id;
    const result = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
    this.ws.send(JSON.stringify({ id, method, params }));
    return result;
  }
  close() { this.ws.close(); }
}

const delay = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));
async function pollJson(path, init) {
  const deadline = Date.now() + 10_000;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init);
      if (response.ok) return response.json();
      lastError = new Error(`HTTP ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await delay(100);
  }
  throw lastError ?? new Error(`timed out polling ${path}`);
}

let cdp;
const evidence = {};
try {
  await pollJson("/json/version");
  const target = await pollJson(
    `/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/app/admin/provider/edit/7`)}`,
    { method: "PUT" },
  );
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await Promise.all([
    cdp.send("Page.enable"),
    cdp.send("Runtime.enable"),
    cdp.send("Network.enable"),
  ]);

  const evaluate = async (expression) => {
    const result = await cdp.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) {
      throw new Error(
        result.exceptionDetails.exception?.description ??
          result.exceptionDetails.text ??
          "browser evaluation failed",
      );
    }
    return result.result.value;
  };
  const waitFor = async (expression, label, timeout = 15_000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (await evaluate(expression)) return;
      await delay(80);
    }
    throw new Error(
      `timed out waiting for ${label}\nURL: ${await evaluate("location.href")}\nBODY:\n${await evaluate("document.body?.innerText ?? ''")}`,
    );
  };
  const setViewport = async (width, height, mobile) => {
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      screenWidth: width,
      screenHeight: height,
      positionX: 0,
      positionY: 0,
      deviceScaleFactor: 1,
      mobile,
    });
    await cdp.send("Emulation.setTouchEmulationEnabled", { enabled: mobile, maxTouchPoints: 1 });
  };
  const navigate = async (path, width = 1440, height = 900, mobile = false) => {
    await setViewport(width, height, mobile);
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/app/admin/${path}` });
    await waitFor("document.readyState === 'complete'", `${path} document`);
  };
  const textNode = (selector, text) =>
    `[...document.querySelectorAll(${JSON.stringify(selector)})].find((node) => node.textContent?.trim().includes(${JSON.stringify(text)}))`;
  const pointFor = async (expression) => evaluate(`(() => {
    const node = ${expression};
    node?.scrollIntoView({ block: 'center', inline: 'center' });
    const rect = node?.getBoundingClientRect();
    return rect ? { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 } : null;
  })()`);
  const pointerClick = async (expression) => {
    const point = await pointFor(expression);
    if (!point) return false;
    await cdp.send("Input.dispatchMouseEvent", {
      type: "mousePressed", x: point.x, y: point.y, button: "left", clickCount: 1,
    });
    await cdp.send("Input.dispatchMouseEvent", {
      type: "mouseReleased", x: point.x, y: point.y, button: "left", clickCount: 1,
    });
    return true;
  };
  const touchTap = async (expression) =>
    evaluate(`(() => {
      const node = ${expression};
      if (!node) return false;
      node.scrollIntoView({ block: 'center', inline: 'center' });
      node.dispatchEvent(new TouchEvent('touchstart', { bubbles: true, cancelable: true }));
      node.dispatchEvent(new TouchEvent('touchend', { bubbles: true, cancelable: true }));
      node.click();
      return true;
    })()`);
  const pressKey = async (key, code, virtualKeyCode) => {
    await cdp.send("Input.dispatchKeyEvent", {
      type: "rawKeyDown", key, code,
      windowsVirtualKeyCode: virtualKeyCode,
      nativeVirtualKeyCode: virtualKeyCode,
    });
    await cdp.send("Input.dispatchKeyEvent", {
      type: "keyUp", key, code,
      windowsVirtualKeyCode: virtualKeyCode,
      nativeVirtualKeyCode: virtualKeyCode,
    });
  };
  const clickText = (selector, text) => pointerClick(textNode(selector, text));
  const bodyText = () => evaluate("document.body?.innerText ?? ''");
  // Toasts render inside a fixed-position viewport that can cover the action row;
  // assertions must distinguish them from inline notices with the same text.
  const toastVisible = (text) => `(() => {
    return [...document.querySelectorAll('div, ol, li')].some((node) =>
      node.textContent?.includes(${JSON.stringify(text)}) &&
      getComputedStyle(node).position === 'fixed');
  })()`;
  const waitForToast = (text, label) => waitFor(toastVisible(text), label);
  const waitForToastGone = (text) =>
    waitFor(`!(${toastVisible(text)})`, `toast ${JSON.stringify(text)} dismissed`, 20_000);
  const switchState = () =>
    evaluate(`(() => {
      const node = document.querySelector('#channel-enforce-parameter-support');
      if (!node) return null;
      const rect = node.getBoundingClientRect();
      return {
        checked: node.getAttribute('aria-checked') === 'true',
        height: Math.round(rect.height),
        role: node.getAttribute('role'),
        describedBy: node.getAttribute('aria-describedby'),
      };
    })()`);
  const setInputValue = (selector, value) =>
    evaluate(`(() => {
      const input = document.querySelector(${JSON.stringify(selector)});
      if (!input) return false;
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
      setter.call(input, ${JSON.stringify(value)});
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
      return input.value === ${JSON.stringify(value)};
    })()`);
  const inputValue = (selector) =>
    evaluate(`document.querySelector(${JSON.stringify(selector)})?.value ?? null`);
  const selectChannel = async (label) => {
    await evaluate(`(() => {
      const trigger = document.querySelector('#channel-type');
      trigger?.focus();
      return document.activeElement === trigger;
    })()`);
    await pressKey("Enter", "Enter", 13);
    await waitFor(
      `Boolean(${textNode("[role=option]", label)})`,
      `${label} channel option`,
    );
    await evaluate(`(() => {
      const option = ${textNode("[role=option]", label)};
      option?.focus();
      return document.activeElement === option;
    })()`);
    await pressKey("Enter", "Enter", 13);
    await waitFor(
      `!document.querySelector('[role=option]') && document.querySelector('#channel-type')?.textContent?.includes(${JSON.stringify(label)})`,
      `${label} channel selected`,
    );
  };
  const saveButton = textNode("button", "Update Provider Base Info");
  const previewButton = textNode("button", "Preview switch");
  await navigate("provider/edit/7");
  await waitFor("Boolean(document.querySelector('#channel-type'))", "xAI provider form");
  assert.equal((await bodyText()).includes("xAI"), true);
  await navigate("provider/edit/7?tab=models");
  await waitFor(`${textNode("button", "Add Model")} != null`, "xAI model operations");
  assert.equal((await bodyText()).includes("Check all models"), true);
  evidence.modelOperationsVisible = true;
  await navigate("provider/edit/7");
  await waitFor("Boolean(document.querySelector('#channel-type'))", "xAI provider base form");
  await selectChannel("New API");
  await waitFor("Boolean(document.querySelector('#channel-base-url'))", "New API deployment root");
  assert.equal((await bodyText()).includes("Deployment root"), true);
  await setInputValue("#channel-base-url", "https://relay.example");
  await selectChannel("xAI");
  await selectChannel("New API");
  assert.equal(await inputValue("#channel-base-url"), "https://relay.example");
  evidence.draftRestored = true;

  state.previewDelayMs = 900;
  assert.equal(await pointerClick(previewButton), true);
  await delay(120);
  await setInputValue("#channel-base-url", "https://relay.example/new");
  await delay(1_400);
  const beforeStaleSave = state.putRequests.length;
  assert.equal(await pointerClick(saveButton), true);
  await waitForToast(PREVIEW_REQUIRED, "stale preview blocked save");
  assert.equal(state.putRequests.length, beforeStaleSave);
  evidence.stalePreviewBlocked = true;
  await waitForToastGone(PREVIEW_REQUIRED);

  state.previewDelayMs = 0;
  assert.equal(await pointerClick(previewButton), true);
  await waitFor("document.body.innerText.includes('models preserved')", "New API switch preview");
  assert.equal(await pointerClick(saveButton), true);
  await waitForToast(SAVE_SUCCESS, "New API save");
  assert.equal(state.putRequests.length, 1);
  const payload = state.putRequests[0];
  assert.equal(payload.channel_type, "NEW_API");
  assert.equal(payload.channel_config.channel_type, "NEW_API");
  assert.equal(payload.channel_config.config.base_url, "https://relay.example/new");
  assert.equal(Object.hasOwn(payload.channel_config.config, "base_url_override"), false);
  evidence.savedPayload = payload.channel_config;
  await waitForToastGone(SAVE_SUCCESS);

  await setInputValue("#channel-base-url", "https://relay.example/discarded");
  assert.equal(await clickText("button", "Cancel"), true);
  assert.equal(await inputValue("#channel-base-url"), "https://relay.example/new");
  evidence.cancelRestored = true;

  await setInputValue("#channel-base-url", "https://relay.example/failed");
  state.putMode = "fail";
  assert.equal(await pointerClick(saveButton), true);
  await waitForToast(SAVE_FAILED, "ordinary failure");
  assert.equal(await inputValue("#channel-base-url"), "https://relay.example/failed");
  await waitForToastGone(SAVE_FAILED);
  state.putMode = "conflict";
  const beforeConflict = state.putRequests.length;
  assert.equal(await pointerClick(saveButton), true);
  await waitForToast(REVISION_CONFLICT_NOTICE, "revision conflict");
  assert.equal(state.putRequests.length, beforeConflict + 1);
  assert.equal(await inputValue("#channel-base-url"), "https://relay.example/failed");
  await waitForToastGone(REVISION_CONFLICT_NOTICE);
  state.putMode = "ok";
  assert.equal(await pointerClick(saveButton), true);
  await waitForToast(SAVE_SUCCESS, "rebased save");
  assert.equal(state.putRequests.at(-1).expected_revision, state.putServerRevisions.at(-1));
  evidence.failureAndConflictKeptDraft = true;
  await waitForToastGone(SAVE_SUCCESS);

  await navigate("provider/edit/7");
  await waitFor("Boolean(document.querySelector('#channel-type'))", "saved New API provider");
  assert.equal(await inputValue("#channel-base-url"), "https://relay.example/failed");
  await navigate("provider/new");
  await waitFor("Boolean(document.querySelector('#channel-type'))", "create provider");
  await selectChannel("New API");
  assert.equal((await bodyText()).includes("Deployment root"), true);
  evidence.createMode = true;

  for (const width of [320, 768, 1440]) {
    await navigate("provider/edit/7", width, 900, width === 320);
    await waitFor("Boolean(document.querySelector('#channel-base-url'))", `${width}px provider form`);
    const metrics = await evaluate(`({ viewportWidth: innerWidth, documentWidth: document.documentElement.scrollWidth })`);
    assert.ok(metrics.documentWidth <= metrics.viewportWidth + 1, `${width}px overflow: ${JSON.stringify(metrics)}`);
    evidence[`viewport${width}`] = metrics;
  }
  await navigate("record?request_id=r105-browser-request&record_tab=overview", 320, 900, true);
  await waitFor("document.body.innerText.includes('image-final-1')", "historical image detail");
  assert.equal((await bodyText()).includes("Requested; actual output is unconfirmed"), true);
  assert.equal((await bodyText()).includes("Height: Reported by provider"), true);
  assert.equal((await bodyText()).includes("does not prove which model"), true);
  const recordMetrics = await evaluate(`({ viewportWidth: innerWidth, documentWidth: document.documentElement.scrollWidth })`);
  assert.ok(recordMetrics.documentWidth <= recordMetrics.viewportWidth + 1, `record detail overflow: ${JSON.stringify(recordMetrics)}`);
  evidence.recordCostExplanationVisible = true;
  assert.deepEqual(state.browserErrors, []);
  console.log(JSON.stringify({ passed: true, mode: "r105-r109-provider-channel", evidence }, null, 2));
} catch (error) {
  console.error(error?.stack ?? String(error));
  console.error(
    `smoke state: ${JSON.stringify({
      putRequests: state.putRequests.length,
      previewRequests: state.previewRequests.length,
      putMode: state.putMode,
      browserErrors: state.browserErrors.slice(0, 5),
    })}`,
  );
  console.error(`chrome stderr tail: ${chromeStderr.slice(-2_000)}`);
  process.exitCode = 1;
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  server.close();
  await delay(200);
  rmSync(temporaryRoot, { recursive: true, force: true });
}
