import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import {
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const distRoot = join(here, "..", "..", "dist");
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const chromeProfile = mkdtempSync(join(tmpdir(), "cyder-r52-chrome-"));
const ownedScreenshotRoot = process.env.CYDER_R52_SCREENSHOT_ROOT
  ? null
  : mkdtempSync(join(tmpdir(), "cyder-r52-screenshots-"));
const screenshotRoot =
  process.env.CYDER_R52_SCREENSHOT_ROOT || ownedScreenshotRoot;
const screenshots = {
  desktopDirect: join(screenshotRoot, "cyder-r52-ui-desktop-direct.png"),
  desktopImpact: join(screenshotRoot, "cyder-r52-ui-desktop-impact.png"),
  desktopCommitted: join(screenshotRoot, "cyder-r52-ui-desktop-committed.png"),
  mobileQuick: join(screenshotRoot, "cyder-r52-ui-mobile-quick.png"),
  mobileImpact: join(screenshotRoot, "cyder-r52-ui-mobile-impact.png"),
  mobileZh: join(screenshotRoot, "cyder-r52-ui-mobile-zh.png"),
};

const now = 1_788_000_000_000;
const sourceConfig = {
  source_selection_mode: "INHERIT_ALL",
  bindings: [],
  declared_source_count: 0,
  enabled_source_count: 0,
  model_default_source_id: null,
  warnings: [],
};
const providers = [
  {
    id: 7,
    provider_key: "openai-main",
    name: "OpenAI Main",
    is_enabled: true,
    source_count: 0,
    enabled_source_count: 0,
    default_source_id: null,
    default_source_profile_type: null,
  },
  {
    id: 8,
    provider_key: "standby",
    name: "Standby Provider",
    is_enabled: false,
    source_count: 0,
    enabled_source_count: 0,
    default_source_id: null,
    default_source_profile_type: null,
  },
];
const models = [
  {
    id: 11,
    provider_id: 7,
    provider_key: "openai-main",
    provider_name: "OpenAI Main",
    model_name: "gpt-4o",
    real_model_name: "gpt-4o-2024-11-20",
    model_kind: "CHAT",
    billing_mode: "FREE",
    billing_readiness: "FREE",
    source_selection_mode: "INHERIT_ALL",
    source_config: sourceConfig,
    rate_card: null,
    is_enabled: true,
    is_direct_access_enabled: true,
  },
  {
    id: 12,
    provider_id: 8,
    provider_key: "standby",
    provider_name: "Standby Provider",
    model_name: "gpt-4o-next",
    real_model_name: null,
    model_kind: "CHAT",
    billing_mode: "FREE",
    billing_readiness: "FREE",
    source_selection_mode: "INHERIT_ALL",
    source_config: sourceConfig,
    rate_card: null,
    is_enabled: false,
    is_direct_access_enabled: false,
  },
];

function modelDetail(model) {
  return {
    model: {
      id: model.id,
      provider_id: model.provider_id,
      model_name: model.model_name,
      real_model_name: model.real_model_name,
      model_kind: model.model_kind,
      billing_mode: model.billing_mode,
      source_selection_mode: model.source_selection_mode,
      deleted_at: null,
      is_enabled: model.is_enabled,
      is_direct_access_enabled: model.is_direct_access_enabled,
      created_at: now,
      updated_at: now,
    },
    request_patch_variants: [],
    source_config: model.source_config,
    rate_card: null,
    billing_readiness: model.billing_readiness,
  };
}

function providerDetail(provider) {
  return {
    provider: {
      id: provider.id,
      provider_key: provider.provider_key,
      name: provider.name,
      is_enabled: provider.is_enabled,
      deleted_at: null,
      created_at: now,
      updated_at: now,
      provider_api_key_mode: "ROUND_ROBIN",
      upstream_sources: [],
    },
    models: models
      .filter((model) => model.provider_id === provider.id)
      .map(modelDetail),
    provider_keys: [],
    request_patch_variants: [],
  };
}

function logicalDetail() {
  const target = models.find((model) => model.id === state.logicalTargetId) ?? models[0];
  const provider = providers.find((item) => item.id === target.provider_id);
  return {
    logical_model: {
      id: 41,
      name: "stable-chat",
      description: "Stable public chat name",
      model_kind: "CHAT",
      target_model_id: target.id,
      is_enabled: true,
      revision: state.logicalRevision,
      deleted_at: null,
      created_at: now,
      updated_at: now,
    },
    target: {
      id: target.id,
      provider_id: target.provider_id,
      model_name: target.model_name,
      real_model_name: target.real_model_name,
      model_kind: target.model_kind,
      is_enabled: target.is_enabled,
      provider: {
        id: provider.id,
        provider_key: provider.provider_key,
        name: provider.name,
        is_enabled: provider.is_enabled,
      },
    },
  };
}

const creditAccount = {
  id: 191,
  currency_code: "USD",
  status: "OPEN",
  revision: 1,
  available_amount_micros: 1_000_000,
  available_sub_micro_nonzero: false,
  consumed_amount_micros: 0,
  consumed_sub_micro_nonzero: false,
  is_negative: false,
  unknown_exposure_count: 0,
  in_flight_count: 0,
  replenishment_plan_revision: null,
  next_replenishment_at: null,
};
const apiKey = {
  id: 91,
  can_reveal: false,
  key_prefix: "cyder",
  key_last4: "r52k",
  name: "ops-key",
  description: "Lifecycle impact fixture",
  default_action: "ALLOW",
  is_enabled: true,
  expires_at: null,
  rate_limit_rpm: null,
  max_concurrent_requests: null,
  quota_daily_requests: null,
  quota_daily_tokens: null,
  quota_monthly_tokens: null,
  credit_account: creditAccount,
  created_at: now,
  updated_at: now,
};
const runtime = {
  api_key_id: apiKey.id,
  current_concurrency: 0,
  current_minute_bucket: null,
  current_minute_request_count: 0,
  day_bucket: null,
  daily_request_count: 0,
  daily_known_token_lower_bound: 0,
  daily_token_usage_gap_count: 0,
  month_bucket: null,
  monthly_known_token_lower_bound: 0,
  monthly_token_usage_gap_count: 0,
};

const state = {
  requests: [],
  logicalRevision: 3,
  logicalTargetId: 11,
  quickMode: "CREATED",
  targetApplyMode: "STALE_ONCE",
  providerApplyMode: "COMMITTED",
};

function lifecycleProvider(provider) {
  return {
    id: provider.id,
    provider_key: provider.provider_key,
    provider_name: provider.name,
    is_enabled: provider.is_enabled,
    updated_at: now,
    deleted_at: null,
  };
}

function lifecycleModel(model) {
  return {
    id: model.id,
    provider_id: model.provider_id,
    model_name: model.model_name,
    model_kind: model.model_kind,
    is_enabled: model.is_enabled,
    is_direct_access_enabled: model.is_direct_access_enabled,
    updated_at: now,
    deleted_at: null,
  };
}

function lifecycleLogical() {
  const detail = logicalDetail().logical_model;
  return {
    id: detail.id,
    name: detail.name,
    model_kind: detail.model_kind,
    target_model_id: detail.target_model_id,
    is_enabled: detail.is_enabled,
    revision: detail.revision,
    updated_at: now,
    deleted_at: null,
  };
}

function preview(operation, root, { expanded = true, transition = null } = {}) {
  const publicEntry = {
    public_name: "stable-chat",
    logical_model_id: 41,
    base_name: "stable-chat",
    suffix: null,
    provenance: [],
  };
  const publicFamily = {
    logical_model_id: 41,
    base_name: "stable-chat",
    declared_source_ids: [],
    entries: [publicEntry],
  };
  const deleting = operation.startsWith("DELETE");
  const impactOperation = {
    DELETE_LOGICAL_MODEL: "LOGICAL_DELETE",
    DELETE_MODEL: "MODEL_DELETE",
    DELETE_PROVIDER: "PROVIDER_DELETE",
    TARGET_SWITCH: "TARGET_SWITCH",
  }[operation];
  return {
    projection: {
      contract_version: 2,
      operation,
      root,
      target_transition: transition,
      providers: providers.map(lifecycleProvider),
      physical_models: models.map(lifecycleModel),
      logical_models: [lifecycleLogical()],
      api_keys: [
        {
          id: apiKey.id,
          name: apiKey.name,
          is_enabled: true,
          updated_at: now,
          deleted_at: null,
        },
      ],
      acl_rules: [
        {
          id: 501,
          api_key_id: apiKey.id,
          logical_model_id: 41,
          is_enabled: true,
          updated_at: now,
          deleted_at: null,
        },
      ],
      dependents: [
        {
          kind: "MODEL_RATE_CARD_BINDING",
          id: 601,
          owner_id: 11,
          related_id: null,
          revision: 1,
          is_enabled: true,
          updated_at: now,
          deleted_at: null,
        },
      ],
      public_name_impact: {
        contract_version: 1,
        operation: impactOperation,
        root: {
          kind: root.kind,
          id: root.id,
          affected_logical_model_ids: [41],
          affected_source_ids: [],
          affected_variant_ids: [],
        },
        preconditions: [],
        before_families: [publicFamily],
        after_families: deleting ? [] : [publicFamily],
        added_entries: [],
        removed_entries: deleting ? [publicEntry] : [],
        retained_entries: deleting ? [] : [publicEntry],
        diagnostics_before: [],
        diagnostics_after: [],
      },
    },
    state_fingerprint: state.logicalRevision % 2 === 0 ? "b".repeat(64) : "a".repeat(64),
    requires_expanded_confirmation: expanded,
  };
}

function receipt(operation, root) {
  return {
    operation,
    root,
    affected_provider_ids: [7],
    affected_model_ids: [11],
    affected_logical_model_ids: [41],
    affected_acl_rule_ids: [501],
    affected_api_key_ids: [91],
    resulting_logical_revision: state.logicalRevision,
    committed_at: now,
  };
}

function applied(operation, root) {
  return {
    receipt: receipt(operation, root),
    changed: true,
    logical_model: operation === "TARGET_SWITCH" ? logicalDetail().logical_model : null,
  };
}

const mime = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".svg", "image/svg+xml"],
  [".png", "image/png"],
  [".woff2", "font/woff2"],
]);

function json(res, status, value) {
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
  });
  res.end(JSON.stringify(value));
}

async function requestBody(req) {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  return chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf8")) : {};
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const body = req.method === "GET" || req.method === "HEAD" ? null : await requestBody(req);
  state.requests.push({ method: req.method, path: url.pathname, search: url.search, body });

  if (url.pathname === "/ai/manager/api/auth/bootstrap/status") {
    return json(res, 200, { data: { state: "ready" } });
  }
  if (url.pathname === "/ai/manager/api/auth/access") {
    return json(res, 200, {
      data: { access_token: "r52-browser-smoke", totp_state: "disabled", reauth: null },
    });
  }
  if (url.pathname === "/ai/manager/api/provider/summary/list") {
    return json(res, 200, { data: providers });
  }
  if (url.pathname === "/ai/manager/api/model/summary/list") {
    return json(res, 200, { data: models });
  }
  if (url.pathname === "/ai/manager/api/logical_model/list") {
    return json(res, 200, { data: [logicalDetail()] });
  }
  if (url.pathname === "/ai/manager/api/api_key/list") {
    return json(res, 200, { data: [apiKey] });
  }
  if (url.pathname === "/ai/manager/api/api_key/runtime/list") {
    return json(res, 200, { data: [runtime] });
  }
  if (url.pathname === `/ai/manager/api/api_key/${apiKey.id}`) {
    return json(res, 200, {
      data: {
        ...apiKey,
        acl_rules: [
          {
            id: 501,
            effect: "ALLOW",
            priority: 10,
            scope: "LOGICAL_MODEL",
            provider_id: null,
            model_id: null,
            logical_model_id: 41,
            is_enabled: true,
            description: null,
          },
        ],
      },
    });
  }
  if (url.pathname === "/ai/manager/api/provider/runtime/snapshot") {
    return json(res, 200, {
      data: {
        items: [],
        summary: {
          total_provider_count: providers.length,
          enabled_provider_count: 1,
          total_source_count: 0,
          enabled_source_count: 0,
          healthy_count: 0,
          degraded_count: 0,
          no_traffic_count: 0,
          window: "1h",
          generated_at: now,
          runtime_state_backend: { configured: "MEMORY", effective: "MEMORY", degraded: false, error: null },
        },
      },
    });
  }
  if (url.pathname === "/ai/manager/api/rate-card/list") {
    return json(res, 200, { data: { page: 1, page_size: 20, total: 0, items: [] } });
  }

  const providerDetailMatch = url.pathname.match(/^\/ai\/manager\/api\/provider\/(\d+)\/detail$/);
  if (providerDetailMatch) {
    const provider = providers.find((item) => item.id === Number(providerDetailMatch[1]));
    return provider
      ? json(res, 200, { data: providerDetail(provider) })
      : json(res, 404, { code: 1204, msg: "provider not found" });
  }
  const modelDetailMatch = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)\/detail$/);
  if (modelDetailMatch) {
    const model = models.find((item) => item.id === Number(modelDetailMatch[1]));
    return model
      ? json(res, 200, { data: modelDetail(model) })
      : json(res, 404, { code: 1204, msg: "model not found" });
  }
  const modelUpdateMatch = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)$/);
  if (modelUpdateMatch && req.method === "PUT") {
    const model = models.find((item) => item.id === Number(modelUpdateMatch[1]));
    Object.assign(model, body);
    return json(res, 200, { data: null });
  }
  const logicalDetailMatch = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)$/);
  if (logicalDetailMatch && req.method === "GET") {
    return json(res, 200, { data: logicalDetail() });
  }

  const quickMatch = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)\/logical-model\/quick-publish$/);
  if (quickMatch && req.method === "POST") {
    if (state.quickMode === "INVALID") {
      return json(res, 400, { code: 1215, msg: "Logical name must use the canonical public format." });
    }
    const logical = logicalDetail().logical_model;
    if (state.quickMode === "CREATED") {
      return json(res, 200, { data: { outcome: "CREATED", logical_model: logical } });
    }
    if (state.quickMode === "UNCHANGED") {
      return json(res, 200, { data: { outcome: "UNCHANGED", logical_model: logical } });
    }
    return json(res, 200, {
      data: {
        outcome: "SWITCH_REQUIRES_CONFIRMATION",
        logical_model: logical,
        preview: preview("TARGET_SWITCH", { kind: "LOGICAL_MODEL", id: 41 }, {
          transition: {
            logical_model_id: 41,
            current_target_model_id: state.logicalTargetId,
            requested_target_model_id: Number(quickMatch[1]),
            expected_revision: state.logicalRevision,
          },
        }),
      },
    });
  }

  const switchPreviewMatch = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)\/target-switch\/preview$/);
  if (switchPreviewMatch && req.method === "POST") {
    return json(res, 200, {
      data: preview("TARGET_SWITCH", { kind: "LOGICAL_MODEL", id: 41 }, {
        transition: {
          logical_model_id: 41,
          current_target_model_id: state.logicalTargetId,
          requested_target_model_id: body.target_model_id,
          expected_revision: body.expected_revision,
        },
      }),
    });
  }
  const switchApplyMatch = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)\/target-switch\/apply$/);
  if (switchApplyMatch && req.method === "POST") {
    if (state.targetApplyMode === "STALE_ONCE") {
      state.targetApplyMode = "SUCCESS";
      return json(res, 409, {
        code: 1213,
        symbol: "LIFECYCLE_STATE_CONFLICT",
        msg: "lifecycle state changed after preview",
        reason: "STATE_CHANGED",
        operation: "TARGET_SWITCH",
        root: { type: "LOGICAL_MODEL", id: 41 },
      });
    }
    state.logicalTargetId = body.target_model_id;
    state.logicalRevision += 1;
    return json(res, 200, {
      data: applied("TARGET_SWITCH", { kind: "LOGICAL_MODEL", id: 41 }),
    });
  }

  const logicalDeletePreview = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)\/deletion\/preview$/);
  if (logicalDeletePreview && req.method === "POST") {
    return json(res, 200, {
      data: preview("DELETE_LOGICAL_MODEL", { kind: "LOGICAL_MODEL", id: 41 }, { expanded: false }),
    });
  }
  const logicalDeleteApply = url.pathname.match(/^\/ai\/manager\/api\/logical_model\/(\d+)\/deletion\/apply$/);
  if (logicalDeleteApply && req.method === "POST") {
    return json(res, 200, {
      data: applied("DELETE_LOGICAL_MODEL", { kind: "LOGICAL_MODEL", id: 41 }),
    });
  }
  const modelDeletePreview = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)\/deletion\/preview$/);
  if (modelDeletePreview && req.method === "POST") {
    await new Promise((resolve) => setTimeout(resolve, 250));
    return json(res, 200, {
      data: preview("DELETE_MODEL", { kind: "MODEL", id: Number(modelDeletePreview[1]) }),
    });
  }
  const modelDeleteApply = url.pathname.match(/^\/ai\/manager\/api\/model\/(\d+)\/deletion\/apply$/);
  if (modelDeleteApply && req.method === "POST") {
    return json(res, 200, {
      data: applied("DELETE_MODEL", { kind: "MODEL", id: Number(modelDeleteApply[1]) }),
    });
  }
  const providerDeletePreview = url.pathname.match(/^\/ai\/manager\/api\/provider\/(\d+)\/deletion\/preview$/);
  if (providerDeletePreview && req.method === "POST") {
    return json(res, 200, {
      data: preview("DELETE_PROVIDER", { kind: "PROVIDER", id: Number(providerDeletePreview[1]) }),
    });
  }
  const providerDeleteApply = url.pathname.match(/^\/ai\/manager\/api\/provider\/(\d+)\/deletion\/apply$/);
  if (providerDeleteApply && req.method === "POST") {
    if (state.providerApplyMode === "COMMITTED") {
      state.providerApplyMode = "SUCCESS";
      return json(res, 503, {
        code: 1202,
        msg: "database mutation committed, but runtime is fail-closed",
        committed: true,
        resource: {
          type: "LIFECYCLE",
          receipt: {
            kind: "LIFECYCLE",
            ...receipt("DELETE_PROVIDER", { kind: "PROVIDER", id: Number(providerDeleteApply[1]) }),
          },
          failures: [{ component: "MODELS_CATALOG", stage: "PUBLISH" }],
        },
      });
    }
    return json(res, 200, {
      data: applied("DELETE_PROVIDER", { kind: "PROVIDER", id: Number(providerDeleteApply[1]) }),
    });
  }

  if (url.pathname.startsWith("/ai/manager/api/") && req.method === "GET") {
    return json(res, 200, { data: [] });
  }
  if (url.pathname.startsWith("/ai/manager/api/")) {
    return json(res, 404, { code: 1404, msg: `unmocked API ${url.pathname}` });
  }

  const prefix = "/ai/manager/ui/";
  if (url.pathname.startsWith(prefix) && url.pathname !== prefix) {
    const relative = normalize(url.pathname.slice(prefix.length));
    const candidate = join(distRoot, relative);
    try {
      if (statSync(candidate).isFile()) {
        res.writeHead(200, {
          "content-type": mime.get(extname(candidate)) ?? "application/octet-stream",
        });
        return res.end(readFileSync(candidate));
      }
    } catch {}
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
const chromeExit = new Promise((resolve) => chrome.once("exit", resolve));
let chromeStderr = "";
chrome.stderr.on("data", (chunk) => {
  chromeStderr += chunk.toString();
});

async function pollJson(path, init) {
  const deadline = Date.now() + 15_000;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${debugPort}${path}`, init);
      if (response.ok) return response.json();
      lastError = new Error(`HTTP ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw lastError ?? new Error(`timed out polling ${path}`);
}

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
      if (!message.id) return;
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
    const result = new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
    });
    this.ws.send(JSON.stringify({ id, method, params }));
    return result;
  }

  close() {
    this.ws.close();
  }
}

let cdp;
try {
  await pollJson("/json/version");
  const target = await pollJson(
    `/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/ai/manager/ui/model/edit/11`)}`,
    { method: "PUT" },
  );
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await cdp.send("Page.enable");
  await cdp.send("Runtime.enable");

  async function evaluate(expression) {
    const result = await cdp.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) {
      throw new Error(result.exceptionDetails.text ?? "browser evaluation failed");
    }
    return result.result.value;
  }

  async function waitFor(expression, label, timeout = 12_000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (await evaluate(expression)) return;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    const body = await evaluate("document.body?.innerText ?? ''");
    throw new Error(`timed out waiting for ${label}\nBODY:\n${body}`);
  }

  async function waitForRequest(predicate, label, timeout = 6_000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      const match = state.requests.find(predicate);
      if (match) return match;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw new Error(
      `timed out waiting for request ${label}\nREQUESTS:\n${JSON.stringify(state.requests.slice(-30), null, 2)}`,
    );
  }

  async function screenshot(path) {
    const result = await cdp.send("Page.captureScreenshot", {
      format: "png",
      captureBeyondViewport: false,
    });
    writeFileSync(path, Buffer.from(result.data, "base64"));
  }

  async function navigate(path, expectedText) {
    await cdp.send("Page.navigate", {
      url: `http://127.0.0.1:${appPort}/ai/manager/ui${path}`,
    });
    await waitFor(`document.body?.innerText.includes(${JSON.stringify(expectedText)})`, path);
  }

  async function clickButton(text, scopeText = null) {
    const clicked = await evaluate(`(() => {
      const visible = (element) => {
        const rect = element.getBoundingClientRect();
        const style = getComputedStyle(element);
        return rect.width > 0 && rect.height > 0 && style.visibility !== 'hidden' && style.display !== 'none';
      };
      const scopes = ${JSON.stringify(scopeText)}
        ? [...document.querySelectorAll('tr, article, section, [role=dialog]')].filter((node) => visible(node) && node.textContent.includes(${JSON.stringify(scopeText)}))
        : [document];
      const scope = scopes.sort((left, right) => left.textContent.length - right.textContent.length)[0] ?? document;
      const button = [...scope.querySelectorAll('button')].find((candidate) =>
        visible(candidate) && candidate.textContent.trim().includes(${JSON.stringify(text)})
      );
      if (!button) return false;
      button.click();
      return true;
    })()`);
    assert.equal(clicked, true, `button ${text} should be clickable`);
  }

  async function clickAria(label) {
    const point = await evaluate(`(() => {
      const elements = [...document.querySelectorAll('[aria-label=${JSON.stringify(label)}]')];
      const element = elements.find((candidate) => {
        const rect = candidate.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      });
      if (!element) return null;
      const rect = element.getBoundingClientRect();
      return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    })()`);
    assert.ok(point, `${label} should be reachable`);
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...point, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...point, button: "left", clickCount: 1 });
  }

  async function clickSelector(selector) {
    const point = await evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element) return null;
      const rect = element.getBoundingClientRect();
      return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    })()`);
    assert.ok(point, `${selector} should be reachable`);
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...point, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...point, button: "left", clickCount: 1 });
  }

  async function clickTrash(scopeText) {
    const clicked = await evaluate(`(() => {
      const visible = (node) => {
        const rect = node.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };
      const scopes = [...document.querySelectorAll('tr, article, section')]
        .filter((node) => visible(node) && (
          node.textContent.includes(${JSON.stringify(scopeText)}) ||
          [...node.querySelectorAll('input')].some((input) => input.value === 'gpt-4o')
        ))
        .sort((left, right) => left.textContent.length - right.textContent.length);
      const buttons = [...(scopes[0]?.querySelectorAll('button') ?? [])].filter(visible);
      const button = buttons.find((candidate) =>
        [...candidate.querySelectorAll('svg')].some((svg) =>
          String(svg.getAttribute('class') ?? '').toLowerCase().includes('trash')
        ) || String(candidate.getAttribute('class') ?? '').includes('text-red')
      ) ?? buttons.at(-1);
      if (!button || !visible(button)) return false;
      button.click();
      return true;
    })()`);
    assert.equal(clicked, true, `delete action for ${scopeText} should be reachable`);
  }

  async function setInput(selector, value) {
    const updated = await evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element) return false;
      const prototype = element instanceof HTMLTextAreaElement
        ? HTMLTextAreaElement.prototype
        : HTMLInputElement.prototype;
      Object.getOwnPropertyDescriptor(prototype, 'value').set.call(element, ${JSON.stringify(value)});
      element.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: ${JSON.stringify(value)} }));
      element.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    assert.equal(updated, true, `${selector} should accept input`);
  }

  async function chooseVisibleOption(optionText) {
    await waitFor("document.querySelector('[role=option]')", `${optionText} option`);
    const point = await evaluate(`(() => {
      const option = [...document.querySelectorAll('[role=option]')].find((node) => {
        const rect = node.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0 && node.textContent.includes(${JSON.stringify(optionText)});
      });
      if (!option) return null;
      const rect = option.getBoundingClientRect();
      return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    })()`);
    assert.ok(point, `${optionText} option should be selectable`);
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...point, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...point, button: "left", clickCount: 1 });
  }

  async function setViewport(width, height, mobile) {
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile,
    });
  }

  const requestCount = (path) => state.requests.filter((request) => request.path === path).length;
  const waitForRequestCount = async (path, expected, label, timeout = 6_000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (requestCount(path) >= expected) return;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw new Error(`timed out waiting for ${label}: ${path} count ${requestCount(path)} < ${expected}`);
  };
  const assertNoHorizontalOverflow = async (label) => {
    const geometry = await evaluate(`({
      innerWidth,
      documentWidth: document.documentElement.scrollWidth,
      bodyWidth: document.body.scrollWidth,
    })`);
    assert.ok(
      geometry.documentWidth <= geometry.innerWidth + 1 && geometry.bodyWidth <= geometry.innerWidth + 1,
      `${label} should not overflow horizontally: ${JSON.stringify(geometry)}`,
    );
  };

  await setViewport(1440, 900, false);
  await navigate("/model/edit/11", "Allow direct physical access");
  await waitFor("document.body?.innerText.includes('Logical Model execution that targets this Model is not affected.')", "direct semantics help");
  await clickSelector("#is_direct_access_enabled");
  const savedModel = await evaluate(`(() => {
    const candidates = [...document.querySelectorAll('button')].filter((button) => {
      const rect = button.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0 && button.textContent.trim() === 'Save Changes';
    });
    const button = candidates.at(-1);
    if (!button) return false;
    button.click();
    return true;
  })()`);
  assert.equal(savedModel, true, "Model page save action should be reachable");
  const directUpdate = await waitForRequest(
    (request) => request.method === "PUT" && request.path === "/ai/manager/api/model/11",
    "direct access update",
  );
  assert.equal(directUpdate.body.is_direct_access_enabled, false);
  await waitFor("document.body?.innerText.includes('Model updated successfully.')", "direct access saved feedback");
  await assertNoHorizontalOverflow("desktop Model edit");
  await screenshot(screenshots.desktopDirect);

  await navigate("/provider/edit/7?tab=models", "Models");
  await waitFor(
    "[...document.querySelectorAll('input')].some((input) => input.value === 'gpt-4o') && document.querySelector('[aria-label=\"Quick publish\"]')",
    "Provider saved Model row",
  );

  state.quickMode = "CREATED";
  await clickAria("Quick publish");
  await waitFor("document.body?.innerText.includes('Quick publish Logical Model')", "quick publish created dialog");
  await clickButton("Publish", "Quick publish Logical Model");
  await waitFor("document.body?.innerText.includes('was created.')", "quick publish created feedback");

  state.quickMode = "UNCHANGED";
  await clickAria("Quick publish");
  await clickButton("Publish", "Quick publish Logical Model");
  await waitFor("document.body?.innerText.includes('already targets this Model; nothing changed.')", "quick publish unchanged feedback");

  state.quickMode = "INVALID";
  await clickAria("Quick publish");
  await setInput("#quick-publish-name", "Invalid Name!");
  await clickButton("Publish", "Quick publish Logical Model");
  await waitFor("document.body?.innerText.includes('Logical name must use the canonical public format.')", "invalid quick publish feedback");
  await clickButton("Cancel", "Quick publish Logical Model");

  state.quickMode = "SWITCH_REQUIRES_CONFIRMATION";
  await clickAria("Quick publish");
  await setInput("#quick-publish-name", "stable-chat");
  await clickButton("Publish", "Quick publish Logical Model");
  await waitFor("document.body?.innerText.includes('Switch target for stable-chat')", "quick publish switch impact");
  await waitFor("document.body?.innerText.includes('Current target') && document.body?.innerText.includes('Requested target')", "quick switch transition facts");
  const quickSwitchApplyCount = requestCount("/ai/manager/api/logical_model/41/target-switch/apply");
  await clickButton("Cancel", "Switch target for stable-chat");
  assert.equal(requestCount("/ai/manager/api/logical_model/41/target-switch/apply"), quickSwitchApplyCount, "quick switch cancel must issue zero apply");

  await clickTrash("Models");
  await waitFor("document.body?.innerText.includes('Delete Model gpt-4o?')", "expanded Model deletion");
  await waitFor("document.body?.innerText.includes('ACL and API Key impact') && document.body?.innerText.includes('ops-key')", "expanded Model impact facts");
  await screenshot(screenshots.desktopImpact);
  await clickButton("Delete Model", "Delete Model gpt-4o?");
  await waitForRequest(
    (request) => request.method === "POST" && request.path === "/ai/manager/api/model/11/deletion/apply",
    "Model deletion apply",
  );

  await navigate("/logical-model", "stable-chat");
  await clickButton("Switch target", "stable-chat");
  await waitFor("document.body?.innerText.includes('Choose a new physical target')", "target picker");
  const targetTrigger = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Choose a new physical target'));
    const button = [...(dialog?.querySelectorAll('button') ?? [])].find((node) => node.getAttribute('role') === 'combobox');
    if (!button) return null;
    const rect = button.getBoundingClientRect();
    return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
  })()`);
  assert.ok(targetTrigger, "target Select trigger should be reachable");
  await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...targetTrigger, button: "left", clickCount: 1 });
  await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...targetTrigger, button: "left", clickCount: 1 });
  await chooseVisibleOption("standby/gpt-4o-next");
  await waitFor("document.body?.innerText.includes('A disabled Provider or Model can be bound')", "disabled binding fact");
  await clickButton("Review switch", "Choose a new physical target");
  await waitFor("document.body?.innerText.includes('Switch target for stable-chat')", "switch preview");
  await waitFor("[...document.querySelectorAll('[role=dialog] button')].some((button) => button.textContent.includes('Switch target') && !button.disabled)", "switch preview ready");
  await clickButton("Switch target", "Switch target for stable-chat");
  await waitFor("document.body?.innerText.includes('The preview is stale')", "1213 stale state");
  await clickButton("Load fresh preview", "The preview is stale");
  await waitFor(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Switch target for stable-chat'));
    return [...(dialog?.querySelectorAll('button') ?? [])].some((button) => button.textContent.includes('Switch target') && !button.disabled);
  })()`, "fresh preview ready");
  const targetApplyPath = "/ai/manager/api/logical_model/41/target-switch/apply";
  const targetApplyCount = requestCount(targetApplyPath);
  await clickButton("Switch target", "Switch target for stable-chat");
  await waitForRequestCount(targetApplyPath, targetApplyCount + 1, "successful target switch apply");
  assert.equal(state.logicalTargetId, 12);
  await waitFor("[...document.querySelectorAll('tr')].some((row) => row.textContent.includes('stable-chat') && row.textContent.includes('gpt-4o-next'))", "target switch refreshed list");

  await clickTrash("stable-chat");
  await waitFor("document.body?.innerText.includes('A standard confirmation is sufficient.')", "light Logical deletion");
  const logicalApplyCount = requestCount("/ai/manager/api/logical_model/41/deletion/apply");
  await clickButton("Cancel", "Delete Logical Model stable-chat?");
  assert.equal(requestCount("/ai/manager/api/logical_model/41/deletion/apply"), logicalApplyCount, "light delete cancel must issue zero apply");

  await navigate("/provider", "OpenAI Main");
  await clickTrash("OpenAI Main");
  await waitFor("document.body?.innerText.includes('Delete Provider OpenAI Main?')", "expanded Provider deletion");
  await waitFor("document.body?.innerText.includes('ops-key') && document.body?.innerText.includes('Dependent configuration')", "Provider impact facts");
  const apiLink = await evaluate(`(() => {
    const link = [...document.querySelectorAll('a')].find((node) => node.textContent.includes('ops-key'));
    if (!link) return null;
    const href = link.getAttribute('href');
    link.click();
    return href;
  })()`);
  assert.match(apiLink ?? "", /\/api_key\?api_key_id=91$/, "affected API Key should use the canonical stable-ID link");
  await waitFor("document.body?.innerText.includes('API Key Management') && document.body?.innerText.includes('ops-key')", "linked API Key page");
  await waitFor("location.pathname.endsWith('/api_key')", "canonical API Key route");
  await waitForRequest(
    (request) => request.path === "/ai/manager/api/api_key/91",
    "linked API Key detail",
  );

  await navigate("/provider", "OpenAI Main");
  await clickTrash("OpenAI Main");
  const providerApplyPath = "/ai/manager/api/provider/7/deletion/apply";
  const providerApplyCount = requestCount(providerApplyPath);
  await waitFor(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Provider OpenAI Main?'));
    return [...(dialog?.querySelectorAll('button') ?? [])].some((button) => button.textContent.includes('Delete Provider') && !button.disabled);
  })()`, "Provider deletion preview ready");
  await clickButton("Delete Provider", "Delete Provider OpenAI Main?");
  await waitFor("document.body?.innerText.includes('Database committed; runtime is fail-closed')", "1202 committed state");
  assert.equal(requestCount(providerApplyPath), providerApplyCount + 1, "committed Provider deletion must not replay");
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(requestCount(providerApplyPath), providerApplyCount + 1, "committed Provider deletion remains single-shot");
  await screenshot(screenshots.desktopCommitted);
  await clickButton("Close", "Database committed; runtime is fail-closed");

  await setViewport(375, 812, true);
  await navigate("/provider/edit/7?tab=models", "Models");
  await waitFor("[...document.querySelectorAll('input')].some((input) => input.value === 'gpt-4o')", "mobile Provider saved Model row");
  await assertNoHorizontalOverflow("mobile Provider Models");
  state.quickMode = "UNCHANGED";
  await clickButton("Quick publish", "gpt-4o");
  await waitFor("document.body?.innerText.includes('Quick publish Logical Model')", "mobile quick dialog");
  await new Promise((resolve) => setTimeout(resolve, 350));
  const quickDialogGeometry = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Quick publish Logical Model'));
    if (!dialog) return null;
    const rect = dialog.getBoundingClientRect();
    return { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom, width: rect.width };
  })()`);
  assert.ok(quickDialogGeometry, "mobile quick dialog should be measurable");
  assert.ok(quickDialogGeometry.left >= -1 && quickDialogGeometry.right <= 376, `mobile quick dialog should fit: ${JSON.stringify(quickDialogGeometry)}`);
  await screenshot(screenshots.mobileQuick);
  await clickButton("Cancel", "Quick publish Logical Model");

  await clickTrash("Models");
  await waitFor("document.body?.innerText.includes('Delete Model gpt-4o?')", "mobile expanded impact");
  const previewConfirmDisabled = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Model gpt-4o?'));
    return [...(dialog?.querySelectorAll('button') ?? [])].find((button) => button.textContent.includes('Delete Model'))?.disabled ?? null;
  })()`);
  assert.equal(previewConfirmDisabled, true, "impact confirmation must be disabled while preview is loading");
  await waitFor(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Model gpt-4o?'));
    return [...(dialog?.querySelectorAll('button') ?? [])].some((button) => button.textContent.includes('Delete Model') && !button.disabled);
  })()`, "mobile impact preview ready");
  const impactA11y = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Model gpt-4o?'));
    if (!dialog) return null;
    const rect = dialog.getBoundingClientRect();
    return {
      left: rect.left,
      right: rect.right,
      width: rect.width,
      labelled: Boolean(dialog.getAttribute('aria-labelledby')),
      described: Boolean(dialog.getAttribute('aria-describedby')),
      activeInside: dialog.contains(document.activeElement),
      confirmDisabled: [...dialog.querySelectorAll('button')].find((button) => button.textContent.includes('Delete Model'))?.disabled,
    };
  })()`);
  assert.ok(impactA11y, "mobile impact dialog should be measurable");
  assert.ok(impactA11y.left >= -1 && impactA11y.right <= 376, `mobile impact dialog should fit: ${JSON.stringify(impactA11y)}`);
  assert.equal(impactA11y.labelled, true, "impact dialog must have an accessible title");
  assert.equal(impactA11y.described, true, "impact dialog must have an accessible description");
  assert.equal(impactA11y.activeInside, true, "impact dialog must capture focus");
  assert.equal(impactA11y.confirmDisabled, false, "ready impact confirmation must be enabled");
  await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab" });
  await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Tab", code: "Tab" });
  await waitFor(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')].find((node) => node.textContent.includes('Delete Model gpt-4o?'));
    return Boolean(dialog?.contains(document.activeElement));
  })()`, "focus remains trapped after Tab");
  await assertNoHorizontalOverflow("mobile expanded impact");
  await screenshot(screenshots.mobileImpact);
  await clickButton("Cancel", "Delete Model gpt-4o?");

  await evaluate("localStorage.setItem('lang', 'zh')");
  await cdp.send("Page.reload", { ignoreCache: true });
  await waitFor("document.body?.innerText.includes('快捷发布')", "Chinese lifecycle copy");
  await assertNoHorizontalOverflow("mobile Chinese lifecycle UI");
  await screenshot(screenshots.mobileZh);

  const lifecycleMutations = state.requests.filter(
    (request) => request.method === "POST" && /quick-publish|target-switch|deletion/.test(request.path),
  );
  assert.ok(lifecycleMutations.length >= 13, `expected at least 13 lifecycle interactions, got ${lifecycleMutations.length}`);

  console.log(JSON.stringify({
    result: "passed",
    chrome: await evaluate("navigator.userAgent"),
    viewports: ["1440x900", "375x812"],
    interactions: {
      lifecycleRequests: lifecycleMutations.length,
      totalManagerRequests: state.requests.filter((request) => request.path.startsWith("/ai/manager/api/")).length,
      covered: [
        "direct toggle save/reload",
        "quick CREATED/UNCHANGED/invalid/SWITCH_REQUIRES_CONFIRMATION",
        "Model expanded delete",
        "Logical target switch cancel/1213/repreview/apply",
        "Logical light delete cancel",
        "Provider expanded delete/API Key link/1202 no replay",
        "mobile quick/impact/focus/overflow",
        "Chinese lifecycle copy",
      ],
    },
    screenshots,
  }, null, 2));
} catch (error) {
  console.error(error);
  if (chromeStderr) console.error(chromeStderr.slice(-4000));
  process.exitCode = 1;
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  await new Promise((resolve) => server.close(resolve));
  await Promise.race([
    chromeExit,
    new Promise((resolve) => setTimeout(resolve, 2_000)),
  ]);
  rmSync(chromeProfile, {
    recursive: true,
    force: true,
    maxRetries: 5,
    retryDelay: 100,
  });
  if (ownedScreenshotRoot) {
    rmSync(ownedScreenshotRoot, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 100,
    });
  }
}
