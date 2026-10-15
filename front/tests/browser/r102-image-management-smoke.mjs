#!/usr/bin/env node

// Historical R10.2 image-management scenario. Its --tables-only check still
// exercises the current list layout; full old-management behavior is not the
// current User-login acceptance gate.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const frontRoot = join(fileURLToPath(new URL("../../", import.meta.url)));
const distRoot = join(frontRoot, "dist");
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const temporaryRoot = mkdtempSync(join(tmpdir(), "cyder-r102-image-management-"));
const chromeProfile = join(temporaryRoot, "chrome-profile");
const tablesOnly = process.argv.includes("--tables-only");
const now = Date.now();
const rawPayloadCanary = "R102_RAW_PAYLOAD_MUST_NOT_ENTER_BROWSER_STORAGE";
const secretCanary = "R102_SECRET_MUST_NOT_ENTER_BROWSER_STORAGE";

statSync(join(distRoot, "index.html"));

const provider = {
  id: 7,
  provider_key: "image-main",
  name: "Image Main",
  is_enabled: true,
  channel_type: "OPENAI",
  balance_query_available: false,
};

const operationsFor = (capabilities) =>
  ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS"].map(
    (operation) => ({ operation, executable: capabilities.includes(operation), failure: null }),
  );

const model = (id, publicName, capabilities, overrides = {}) => ({
  id,
  version_id: id + 1000,
  provider_id: provider.id,
  revision: 3,
  public_name: publicName,
  upstream_model_name: `${publicName}-upstream`,
  is_enabled: true,
  direct_access_enabled: true,
  capabilities,
  default_image_tool_model_id: null,
  billing_profiles: capabilities
    .filter((capability) => ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS", "HOSTED_IMAGE_TOOL"].includes(capability))
    .map((scene, index) => ({
      id: id * 100 + index,
      version_id: id * 1000 + index,
      revision: 1,
      scene,
      accounting_mode: "COST_ONLY",
      rate_card_id: null,
    })),
  channel_operations: operationsFor(capabilities),
  ...overrides,
});

let primaryModel = model(11, "image-primary", [
  "CONVERSATION",
  "IMAGE_GENERATION",
  "CONVERSATION_IMAGE_OUTPUT",
]);
const toolModel = model(12, "tool-image", ["HOSTED_IMAGE_TOOL"]);
const alternateModel = model(13, "image-alternate", ["IMAGE_GENERATION", "IMAGE_EDIT"]);
const extraModels = Array.from({ length: 21 }, (_, index) =>
  model(100 + index, `image-model-${String(index + 1).padStart(2, "0")}`, ["IMAGE_GENERATION"]),
);
const createdModels = [];
const allModels = () => [primaryModel, toolModel, alternateModel, ...extraModels, ...createdModels];

let logicalPrimary = {
  id: 41,
  version_id: 1041,
  revision: 4,
  public_name: "public-image",
  description: "Operator image alias",
  target_model_id: 11,
  is_enabled: true,
  capability_policy: { mode: "FOLLOW_TARGET" },
  effective_capabilities: [...primaryModel.capabilities],
  operations: operationsFor(primaryModel.capabilities).map(({ operation, executable }) => ({ operation, executable })),
};
const extraLogical = Array.from({ length: 23 }, (_, index) => ({
  ...logicalPrimary,
  id: 200 + index,
  version_id: 1200 + index,
  public_name: `public-image-${String(index + 1).padStart(2, "0")}`,
}));
const logicalList = () => [logicalPrimary, ...extraLogical];

const usageImageFinal = {
  measure: "IMAGE",
  direction: "OUTPUT",
  modality: "IMAGE",
  cache: "NOT_APPLICABLE",
  purpose: "FINAL_IMAGE",
  scope: "COMPONENT",
};
const specPrice = {
  selector: { kind: "USAGE", key: usageImageFinal },
  unit_price: {
    mode: "SPEC_TABLE",
    pricing_quantity: 1,
    dimensions: { pixel_size: true, resolution_tier: true, quality: true },
    rows: [
      {
        spec: {
          width: 1024,
          height: 1024,
          resolution_tier: { namespace: "openai", value: "1K" },
          quality: { namespace: "openai", value: "high" },
        },
        amount_picos: 2_500_000_000,
      },
    ],
    unmatched_spec_default_price: 3_000_000_000,
  },
  charge_trigger: null,
};
const rateCard = (
  id,
  name = `Image card ${id}`,
  scene = "IMAGE_GENERATION",
  currencyCode = "USD",
) => ({
  id,
  name,
  description: "Exact image specification pricing",
  scene,
  currency_code: currencyCode,
  revision: 2,
  archived_at: null,
  versions: [
    {
      id: id * 10,
      version_no: 1,
      effective_from: now - 60_000,
      pricing_schema_version: 2,
      pricing: {
        standard: {
          tier_basis: null,
          base: { min_basis_quantity: 0, items: [specPrice] },
          tiers: [],
        },
        scheduled: null,
      },
      payload_hash: "a".repeat(64),
      cancelled_at: null,
      cancellation_reason: null,
      created_at: now - 120_000,
    },
  ],
});
const primaryRateCard = rateCard(301, "Image generation USD");
const conversationRateCard = rateCard(302, "Conversation CNY", "CONVERSATION", "CNY");
const rateCards = [
  primaryRateCard,
  conversationRateCard,
  ...Array.from({ length: 23 }, (_, index) => rateCard(400 + index)),
];

const costSummary = {
  rating_status: "PARTIALLY_RATED",
  component_count: 2,
  unknown_component_count: 1,
  single_source_currency: null,
  known_source_amount_picos: null,
  usd_amount_picos: null,
};
const recordItem = (index) => ({
  record_id: 500 + index,
  request_id: index === 0 ? "r102-browser-request" : `r102-browser-request-${index}`,
  api_key_id: 91,
  api_key_name: "image-key",
  user_id: 11,
  user_name: "Image User",
  operation: "IMAGE_GENERATION",
  status: "SUCCESS",
  terminal_stage: "downstream_send",
  visibility: "body_started",
  error_code: null,
  requested_model_name: "public-image",
  logical_model_name: index % 2 === 0 ? "public-image-alias" : null,
  physical_model_name: "image-primary",
  upstream_model_name: index % 2 === 0 ? "vendor/image-primary-2024" : "image-primary",
  known_input_tokens: index % 2 === 0 ? 0 : 120,
  known_output_tokens: index % 2 === 0 ? 12 : 0,
  received_at: now - index * 1000,
  request_count: 1,
  usage_completeness: "PARTIAL",
  usage_finality: "FINAL",
  settlement_status: "PARTIALLY_SETTLED",
  cost: costSummary,
});
const recordItems = Array.from({ length: 24 }, (_, index) => recordItem(index));
const recordDetail = {
  ...recordItems[0],
  cost: {
    rating_status: "PARTIALLY_RATED",
    component_count: 2,
    unknown_component_count: 1,
    single_source_currency: null,
    known_source_amount_picos: null,
    known_source_amount_picos_exact: null,
    usd_amount_picos: null,
    usd_amount_picos_exact: null,
  },
  cost_lines: [
    {
      component_ordinal: 0,
      line_ordinal: 0,
      selector_kind: "USAGE",
      measure: "IMAGE",
      direction: "OUTPUT",
      modality: "IMAGE",
      cache_kind: "NOT_APPLICABLE",
      purpose: "FINAL_IMAGE",
      observation_scope: "COMPONENT",
      quantity: 1,
      pricing_quantity: 1,
      unit_amount_picos: 4000000000000,
      unit_amount_picos_exact: "4000000000000",
      amount_picos: 0,
      amount_picos_exact: "0",
      unit_price_source: "RATE_CARD",
      image_result_id: null,
    },
  ],
  usage_quantities: [
    {
      component_ordinal: 0,
      quantity_ordinal: 0,
      measure: "IMAGE",
      direction: "OUTPUT",
      modality: "IMAGE",
      cache_kind: "NOT_APPLICABLE",
      purpose: "FINAL_IMAGE",
      observation_scope: "COMPONENT",
      accounting_role: "EXCLUSIVE",
      availability: "KNOWN",
      quantity: 1,
      source: "PROVIDER_REPORTED",
      unknown_reason: null,
    },
    {
      component_ordinal: 1,
      quantity_ordinal: 0,
      measure: "TOKEN",
      direction: "OUTPUT",
      modality: "TEXT",
      cache_kind: "NOT_APPLICABLE",
      purpose: "STANDARD",
      observation_scope: "COMPONENT",
      accounting_role: "EXCLUSIVE",
      availability: "UNKNOWN",
      quantity: null,
      source: null,
      unknown_reason: "TERMINAL_USAGE_NOT_OBSERVED",
    },
  ],
  image_results: [
    {
      component_ordinal: 0,
      result_ordinal: 0,
      result_id: "image-final-1",
      result_class: "FINAL",
      source: "PROVIDER_RESPONSE",
      projected: true,
      width: 1024,
      height: 1024,
      resolution_namespace: "openai",
      resolution_value: "1K",
      quality_namespace: "openai",
      quality_value: "high",
    },
  ],
  cost_components: [
    {
      component_ordinal: 0,
      component_role: "PRIMARY",
      provider_id: 7,
      model_id: 11,
      rating_status: "RATED",
      source_currency_code: "EUR",
      source_amount_picos: 0,
      valuation_amount_picos: "0",
      usd_amount_picos: 0,
      wallet_debit_enabled: false,
      cost_attribution: "INCLUDED",
    },
    {
      component_ordinal: 1,
      component_role: "HOSTED_IMAGE_TOOL",
      provider_id: 7,
      model_id: 12,
      rating_status: "PARTIALLY_RATED",
      source_currency_code: "CNY",
      source_amount_picos: 2_000_000_000_000,
      valuation_amount_picos: "2000000000000",
      usd_amount_picos: null,
      wallet_debit_enabled: true,
      cost_attribution: "UNCLASSIFIED",
    },
  ],
  credit_settlement: {
    status: "PARTIALLY_SETTLED",
    credit_account_id: 700,
    account_currency_code: "USD",
    converted_amount_picos: 0,
    unknown_exposure_added: true,
    failure_reason: "one component has no USD projection",
    components: [
      {
        component_ordinal: 0,
        source_currency_code: "EUR",
        source_amount_picos: 0,
        account_currency_code: "USD",
        converted_amount_picos: 0,
        issue_code: null,
      },
      {
        component_ordinal: 1,
        source_currency_code: "CNY",
        source_amount_picos: 2_000_000_000_000,
        account_currency_code: "USD",
        converted_amount_picos: null,
        issue_code: "MISSING_FX",
      },
    ],
  },
  wallet_debit: null,
  valuation_usd: {
    amount_kind: "VALUATION",
    schema_version: 3,
    source_coverage: "PARTIAL",
    usd_amount_picos: null,
    components: [
      { component_ordinal: 0, source_currency_code: "EUR", source_amount_picos: "0", usd_amount_picos: "0", missing_reason: null },
      { component_ordinal: 1, source_currency_code: "CNY", source_amount_picos: "2000000000000", usd_amount_picos: null, missing_reason: "USD_FX_UNAVAILABLE" },
    ],
  },
  wallet_usd: null,
  diagnostics: [{ ordinal: 0, code: "USAGE_OBSERVATION_DEGRADED", component_ordinal: 1, detail: "terminal usage missing" }],
};

const state = {
  modelUpdates: [],
  modelCreates: [],
  billingProfileUpdates: [],
  logicalUpdates: [],
  rateCardListAttempts: 0,
  rateCardPageListAttempts: 0,
  rateCardPageFailureEmitted: false,
  artifactStarted: false,
  artifactAborted: false,
  browserErrors: [],
  browserRequests: [],
  recordQueries: [],
};

const mime = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".svg", "image/svg+xml"],
  [".woff2", "font/woff2"],
]);
const json = (res, status, data) => {
  res.writeHead(status, { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" });
  res.end(JSON.stringify(status < 400 ? { code: 0, data } : data));
};
const requestBody = async (req) => {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  const body = Buffer.concat(chunks).toString("utf8");
  return body ? JSON.parse(body) : {};
};
const modelDetail = (value) => ({ ...value, request_patch_variants: [] });

const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const path = url.pathname;
  if (path === "/api/auth/bootstrap/status") return json(res, 200, { initialized: true });
  if (path === "/api/auth/access") {
    return json(res, 200, {
      access_token: "r102-browser-access",
      subject: { user_id: 1, username: "admin", nickname: "Administrator", role: "admin", is_enabled: true },
      reauth: { scope: "secret_governance", method: "password", verified_until: Math.floor(Date.now() / 1000) + 3600 },
    });
  }
  if (path === "/api/admin/provider/summary/list") return json(res, 200, [provider]);
  if (path === "/api/admin/model/list") return json(res, 200, allModels());
  if (path === "/api/admin/model" && req.method === "POST") {
    const body = await requestBody(req);
    state.modelCreates.push(body);
    const created = model(301, body.public_name, body.capabilities, {
      ...body,
      version_id: 1301,
      revision: 0,
      channel_operations: operationsFor(body.capabilities),
      billing_profiles: body.billing_profiles.map((profile, index) => ({
        ...profile,
        id: 30100 + index,
        version_id: 301000 + index,
        revision: 0,
      })),
    });
    createdModels.push(created);
    return json(res, 200, created);
  }
  if (path === "/api/admin/model/301" && req.method === "GET") return json(res, 200, modelDetail(createdModels[0]));
  if (path === "/api/admin/model/11" && req.method === "GET") return json(res, 200, modelDetail(primaryModel));
  if (path === "/api/admin/model/11" && req.method === "PUT") {
    const body = await requestBody(req);
    state.modelUpdates.push(body);
    primaryModel = {
      ...primaryModel,
      ...body,
      revision: primaryModel.revision + 1,
      version_id: primaryModel.version_id + 1,
      channel_operations: operationsFor(body.capabilities),
    };
    return json(res, 200, primaryModel);
  }
  if (path.startsWith("/api/admin/model/11/billing-profile/") && req.method === "PUT") {
    const scene = decodeURIComponent(path.split("/").at(-1));
    const body = await requestBody(req);
    state.billingProfileUpdates.push({ scene, ...body });
    const index = primaryModel.billing_profiles.findIndex((profile) => profile.scene === scene);
    const current = primaryModel.billing_profiles[index];
    const updated = {
      ...current,
      ...body,
      revision: current.revision + 1,
      version_id: current.version_id + 1,
    };
    primaryModel = {
      ...primaryModel,
      billing_profiles: primaryModel.billing_profiles.map((profile, profileIndex) =>
        profileIndex === index ? updated : profile,
      ),
    };
    return json(res, 200, updated);
  }
  if (path === "/api/admin/logical_model/list") return json(res, 200, logicalList());
  if (path === "/api/admin/logical_model/public-name-registry") {
    return json(res, 200, { trusted: true, family_count: 0, name_count: 0, families: [], diagnostics: [] });
  }
  if (path === "/api/admin/logical_model/41" && req.method === "GET") return json(res, 200, logicalPrimary);
  if (path === "/api/admin/logical_model/41" && req.method === "PUT") {
    const body = await requestBody(req);
    state.logicalUpdates.push(body);
    const target = allModels().find((candidate) => candidate.id === body.target_model_id);
    logicalPrimary = {
      ...logicalPrimary,
      ...body,
      revision: logicalPrimary.revision + 1,
      version_id: logicalPrimary.version_id + 1,
      effective_capabilities:
        body.capability_policy.mode === "ALLOW_ONLY"
          ? body.capability_policy.capabilities.filter((capability) => target?.capabilities.includes(capability))
          : [...(target?.capabilities ?? [])],
      operations: operationsFor(target?.capabilities ?? []).map(({ operation, executable }) => ({ operation, executable })),
    };
    return json(res, 200, logicalPrimary);
  }
  if (path === "/api/admin/rate-card/list") {
    state.rateCardListAttempts += 1;
    if (req.headers.referer?.endsWith("/app/admin/rate-card")) {
      state.rateCardPageListAttempts += 1;
    }
    if (
      !tablesOnly &&
      req.headers.referer?.endsWith("/app/admin/rate-card") &&
      !state.rateCardPageFailureEmitted
    ) {
      state.rateCardPageFailureEmitted = true;
      return json(res, 503, { message: "synthetic Rate Card outage" });
    }
    return json(res, 200, rateCards);
  }
  if (path === "/api/admin/rate-card/301") return json(res, 200, primaryRateCard);
  if (path === "/api/admin/statistics/context") return json(res, 200, {
    timezone: "UTC", server_time_ms: now, max_range_days: 366, max_points: 1000,
    presets: [], granularities: [], entity_kind: "USER",
    options: { items: [{ id: 11, name: "Image User", deleted: false }], next_offset: null },
  });
  if (path === "/api/admin/request-records") {
    state.recordQueries.push(url.searchParams.toString());
    return json(res, 200, {
      items: recordItems,
      next_cursor: null,
      page: null,
      page_size: null,
      total: null,
      snapshot_at: now,
    });
  }
  if (path === "/api/admin/request-records/r102-browser-request") return json(res, 200, recordDetail);
  if (path === "/api/admin/request-records/r102-browser-request/artifacts") {
    state.artifactStarted = true;
    let completed = false;
    const timer = setTimeout(() => {
      completed = true;
      json(res, 200, {
        request_id: "r102-browser-request",
        operation: "IMAGE_GENERATION",
        actual_response_mode: "NON_STREAMING",
        downstream_http_status: 200,
        artifacts: [],
      });
    }, 5000);
    const markAborted = () => {
      if (!completed) {
        state.artifactAborted = true;
        clearTimeout(timer);
      }
    };
    req.once("aborted", markAborted);
    res.once("close", markAborted);
    return;
  }
  if (path === "/api/admin/request-evidence/runtime") {
    return json(res, 200, { evidence_schema_version: 21, lifecycle: "OPEN", accepting: true, degraded: false });
  }
  if (path.startsWith("/api/")) return json(res, 200, []);

  const prefix = "/app/";
  if (path.startsWith(prefix) && path !== prefix) {
    const candidate = join(distRoot, normalize(path.slice(prefix.length)));
    try {
      if (statSync(candidate).isFile()) {
        res.writeHead(200, { "content-type": mime.get(extname(candidate)) ?? "application/octet-stream" });
        return res.end(readFileSync(candidate));
      }
    } catch {
      // Vue Router owns non-file paths.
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
          state.browserErrors.push(message.params?.exceptionDetails?.text ?? "uncaught browser exception");
        }
        if (message.method === "Runtime.consoleAPICalled" && message.params?.type === "error") {
          state.browserErrors.push(message.params.args?.map((arg) => arg.value ?? arg.description).join(" ") ?? "console error");
        }
        if (message.method === "Network.requestWillBeSent") {
          state.browserRequests.push(message.params.request.url);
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
try {
  await pollJson("/json/version");
  const target = await pollJson(
    `/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/app/admin/model`)}`,
    { method: "PUT" },
  );
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await Promise.all([
    cdp.send("Page.enable"),
    cdp.send("Runtime.enable"),
    cdp.send("Network.enable"),
  ]);

  const evaluate = async (expression) => {
    const result = await cdp.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) {
      throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text ?? "browser evaluation failed");
    }
    return result.result.value;
  };
  const waitFor = async (expression, label, timeout = 10_000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (await evaluate(expression)) return;
      await delay(80);
    }
    throw new Error(`timed out waiting for ${label}\nURL: ${await evaluate("location.href")}\nBODY:\n${await evaluate("document.body?.innerText ?? ''")}`);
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
  const pointFor = async (expression) => evaluate(`(() => {
    const node = ${expression};
    node?.scrollIntoView({ block: 'center', inline: 'center' });
    const rect = node?.getBoundingClientRect();
    return rect ? { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 } : null;
  })()`);
  const mouseClick = async (expression) => {
    const point = await pointFor(expression);
    if (!point) return false;
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", x: point.x, y: point.y, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: point.x, y: point.y, button: "left", clickCount: 1 });
    return true;
  };
  const touchTap = async (expression) => {
    return evaluate(`(() => {
      const node = ${expression};
      if (!node) return false;
      node.scrollIntoView({ block: 'center', inline: 'center' });
      node.dispatchEvent(new TouchEvent('touchstart', { bubbles: true, cancelable: true }));
      node.dispatchEvent(new TouchEvent('touchend', { bubbles: true, cancelable: true }));
      node.click();
      return true;
    })()`);
  };
  const pressKey = async (key, code, virtualKeyCode) => {
    await cdp.send("Input.dispatchKeyEvent", {
      type: "rawKeyDown",
      key,
      code,
      windowsVirtualKeyCode: virtualKeyCode,
      nativeVirtualKeyCode: virtualKeyCode,
    });
    await cdp.send("Input.dispatchKeyEvent", {
      type: "keyUp",
      key,
      code,
      windowsVirtualKeyCode: virtualKeyCode,
      nativeVirtualKeyCode: virtualKeyCode,
    });
  };
  const textNode = (selector, text) =>
    `[...document.querySelectorAll(${JSON.stringify(selector)})].find((node) => node.textContent?.trim().includes(${JSON.stringify(text)}))`;
  const clickText = (selector, text) => mouseClick(textNode(selector, text));
  const pageMetrics = () => evaluate(`({ documentWidth: document.documentElement.scrollWidth, viewportWidth: innerWidth, bodyText: document.body?.innerText ?? '' })`);
  const assertFits = async (label) => {
    const metrics = await pageMetrics();
    assert.ok(metrics.documentWidth <= metrics.viewportWidth + 1, `${label} must not horizontally overflow: ${JSON.stringify(metrics)}`);
    return metrics;
  };
  const assertTable = async (path, label, expectedText) => {
    await navigate(path, 1440, 900, false);
    await waitFor("Boolean(document.querySelector(\"[data-scroll-owner='table'] tbody tr\"))", `${label} desktop rows`);
    const desktop = await evaluate(`(() => {
      const table = document.querySelector("[data-scroll-owner='table']");
      const header = table?.querySelector('[data-sticky="true"]');
      if (!table || !header) return null;
      table.scrollTop = table.scrollHeight;
      table.scrollLeft = table.scrollWidth;
      return {
        rows: table.querySelectorAll('tbody tr').length,
        overflowY: getComputedStyle(table).overflowY,
        sticky: getComputedStyle(header).position,
        scrollTop: table.scrollTop,
        text: document.body?.innerText.includes(${JSON.stringify(expectedText)}) ?? false,
        documentWidth: document.documentElement.scrollWidth,
        viewportWidth: innerWidth,
      };
    })()`);
    assert.ok(desktop?.rows >= 20, `${label} should render current list fixtures: ${JSON.stringify(desktop)}`);
    assert.equal(desktop.overflowY, "auto", `${label} table owns vertical scrolling`);
    assert.equal(desktop.sticky, "sticky", `${label} header remains sticky`);
    assert.ok(desktop.scrollTop > 0, `${label} table should scroll`);
    assert.equal(desktop.text, true, `${label} should render current contract text`);
    assert.ok(desktop.documentWidth <= desktop.viewportWidth + 1, `${label} desktop should fit`);

    await navigate(path, 390, 844, true);
    await waitFor(
      `document.body?.innerText.includes(${JSON.stringify(expectedText)})`,
      `${label} mobile content`,
    );
    const mobile = await assertFits(`${label} mobile`);
    assert.ok(mobile.bodyText.includes(expectedText), `${label} mobile keeps primary content reachable`);
    return { desktop, mobile: { documentWidth: mobile.documentWidth, viewportWidth: mobile.viewportWidth } };
  };

  if (tablesOnly) {
    const evidence = {
      model: await assertTable("model", "Model", "image-primary"),
      logical: await assertTable("logical-model", "Logical Model", "public-image"),
      rateCard: await assertTable("rate-card", "Rate Card", "Image generation USD"),
      record: await assertTable("record", "Request Record", "public-image"),
    };
    await navigate("record", 1440, 900, false);
    await waitFor(
      "document.querySelectorAll(\"[data-scroll-owner='table'] tbody tr\").length >= 2",
      "record identity rows",
    );
    const identityIcons = await evaluate(`(() => {
      const rows = [...document.querySelectorAll("[data-scroll-owner='table'] tbody tr")];
      const iconOf = (row) => row?.querySelector("button:has(svg.lucide-info)") ?? null;
      const identities = { aliased: Boolean(iconOf(rows[0])), direct: Boolean(iconOf(rows[1])) };
      iconOf(rows[0])?.click();
      return identities;
    })()`);
    assert.equal(identityIcons.aliased, true, "an aliased request must expose the model identity icon");
    assert.equal(identityIcons.direct, false, "a direct request without upstream rename must not show the icon");
    await waitFor(
      "Boolean(document.querySelector('[data-slot=popover-content]'))",
      "record model identity popover",
    );
    const identityText = await evaluate(
      "document.querySelector('[data-slot=popover-content]')?.innerText ?? ''",
    );
    for (const expected of ["Logical model", "public-image-alias", "Physical model", "image-primary", "Upstream model", "vendor/image-primary-2024"]) {
      assert.ok(identityText.includes(expected), `identity popover should render ${expected}: ${identityText}`);
    }
    assert.equal(
      await evaluate("document.querySelector('[data-slot=drawer-content]') !== null"),
      false,
      "opening the identity popover must not open the record drawer",
    );
    const recordTableText = await evaluate(
      "document.querySelector(\"[data-scroll-owner='table'] tbody\")?.innerText ?? ''",
    );
    assert.equal(recordTableText.includes("Image User"), true, "Record rows show User attribution");
    await navigate("record?user_id=11", 1440, 900, false);
    await waitFor(
      "document.querySelectorAll(\"[data-scroll-owner='table'] tbody tr\").length >= 2",
      "User-filtered record rows",
    );
    assert.ok(
      state.recordQueries.some((query) => new URLSearchParams(query).get("user_id") === "11"),
      `Record User route must reach the Manager filter: ${JSON.stringify(state.recordQueries)}`,
    );
    assert.equal(
      recordTableText.includes("r102-browser-request"),
      false,
      "the model column must not render the request id",
    );
    const usageCell = await evaluate(
      "document.querySelector(\"[data-scroll-owner='table'] tbody tr td:nth-child(5)\")?.innerText?.trim() ?? ''",
    );
    assert.equal(usageCell.includes("Input 0"), false, `zero usage must stay hidden: ${usageCell}`);
    assert.ok(usageCell.includes("Output 12"), `non-zero usage must stay visible: ${usageCell}`);
    assert.equal(
      usageCell.includes("PARTIAL") || usageCell.includes("FINAL"),
      false,
      `usage completeness must stay out of the list: ${usageCell}`,
    );

    await navigate("rate-card", 1440, 900, false);
    await waitFor(
      "document.querySelectorAll(\"[data-scroll-owner='table'] tbody tr\").length >= 1",
      "rate card rows",
    );
    const rateCardEffectiveFrom = await evaluate(
      "document.querySelector(\"[data-scroll-owner='table'] tbody tr td:nth-child(5)\")?.innerText?.trim() ?? ''",
    );
    assert.match(
      rateCardEffectiveFrom,
      /(?:\d{4}\/\d{2}\/\d{2}|\d{2}\/\d{2}\/\d{4})/,
      `Rate Card list must render the effective time: ${rateCardEffectiveFrom}`,
    );

    assert.deepEqual(state.browserErrors, [], `table browser run emitted errors: ${JSON.stringify(state.browserErrors)}`);
    console.log(JSON.stringify({ passed: true, mode: "tables", evidence, identityIcons }, null, 2));
  } else {
    await navigate("model?edit=11");
    await waitFor("document.body?.innerText.includes('Edit Model') && Boolean(document.querySelector('#default-image-tool'))", "model capability editor");
    assert.equal(await evaluate(`(() => { const button = ${textNode("button", "Billing by scene")}; button?.focus(); return document.activeElement === button; })()`), true);
    await pressKey("Enter", "Enter", 13);
    const conversationBillingArticle = `[...document.querySelectorAll('article')].find((node) => node.textContent?.includes('Conversation') && node.textContent?.includes('Save Changes'))`;
    await waitFor(
      `(${conversationBillingArticle})?.querySelectorAll('[role=switch]').length === 2 && (${conversationBillingArticle})?.querySelectorAll('[role=combobox]').length === 1`,
      "independent wallet and cost controls",
    );
    assert.equal(
      await evaluate(`(() => { const wallet = (${conversationBillingArticle})?.querySelector('#wallet-CONVERSATION'); const cost = (${conversationBillingArticle})?.querySelector('#cost-CONVERSATION'); if (wallet?.getAttribute('aria-checked') !== 'false' || cost?.getAttribute('aria-checked') !== 'true') return false; wallet.click(); return true; })()`),
      true,
    );
    await waitFor(
      `(${conversationBillingArticle})?.querySelector('#wallet-CONVERSATION')?.getAttribute('aria-checked') === 'true' && (${conversationBillingArticle})?.querySelector('#cost-CONVERSATION')?.getAttribute('aria-checked') === 'true'`,
      "wallet toggle preserves cost inclusion",
    );
    assert.equal(
      await evaluate(`(() => { const trigger = (${conversationBillingArticle})?.querySelector('[role=combobox]'); trigger?.focus(); return document.activeElement === trigger; })()`),
      true,
    );
    await pressKey("Enter", "Enter", 13);
    await waitFor(
      `(${conversationBillingArticle})?.querySelector('[role=combobox]')?.getAttribute('data-state') === 'open'`,
      "open Rate Card selector",
    );
    await waitFor(
      "Boolean([...document.querySelectorAll('[role=option]')].find((node) => node.textContent?.includes('Conversation CNY')))",
      "Rate Card binding option",
    );
    assert.equal(
      await evaluate(`(() => { const option = ${textNode("[role=option]", "Conversation CNY")}; option?.focus(); return document.activeElement === option; })()`),
      true,
    );
    await pressKey("Enter", "Enter", 13);
    await waitFor(
      `(${conversationBillingArticle})?.querySelectorAll('[role=combobox]').length === 1 && (${conversationBillingArticle})?.querySelector('[role=combobox]')?.getAttribute('data-state') === 'closed' && !document.querySelector('[role=option]') && (${conversationBillingArticle})?.textContent?.includes('automatically uses the single currently effective Version')`,
      "Rate Card root selection with automatic effective Version",
    );
    assert.equal(
      await evaluate(`(() => { const button = [...((${conversationBillingArticle})?.querySelectorAll('button') ?? [])].find((node) => node.textContent?.includes('Save')); button?.click(); return Boolean(button); })()`),
      true,
    );
    await waitFor(
      "document.body?.innerText.includes('Billing scene saved.')",
      "billing profile save",
    );
    assert.deepEqual(state.billingProfileUpdates, [
      {
        scene: "CONVERSATION",
        expected_revision: 1,
        accounting_mode: "WALLET_AND_COST",
        rate_card_id: 302,
      },
    ]);
    const searchBefore = state.rateCardListAttempts;
    assert.equal(await evaluate(`(() => { const input = (${conversationBillingArticle})?.querySelector('input'); if (!input) return false; input.value = 'Conversation'; input.dispatchEvent(new Event('input', { bubbles: true })); input.dispatchEvent(new KeyboardEvent('keyup', { key: 'Enter', bubbles: true })); return true; })()`), true);
    const searchDeadline = Date.now() + 3000;
    while (state.rateCardListAttempts <= searchBefore && Date.now() < searchDeadline) await delay(25);
    assert.ok(state.rateCardListAttempts > searchBefore, "Rate Card search must run");
    await waitFor(
      `(${conversationBillingArticle})?.querySelector('#wallet-CONVERSATION')?.getAttribute('aria-checked') === 'true' && (${conversationBillingArticle})?.querySelector('#cost-CONVERSATION')?.getAttribute('aria-checked') === 'true'`,
      "Rate Card search preserves both policy switches",
    );
    for (const [wallet, cost, mode, revision] of [
      [true, false, "WALLET_ONLY", 2],
      [false, false, "VALUATION_ONLY", 3],
      [false, true, "COST_ONLY", 4],
    ]) {
      for (const [id, enabled] of [["wallet-CONVERSATION", wallet], ["cost-CONVERSATION", cost]]) {
        const current = await evaluate(`(${conversationBillingArticle})?.querySelector('#${id}')?.getAttribute('aria-checked')`);
        if ((current === "true") !== enabled) {
          assert.equal(await evaluate(`(() => { const toggle = (${conversationBillingArticle})?.querySelector('#${id}'); toggle?.click(); return Boolean(toggle); })()`), true);
        }
      }
      await waitFor(
        `(${conversationBillingArticle})?.querySelector('#wallet-CONVERSATION')?.getAttribute('aria-checked') === '${wallet}' && (${conversationBillingArticle})?.querySelector('#cost-CONVERSATION')?.getAttribute('aria-checked') === '${cost}'`,
        `${mode} switch state`,
      );
      assert.equal(
        await evaluate(`(() => { const button = [...((${conversationBillingArticle})?.querySelectorAll('button') ?? [])].find((node) => node.textContent?.includes('Save')); button?.click(); return Boolean(button); })()`),
        true,
      );
      const deadline = Date.now() + 3000;
      while (state.billingProfileUpdates.length < revision && Date.now() < deadline) await delay(25);
      assert.equal(state.billingProfileUpdates.length, revision);
      assert.deepEqual(state.billingProfileUpdates.at(-1), {
        scene: "CONVERSATION",
        expected_revision: revision,
        accounting_mode: mode,
        rate_card_id: 302,
      });
      await waitFor(
        `(() => { const button = [...((${conversationBillingArticle})?.querySelectorAll('button') ?? [])].find((node) => node.textContent?.includes('Save')); return button && !button.disabled; })()`,
        `${mode} saved and reloaded`,
      );
    }
    await navigate("model?edit=11");
    await waitFor("document.body?.innerText.includes('Edit Model') && Boolean(document.querySelector('#default-image-tool'))", "reloaded model capability editor");
    assert.equal(await evaluate(`(() => { const button = ${textNode("button", "Billing by scene")}; button?.focus(); return document.activeElement === button; })()`), true);
    await pressKey("Enter", "Enter", 13);
    await waitFor(
      `(${conversationBillingArticle})?.querySelector('#wallet-CONVERSATION')?.getAttribute('aria-checked') === 'false' && (${conversationBillingArticle})?.querySelector('#cost-CONVERSATION')?.getAttribute('aria-checked') === 'true'`,
      "COST_ONLY survives page reload",
    );
    await waitFor(
      `Boolean(${textNode("button", "Basic Information")})`,
      "model edit basic information tab",
    );
    assert.equal(await clickText("button", "Basic Information"), true);
    const capabilityLabels = await evaluate(`([...document.querySelectorAll('label')].map((node) => node.textContent?.trim()).filter((text) => [
      'Conversation','Image generation','Image edit','Embedding','Rerank','Count tokens','Conversation image output','Hosted image tool'
    ].some((label) => text?.startsWith(label))))`);
    assert.equal(new Set(capabilityLabels.map((label) => label.split("\n")[0])).size, 8, "all eight capabilities need translated labels");
    assert.equal(await mouseClick("document.querySelector('#default-image-tool')"), true);
    await waitFor("Boolean([...document.querySelectorAll('[role=option]')].find((node) => node.textContent?.includes('tool-image')))", "default image tool option");
    assert.equal(await mouseClick(textNode("[role=option]", "tool-image")), true);
    const imageEditCheckbox = `${textNode("label", "Image edit")}?.querySelector('[role=checkbox]')`;
    assert.equal(
      await evaluate(`(() => { const checkbox = ${imageEditCheckbox}; checkbox?.scrollIntoView({ block: 'center' }); checkbox?.focus(); return document.activeElement === checkbox; })()`),
      true,
    );
    await cdp.send("Input.dispatchKeyEvent", {
      type: "rawKeyDown",
      key: " ",
      code: "Space",
      windowsVirtualKeyCode: 32,
      nativeVirtualKeyCode: 32,
    });
    await cdp.send("Input.dispatchKeyEvent", {
      type: "keyUp",
      key: " ",
      code: "Space",
      windowsVirtualKeyCode: 32,
      nativeVirtualKeyCode: 32,
    });
    await waitFor(
      `${imageEditCheckbox}?.getAttribute('data-state') === 'checked'`,
      "Image edit capability toggle",
    );
    const saveExpression = `${textNode("button", "Save")}`;
    assert.equal(await evaluate(`(() => { const button = ${saveExpression}; button?.focus(); return document.activeElement === button; })()`), true);
    await cdp.send("Input.dispatchKeyEvent", {
      type: "rawKeyDown",
      key: "Enter",
      code: "Enter",
      windowsVirtualKeyCode: 13,
      nativeVirtualKeyCode: 13,
    });
    await cdp.send("Input.dispatchKeyEvent", {
      type: "char",
      key: "Enter",
      code: "Enter",
      text: "\r",
      unmodifiedText: "\r",
    });
    await cdp.send("Input.dispatchKeyEvent", {
      type: "keyUp",
      key: "Enter",
      code: "Enter",
      windowsVirtualKeyCode: 13,
      nativeVirtualKeyCode: 13,
    });
    await waitFor("!document.body?.innerText.includes('Edit Model')", "model save close");
    assert.equal(state.modelUpdates.length, 1);
    assert.equal(state.modelUpdates[0].default_image_tool_model_id, 12);
    assert.ok(state.modelUpdates[0].capabilities.includes("IMAGE_EDIT"));
    assert.equal(Object.hasOwn(state.modelUpdates[0], "model_kind"), false);
    await navigate("model?edit=11");
    await waitFor("document.querySelector('#default-image-tool')?.textContent?.includes('tool-image')", "model readback");
    assert.equal(await evaluate(`${textNode("label", "Image edit")}?.querySelector('[role=checkbox]')?.getAttribute('data-state')`), "checked");

    await navigate("model");
    await waitFor(`Boolean(${textNode("button", "Create model")})`, "model create action");
    const createAction = textNode("button", "Create model");
    const providerTrigger = `(${createAction})?.parentElement?.querySelector('[role=combobox]')`;
    assert.equal(await mouseClick(providerTrigger), true);
    await waitFor(`Boolean(${textNode("[role=option]", "Image Main")})`, "create provider option");
    assert.equal(await mouseClick(textNode("[role=option]", "Image Main")), true);
    await waitFor(`(${createAction})?.disabled === false`, "create model enabled for selected provider");
    await waitFor("!document.querySelector('[role=option]')", "provider selector closed");
    assert.equal(await evaluate(`(() => { const button = ${createAction}; button?.click(); return Boolean(button); })()`), true);
    await waitFor("Boolean(document.querySelector('[data-create-accounting]'))", "create accounting controls");
    assert.equal(await evaluate("(() => { const input = document.querySelector('#upstream_model_name'); if (!input) return false; input.value = 'accounting-created'; input.dispatchEvent(new Event('input', { bubbles: true })); return true; })()"), true);
    assert.equal(await evaluate("(() => { const wallet = document.querySelector('#create-wallet-CONVERSATION'); const cost = document.querySelector('#create-cost-CONVERSATION'); if (wallet?.getAttribute('aria-checked') !== 'false' || cost?.getAttribute('aria-checked') !== 'true') return false; wallet.click(); cost.click(); return true; })()"), true);
    await waitFor("document.querySelector('#create-wallet-CONVERSATION')?.getAttribute('aria-checked') === 'true' && document.querySelector('#create-cost-CONVERSATION')?.getAttribute('aria-checked') === 'false'", "WALLET_ONLY create switches");
    assert.equal(await evaluate("(() => { const button = [...document.querySelectorAll('[role=dialog] button')].find((node) => node.textContent?.includes('Save')); button?.click(); return Boolean(button); })()"), true);
    await waitFor("document.querySelector('[role=dialog] [role=alert]')?.textContent?.includes('Wallet debit requires an explicit Rate Card')", "wallet create requires a binding");
    assert.equal(state.modelCreates.length, 0);
    assert.equal(await evaluate("document.querySelector('#create-cost-CONVERSATION')?.getAttribute('aria-checked')"), "false");
    const createCardTrigger = "document.querySelector('[data-create-accounting] article [role=combobox]')";
    assert.equal(await evaluate(`(() => { const trigger = ${createCardTrigger}; trigger?.focus(); return document.activeElement === trigger; })()`), true);
    await pressKey("Enter", "Enter", 13);
    await waitFor(`Boolean(${textNode("[role=option]", "Conversation CNY")})`, "create Rate Card option");
    assert.equal(await evaluate(`(() => { const option = ${textNode("[role=option]", "Conversation CNY")}; option?.focus(); return document.activeElement === option; })()`), true);
    await pressKey("Enter", "Enter", 13);
    await waitFor("!document.querySelector('[role=option]')", "create Rate Card selector closed");
    assert.equal(
      await evaluate("(() => { const button = [...document.querySelectorAll('[role=dialog] button')].find((node) => node.textContent?.includes('Save')); button?.click(); return Boolean(button); })()"),
      true,
      `create save control missing: ${await evaluate("document.body?.innerText ?? ''")} ${JSON.stringify(state.browserErrors)}`,
    );
    const createdDeadline = Date.now() + 3000;
    while (state.modelCreates.length < 1 && Date.now() < createdDeadline) await delay(25);
    assert.equal(state.modelCreates.length, 1);
    assert.equal(state.modelCreates[0].public_name, "accounting-created");
    assert.equal(state.modelCreates[0].upstream_model_name, "accounting-created");
    assert.deepEqual(state.modelCreates[0].billing_profiles, [{
      scene: "CONVERSATION", accounting_mode: "WALLET_ONLY", rate_card_id: 302,
    }]);
    await navigate("model?edit=301");
    await waitFor("document.body?.innerText.includes('Edit Model') && Boolean(document.querySelector('#upstream_model_name'))", "created model readback");
    assert.equal(await evaluate(`(() => { const button = ${textNode("button", "Billing by scene")}; button?.focus(); return document.activeElement === button; })()`), true);
    await pressKey("Enter", "Enter", 13);
    await waitFor("document.querySelector('#wallet-CONVERSATION')?.getAttribute('aria-checked') === 'true' && document.querySelector('#cost-CONVERSATION')?.getAttribute('aria-checked') === 'false'", "created WALLET_ONLY policy readback");

    await navigate("logical-model");
    await waitFor("Boolean(document.querySelector(\"[data-scroll-owner='table'] tbody tr\"))", "logical rows");
    assert.equal(
      await evaluate("(() => { const button = document.querySelector(\"[data-scroll-owner='table'] tbody tr button:last-child\"); button?.click(); return Boolean(button); })()"),
      true,
    );
    await waitFor("Boolean(document.querySelector('#logical-model-target'))", "logical editor");
    assert.equal(
      await evaluate("(() => { const trigger = document.querySelector('#logical-model-target'); trigger?.scrollIntoView({ block: 'center' }); trigger?.focus(); return document.activeElement === trigger; })()"),
      true,
    );
    await pressKey("Enter", "Enter", 13);
    await waitFor("Boolean([...document.querySelectorAll('[role=option]')].find((node) => node.textContent?.includes('image-alternate')))", "logical target option");
    assert.equal(
      await evaluate(`(() => { const option = ${textNode("[role=option]", "image-alternate")}; option?.focus(); return document.activeElement === option; })()`),
      true,
    );
    await pressKey("Enter", "Enter", 13);
    await waitFor("document.querySelector('#logical-model-target')?.textContent?.includes('image-alternate')", "logical target selection");
    const policyTrigger = `${textNode("legend", "Capability policy")}?.parentElement?.querySelector('[role=combobox]')`;
    assert.equal(
      await evaluate(`(() => { const trigger = ${policyTrigger}; trigger?.scrollIntoView({ block: 'center' }); trigger?.focus(); return document.activeElement === trigger; })()`),
      true,
    );
    await pressKey("Enter", "Enter", 13);
    await waitFor("Boolean([...document.querySelectorAll('[role=option]')].find((node) => node.textContent?.includes('Allow only')))", "ALLOW_ONLY option");
    assert.equal(
      await evaluate(`(() => { const option = ${textNode("[role=option]", "Allow only")}; option?.focus(); return document.activeElement === option; })()`),
      true,
    );
    await pressKey("Enter", "Enter", 13);
    await waitFor("document.body?.innerText.includes('No capabilities are currently effective.')", "empty capability policy");
    assert.equal(
      await evaluate("(() => { const form = document.querySelector('form'); form?.requestSubmit(); return Boolean(form); })()"),
      true,
    );
    await waitFor("!Boolean(document.querySelector('#logical-model-target'))", "logical save close");
    assert.equal(state.logicalUpdates.length, 1);
    assert.equal(state.logicalUpdates[0].target_model_id, 13);
    assert.deepEqual(state.logicalUpdates[0].capability_policy, { mode: "ALLOW_ONLY", capabilities: [] });
    await waitFor("document.body?.innerText.includes('Allow only') && document.body?.innerText.includes('image-alternate')", "logical readback");

    await navigate("rate-card");
    await waitFor("Boolean(document.querySelector('[role=alert]')) && document.body?.innerText.includes('Retry')", "Rate Card error retry");
    assert.equal(await clickText("button", "Retry"), true);
    await waitFor("document.body?.innerText.includes('Image generation USD')", "Rate Card retry success");
    assert.equal(state.rateCardPageListAttempts, 2);
    await navigate("rate-card/edit/301");
    await waitFor("document.body?.innerText.includes('1024×1024')", "image specification Rate Card");
    const rateText = await evaluate("document.body?.innerText ?? ''");
    for (const expected of ["Image generation", "USD", "1024×1024", "openai:1K", "openai:high", "Explicit unmatched-spec default"]) {
      assert.ok(rateText.includes(expected), `Rate Card should render ${expected}`);
    }

    await navigate("record?request_id=r102-browser-request&record_tab=overview");
    await waitFor("Boolean(document.querySelector('[data-record-usage-cost]'))", "record usage and cost detail");
    const recordText = await evaluate("document.body?.innerText ?? ''");
    for (const expected of ["Valuation", "Cost", "Wallet debit", "No persisted debit", "EUR 0.00", "CNY 2.00", "Unclassified", "Partially settled", "Unknown quantity", "Terminal usage not observed", "1024×1024", "Image specification · high"]) {
      assert.ok(recordText.includes(expected), `record detail should preserve ${expected}: ${recordText}`);
    }
    const valuationCard = await evaluate("document.querySelector('[data-record-valuation]')?.innerText ?? ''");
    assert.ok(valuationCard.includes("USD 0.00"), `valuation USD should render its own known subtotal: ${valuationCard}`);
    const recordRows = await evaluate(`([...document.querySelectorAll('[data-record-usage-cost] tbody tr')].map((row) => [...row.querySelectorAll('td')].map((cell) => cell.innerText.trim())))`);
    assert.equal(recordRows.length, 2, `record detail should list one row per observed usage selector: ${JSON.stringify(recordRows)}`);
    assert.equal(recordRows[0][1].startsWith("EUR 4.00 /"), true, `usage rows must show the Rate Card price: ${JSON.stringify(recordRows)}`);
    assert.equal(recordRows[0][2], "EUR 0.00", `usage rows must show the line amount: ${JSON.stringify(recordRows)}`);
    assert.equal(recordRows[1][1], "/", `unpriced usage rows must stay unpriced: ${JSON.stringify(recordRows)}`);
    assert.equal(recordRows[1][2], "/", `unpriced usage rows must stay unpriced: ${JSON.stringify(recordRows)}`);

    await navigate("record?request_id=r102-browser-request&record_tab=overview", 390, 844, true);
    await waitFor("document.body?.innerText.includes('Payload') && Boolean(document.querySelector('[role=dialog]'))", "mobile record drawer");
    assert.equal(await touchTap(textNode("[role=tab]", "Payload")), true, "mobile drawer tabs must accept touch");
    await navigate("record?request_id=r102-browser-request&record_tab=payload", 390, 844, true);
    const artifactDeadline = Date.now() + 3000;
    while (!state.artifactStarted && Date.now() < artifactDeadline) await delay(25);
    assert.equal(state.artifactStarted, true, "payload tab must start Artifact metadata request");
    assert.equal(
      await evaluate(`(() => { const button = ${textNode("[role=dialog] button", "Close")}; button?.click(); return Boolean(button); })()`),
      true,
      "mobile drawer close must remain reachable",
    );
    await waitFor("!Boolean(document.querySelector('[role=dialog]'))", "mobile drawer close");
    const abortDeadline = Date.now() + 3000;
    while (!state.artifactAborted && Date.now() < abortDeadline) await delay(25);
    assert.equal(state.artifactAborted, true, "drawer close must abort Artifact metadata fetch");

    const mobileEvidence = {};
    for (const [path, label, text] of [
      ["model", "Model", "image-primary"],
      ["logical-model", "Logical Model", "public-image"],
      ["rate-card", "Rate Card", "Image generation USD"],
      ["record", "Record", "public-image"],
    ]) {
      await navigate(path, 390, 844, true);
      await waitFor(`document.body?.innerText.includes(${JSON.stringify(text)})`, `${label} mobile content`);
      const metrics = await assertFits(label);
      mobileEvidence[label] = { documentWidth: metrics.documentWidth, viewportWidth: metrics.viewportWidth };
    }

    const storage = await evaluate(`({
      local: Object.fromEntries(Object.entries(localStorage)),
      session: Object.fromEntries(Object.entries(sessionStorage)),
    })`);
    const serializedStorage = JSON.stringify(storage);
    assert.equal(serializedStorage.includes(rawPayloadCanary), false);
    assert.equal(serializedStorage.includes(secretCanary), false);
    assert.equal(serializedStorage.includes("b64_json"), false);
    const remoteRequests = state.browserRequests.filter((url) => {
      try {
        const parsed = new URL(url);
        return ["http:", "https:"].includes(parsed.protocol) && parsed.hostname !== "127.0.0.1";
      } catch {
        return false;
      }
    });
    assert.deepEqual(remoteRequests, [], `browser must not make remote image or API requests: ${JSON.stringify(remoteRequests)}`);
    assert.deepEqual(state.browserErrors, [], `browser emitted errors: ${JSON.stringify(state.browserErrors)}`);

    console.log(JSON.stringify({
      passed: true,
      model: { capabilities: state.modelUpdates[0].capabilities, default_image_tool_model_id: state.modelUpdates[0].default_image_tool_model_id },
      logical: { target_model_id: state.logicalUpdates[0].target_model_id, capability_policy: state.logicalUpdates[0].capability_policy },
      rateCard: { retry_attempts: state.rateCardListAttempts, spec: "1024x1024/openai:1K/openai:high", currency: "USD" },
      record: { usage: "PARTIAL", currencies: ["EUR", "CNY", "USD"], explicit_zero_preserved: true },
      cancellation: { artifact_started: state.artifactStarted, artifact_aborted: state.artifactAborted },
      mobile: mobileEvidence,
      storage,
      remote_request_count: remoteRequests.length,
    }, null, 2));
  }
} catch (error) {
  const message = error instanceof Error ? error.stack ?? error.message : String(error);
  console.error(message);
  if (chromeStderr) console.error(chromeStderr);
  process.exitCode = 1;
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  await new Promise((resolve) => chrome.once("exit", resolve));
  await new Promise((resolve) => server.close(resolve));
  rmSync(temporaryRoot, { recursive: true, force: true });
}
