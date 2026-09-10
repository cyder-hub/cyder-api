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
const tempRoot = mkdtempSync(join(tmpdir(), "cyder-r53-browser-"));
const chromeProfile = join(tempRoot, "chrome-profile");
const screenshots = {
  desktopRegistry: join(tempRoot, "desktop-registry.png"),
  desktopPatchStale: join(tempRoot, "desktop-patch-stale.png"),
  desktopCommitted: join(tempRoot, "desktop-source-committed.png"),
  mobileImpact: join(tempRoot, "mobile-rename-impact.png"),
  mobileZh: join(tempRoot, "mobile-registry-zh.png"),
};

statSync(join(distRoot, "index.html"));

const now = 1_788_100_000_000;
const longSuffix = `analysis-${"x".repeat(48)}`;

const source = (id, profileType, baseUrl, isDefault) => ({
  id,
  provider_id: 7,
  profile_type: profileType,
  reported_cost_profile: "NONE",
  base_url: baseUrl,
  base_url_is_default: false,
  use_proxy: false,
  chat_completions_enabled: true,
  chat_completions_path_override: null,
  embeddings_enabled: true,
  embeddings_path_override: null,
  is_enabled: true,
  is_default: isDefault,
  deleted_at: null,
  created_at: now,
  updated_at: now,
});

const state = {
  requests: [],
  logicalName: "stable-chat",
  logicalRevision: 3,
  sources: [
    source(21, "OPENAI", "https://api-one.example/v1", true),
    source(22, "OPENAI_COMPATIBLE", "https://api-two.example/v1", false),
  ],
  bindingIds: [21, 22],
  patchSuffix: "old",
  patchApplyMode: "STALE_ONCE",
  sourceDeleteMode: "COMMITTED_ONCE",
  previewSequence: 0,
  lastFingerprints: new Map(),
};

function sourceConfigSummary() {
  const bindings = state.bindingIds
    .filter((id) => state.sources.some((item) => item.id === id))
    .map((id) => {
      const item = state.sources.find((candidate) => candidate.id === id);
      return {
        source_id: id,
        is_default: id === state.bindingIds[0],
        profile_type: item.profile_type,
        is_enabled: item.is_enabled,
      };
    });
  return {
    source_selection_mode: "EXPLICIT",
    bindings,
    declared_source_count: bindings.length,
    enabled_source_count: bindings.filter((binding) => binding.is_enabled).length,
    model_default_source_id: bindings[0]?.source_id ?? null,
    warnings: bindings.length ? [] : ["explicit_empty"],
  };
}

function modelSummary() {
  return {
    id: 11,
    provider_id: 7,
    provider_key: "openai-main",
    provider_name: "OpenAI Main",
    public_name: "gpt-4o",
    upstream_model_name: "gpt-4o-2024-11-20",
    model_kind: "CHAT",
    billing_mode: "FREE",
    billing_readiness: "FREE",
    source_selection_mode: "EXPLICIT",
    source_config: sourceConfigSummary(),
    rate_card: null,
    is_enabled: true,
    is_direct_access_enabled: false,
  };
}

function modelDetail() {
  const summary = modelSummary();
  return {
    model: {
      id: summary.id,
      provider_id: summary.provider_id,
      public_name: summary.public_name,
      upstream_model_name: summary.upstream_model_name,
      model_kind: summary.model_kind,
      billing_mode: summary.billing_mode,
      source_selection_mode: summary.source_selection_mode,
      deleted_at: null,
      is_enabled: summary.is_enabled,
      is_direct_access_enabled: summary.is_direct_access_enabled,
      created_at: now,
      updated_at: now,
    },
    request_patch_variants: [],
    source_config: summary.source_config,
    rate_card: null,
    billing_readiness: "FREE",
  };
}

function providerSummary() {
  return {
    id: 7,
    provider_key: "openai-main",
    name: "OpenAI Main",
    is_enabled: true,
    source_count: state.sources.length,
    enabled_source_count: state.sources.filter((item) => item.is_enabled).length,
    default_source_id: state.sources.find((item) => item.is_default)?.id ?? null,
    default_source_profile_type:
      state.sources.find((item) => item.is_default)?.profile_type ?? null,
  };
}

function providerDetail() {
  return {
    provider: {
      id: 7,
      provider_key: "openai-main",
      name: "OpenAI Main",
      is_enabled: true,
      deleted_at: null,
      created_at: now,
      updated_at: now,
      credential_selection_mode: "RANDOM",
      upstream_sources: state.sources,
    },
    models: [modelDetail()],
    provider_credentials: [],
    request_patch_variants: [],
  };
}

function logicalDetail() {
  return {
    logical_model: {
      id: 41,
      name: state.logicalName,
      description: "Stable public identity",
      model_kind: "CHAT",
      target_model_id: 11,
      is_enabled: true,
      revision: state.logicalRevision,
      deleted_at: null,
      created_at: now,
      updated_at: now,
    },
    target: {
      id: 11,
      provider_id: 7,
      public_name: "gpt-4o",
      upstream_model_name: "gpt-4o-2024-11-20",
      model_kind: "CHAT",
      is_enabled: true,
      provider: {
        id: 7,
        provider_key: "openai-main",
        name: "OpenAI Main",
        is_enabled: true,
      },
    },
  };
}

function publicEntry(baseName, suffix = null, sourceId = null, variantId = null) {
  return {
    public_name: suffix ? `${baseName}-${suffix}` : baseName,
    logical_model_id: 41,
    base_name: baseName,
    suffix,
    provenance:
      sourceId && variantId
        ? [{ source_id: sourceId, variant_id: variantId, kind: "source_suffix" }]
        : [],
  };
}

function entriesFor({
  baseName = state.logicalName,
  bindingIds = state.bindingIds,
  sources = state.sources,
  patchSuffix = state.patchSuffix,
} = {}) {
  const entries = [publicEntry(baseName)];
  if (bindingIds.includes(21) && sources.some((item) => item.id === 21)) {
    entries.push(publicEntry(baseName, patchSuffix, 21, 31));
  }
  if (bindingIds.includes(22) && sources.some((item) => item.id === 22)) {
    entries.push(publicEntry(baseName, longSuffix, 22, 32));
  }
  return entries.sort((left, right) => left.public_name.localeCompare(right.public_name));
}

function family(baseName, entries, declaredSourceIds = state.bindingIds) {
  return {
    logical_model_id: 41,
    base_name: baseName,
    declared_source_ids: declaredSourceIds.filter((id) =>
      state.sources.some((item) => item.id === id),
    ),
    entries,
  };
}

function registryReport() {
  const entries = entriesFor();
  return {
    families: [family(state.logicalName, entries)],
    entries,
    diagnostics: [
      {
        key: {
          kind: "public_name_conflict",
          public_name: `${state.logicalName}-reserved`,
          logical_model_ids: [41, 99],
          suffixes: ["reserved"],
          source_ids: [21, 22],
          variant_ids: [31, 91],
        },
        reason: {
          value_json: "browser-secret-patch-value",
          credential: "browser-secret-provider-key",
        },
      },
    ],
  };
}

function mutationRoot(kind, id) {
  return {
    kind,
    id,
    affected_logical_model_ids: [41],
    affected_source_ids:
      kind === "SOURCE" ? [id] : kind === "PATCH_VARIANT" ? [21] : [21, 22],
    affected_variant_ids: kind === "PATCH_VARIANT" ? [id] : [31, 32],
  };
}

function mutationImpact(operation, root, beforeEntries, afterEntries, beforeBase, afterBase) {
  const beforeNames = new Set(beforeEntries.map((entry) => entry.public_name));
  const afterNames = new Set(afterEntries.map((entry) => entry.public_name));
  return {
    contract_version: 1,
    operation,
    root,
    preconditions: [],
    before_families: [family(beforeBase, beforeEntries)],
    after_families: [family(afterBase, afterEntries)],
    added_entries: afterEntries.filter((entry) => !beforeNames.has(entry.public_name)),
    removed_entries: beforeEntries.filter((entry) => !afterNames.has(entry.public_name)),
    retained_entries: afterEntries.filter((entry) => beforeNames.has(entry.public_name)),
    diagnostics_before: [],
    diagnostics_after: [],
  };
}

function nextFingerprint(scope) {
  const fingerprint = (++state.previewSequence).toString(16).padStart(64, "0");
  state.lastFingerprints.set(scope, fingerprint);
  return fingerprint;
}

function patchAggregate() {
  return {
    variant: {
      id: 31,
      source_id: 21,
      model_id: null,
      suffix: state.patchSuffix,
      enabled: true,
      expose_in_models: true,
      deleted_at: null,
      created_at: now,
      updated_at: now,
    },
    rules: [],
  };
}

function patchList(sourceId, modelId = null) {
  const variants = sourceId === 21 && modelId === null ? [patchAggregate()] : [];
  return {
    source_id: sourceId,
    model_id: modelId,
    variants,
    variant_count: variants.length,
    rule_count: 0,
  };
}

function patchExplain(sourceId, modelId, suffix) {
  return {
    historical_snapshot: false,
    source_id: sourceId,
    model_id: modelId,
    suffix,
    evaluation: {
      source_id: sourceId,
      model_id: modelId,
      suffix,
      layers: [],
      effective_rules: [],
      explain: [],
      conflicts: [],
      has_conflicts: false,
      exposed_in_models: true,
      executable: true,
      failure_reason: null,
    },
  };
}

function sourceImpactReport(sourceId, impact, fingerprint) {
  return {
    action: "DELETE",
    provider_id: 7,
    source_id: sourceId,
    inherit_all_model_count: 0,
    explicit_binding_model_count: 1,
    explicit_default_model_count: 1,
    source_variant_count: sourceId === 21 ? 1 : 0,
    model_variant_count: 0,
    request_patch_rule_count: 0,
    protocols: ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"].map(
      (downstream_protocol) => ({
        downstream_protocol,
        selection_changed_count: 1,
        would_become_unselectable_count: 0,
      }),
    ),
    public_name_impact: impact,
    state_fingerprint: fingerprint,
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

function json(res, status, data) {
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
  });
  res.end(JSON.stringify(status < 400 ? { code: 0, data } : data));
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
    return json(res, 200, { state: "ready" });
  }
  if (url.pathname === "/ai/manager/api/auth/access") {
    return json(res, 200, {
      access_token: "r53-browser-smoke",
      totp_state: "disabled",
      reauth: null,
    });
  }
  if (url.pathname === "/ai/manager/api/provider/summary/list") {
    return json(res, 200, [providerSummary()]);
  }
  if (url.pathname === "/ai/manager/api/provider/detail/list") {
    return json(res, 200, [providerDetail()]);
  }
  if (url.pathname === "/ai/manager/api/model/summary/list") {
    return json(res, 200, [modelSummary()]);
  }
  if (url.pathname === "/ai/manager/api/logical_model/list") {
    return json(res, 200, [logicalDetail()]);
  }
  if (url.pathname === "/ai/manager/api/logical_model/public-name-registry") {
    return json(res, 200, registryReport());
  }
  if (url.pathname === "/ai/manager/api/api_key/list") {
    return json(res, 200, []);
  }
  if (url.pathname === "/ai/manager/api/provider/runtime/snapshot") {
    return json(res, 200, {
      items: [],
      summary: {
        total_provider_count: 1,
        enabled_provider_count: 1,
        total_source_count: state.sources.length,
        enabled_source_count: state.sources.length,
        healthy_count: 0,
        degraded_count: 0,
        no_traffic_count: state.sources.length,
        window: "1h",
        generated_at: now,
        runtime_state_backend: {
          configured: "MEMORY",
          effective: "MEMORY",
          degraded: false,
          error: null,
        },
      },
    });
  }

  const providerDetailMatch = url.pathname.match(
    /^\/ai\/manager\/api\/provider\/(\d+)\/detail$/,
  );
  if (providerDetailMatch && req.method === "GET") {
    return json(res, 200, providerDetail());
  }
  const modelDetailMatch = url.pathname.match(
    /^\/ai\/manager\/api\/model\/(\d+)\/detail$/,
  );
  if (modelDetailMatch && req.method === "GET") {
    return json(res, 200, modelDetail());
  }
  const logicalDetailMatch = url.pathname.match(
    /^\/ai\/manager\/api\/logical_model\/(\d+)$/,
  );
  if (logicalDetailMatch && req.method === "GET") {
    return json(res, 200, logicalDetail());
  }

  const renamePreviewMatch = url.pathname.match(
    /^\/ai\/manager\/api\/logical_model\/(\d+)\/rename\/preview$/,
  );
  if (renamePreviewMatch && req.method === "POST") {
    const before = entriesFor();
    const after = entriesFor({ baseName: body.name });
    return json(res, 200, {
      impact: mutationImpact(
        "LOGICAL_RENAME",
        mutationRoot("LOGICAL_MODEL", 41),
        before,
        after,
        state.logicalName,
        body.name,
      ),
      state_fingerprint: nextFingerprint("rename"),
    });
  }
  const renameApplyMatch = url.pathname.match(
    /^\/ai\/manager\/api\/logical_model\/(\d+)\/rename\/apply$/,
  );
  if (renameApplyMatch && req.method === "POST") {
    assert.equal(body.contract_version, 1);
    assert.equal(body.state_fingerprint, state.lastFingerprints.get("rename"));
    assert.equal(body.expected_revision, state.logicalRevision);
    state.logicalName = body.name;
    state.logicalRevision += 1;
    return json(res, 200, logicalDetail());
  }

  const sourcePatchList = url.pathname.match(
    /^\/ai\/manager\/api\/provider\/(\d+)\/sources\/(\d+)\/request_patch$/,
  );
  if (sourcePatchList && req.method === "GET") {
    return json(res, 200, patchList(Number(sourcePatchList[2])));
  }
  const sourcePatchPreview = url.pathname.match(
    /^\/ai\/manager\/api\/provider\/(\d+)\/sources\/(\d+)\/request_patch\/preview$/,
  );
  if (sourcePatchPreview && req.method === "POST") {
    assert.equal(body.operation, "REPLACE");
    assert.equal(body.variant_id, 31);
    const before = entriesFor();
    const after = entriesFor({ patchSuffix: body.input.suffix });
    return json(res, 200, {
      operation: "REPLACE",
      classification: "DESTRUCTIVE",
      impact: mutationImpact(
        "PATCH_VARIANT_UPDATE",
        mutationRoot("PATCH_VARIANT", 31),
        before,
        after,
        state.logicalName,
        state.logicalName,
      ),
      state_fingerprint: nextFingerprint("patch"),
    });
  }
  const sourcePatchApply = url.pathname.match(
    /^\/ai\/manager\/api\/provider\/(\d+)\/sources\/(\d+)\/request_patch\/apply$/,
  );
  if (sourcePatchApply && req.method === "POST") {
    assert.equal(body.operation, "REPLACE");
    assert.equal(body.variant_id, 31);
    assert.equal(body.contract_version, 1);
    assert.equal(body.state_fingerprint, state.lastFingerprints.get("patch"));
    if (state.patchApplyMode === "STALE_ONCE") {
      state.patchApplyMode = "SUCCESS";
      return json(res, 409, {
        code: 1214,
        symbol: "PUBLIC_NAME_STATE_CONFLICT",
        msg: "public-name inputs changed after preview",
        reason: "STATE_CHANGED",
        root: { type: "PATCH_VARIANT", id: 31 },
      });
    }
    state.patchSuffix = body.input.suffix;
    return json(res, 200, patchAggregate());
  }

  const modelPatchOverview = url.pathname.match(
    /^\/ai\/manager\/api\/model\/(\d+)\/request_patch$/,
  );
  if (modelPatchOverview && req.method === "GET") {
    return json(res, 200, {
      model_id: Number(modelPatchOverview[1]),
      variants: [],
      variant_count: 0,
      rule_count: 0,
    });
  }
  const modelPatchList = url.pathname.match(
    /^\/ai\/manager\/api\/model\/(\d+)\/sources\/(\d+)\/request_patch$/,
  );
  if (modelPatchList && req.method === "GET") {
    return json(
      res,
      200,
      patchList(Number(modelPatchList[2]), Number(modelPatchList[1])),
    );
  }
  const modelPatchExplain = url.pathname.match(
    /^\/ai\/manager\/api\/model\/(\d+)\/sources\/(\d+)\/request_patch\/explain$/,
  );
  if (modelPatchExplain && req.method === "GET") {
    return json(
      res,
      200,
      patchExplain(
        Number(modelPatchExplain[2]),
        Number(modelPatchExplain[1]),
        url.searchParams.get("suffix"),
      ),
    );
  }

  const sourceConfigPreview = url.pathname.match(
    /^\/ai\/manager\/api\/model\/(\d+)\/source-config\/preview$/,
  );
  if (sourceConfigPreview && req.method === "POST") {
    const nextBindings = body.bindings.map((binding) => binding.source_id);
    const before = entriesFor();
    const after = entriesFor({ bindingIds: nextBindings });
    return json(res, 200, {
      source_config: body,
      public_name_impact: mutationImpact(
        "MODEL_SOURCE_CONFIG_REPLACE",
        mutationRoot("MODEL", 11),
        before,
        after,
        state.logicalName,
        state.logicalName,
      ),
      state_fingerprint: nextFingerprint("source-config"),
    });
  }
  const sourceConfigApply = url.pathname.match(
    /^\/ai\/manager\/api\/model\/(\d+)\/source-config\/apply$/,
  );
  if (sourceConfigApply && req.method === "POST") {
    assert.equal(body.contract_version, 1);
    assert.equal(
      body.state_fingerprint,
      state.lastFingerprints.get("source-config"),
    );
    state.bindingIds = body.source_config.bindings.map((binding) => binding.source_id);
    return json(res, 200, sourceConfigSummary());
  }

  const sourceDeletePreview = url.pathname.match(
    /^\/ai\/manager\/api\/provider\/(\d+)\/sources\/(\d+)\/deletion\/preview$/,
  );
  if (sourceDeletePreview && req.method === "POST") {
    const sourceId = Number(sourceDeletePreview[2]);
    if (state.sourceDeleteMode === "PREVIEW_FAILED") {
      return json(res, 500, {
        code: 1500,
        msg: "authoritative Source deletion preview unavailable",
      });
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
    const before = entriesFor();
    const afterSources = state.sources.filter((item) => item.id !== sourceId);
    const after = entriesFor({ sources: afterSources });
    const impact = mutationImpact(
      "SOURCE_DELETE",
      mutationRoot("SOURCE", sourceId),
      before,
      after,
      state.logicalName,
      state.logicalName,
    );
    return json(
      res,
      200,
      sourceImpactReport(sourceId, impact, nextFingerprint("source-delete")),
    );
  }
  const sourceDeleteApply = url.pathname.match(
    /^\/ai\/manager\/api\/provider\/(\d+)\/sources\/(\d+)\/deletion\/apply$/,
  );
  if (sourceDeleteApply && req.method === "POST") {
    const sourceId = Number(sourceDeleteApply[2]);
    assert.equal(body.contract_version, 1);
    assert.equal(
      body.state_fingerprint,
      state.lastFingerprints.get("source-delete"),
    );
    state.sources = state.sources.filter((item) => item.id !== sourceId);
    state.bindingIds = state.bindingIds.filter((id) => id !== sourceId);
    if (state.sourceDeleteMode === "COMMITTED_ONCE") {
      state.sourceDeleteMode = "PREVIEW_FAILED";
      return json(res, 503, {
        code: 1202,
        msg: "database mutation committed, but Models Catalog publish failed",
        committed: true,
        resource: {
          type: "PROVIDER",
          receipt: {
            resource_kind: "SOURCE",
            resource_id: sourceId,
            revision: null,
          },
        },
      });
    }
    return json(res, 200, null);
  }

  if (url.pathname.startsWith("/ai/manager/api/") && req.method === "GET") {
    return json(res, 200, []);
  }
  if (url.pathname.startsWith("/ai/manager/api/")) {
    return json(res, 404, {
      code: 1404,
      msg: `unmocked Manager API ${req.method} ${url.pathname}`,
    });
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
    `/json/new?${encodeURIComponent(
      `http://127.0.0.1:${appPort}/ai/manager/ui/logical-model`,
    )}`,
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

  async function navigate(path, expectedText) {
    await cdp.send("Page.navigate", {
      url: `http://127.0.0.1:${appPort}/ai/manager/ui${path}`,
    });
    await waitFor(
      `document.body?.innerText.includes(${JSON.stringify(expectedText)})`,
      path,
    );
  }

  async function clickButton(text, scopeText = null) {
    const clicked = await evaluate(`(() => {
      const visible = (element) => {
        const rect = element.getBoundingClientRect();
        const style = getComputedStyle(element);
        return rect.width > 0 && rect.height > 0 && style.visibility !== 'hidden' && style.display !== 'none';
      };
      const scopes = ${JSON.stringify(scopeText)}
        ? [...document.querySelectorAll('tr, article, section, [role=dialog]')]
            .filter((node) => visible(node) && node.textContent.includes(${JSON.stringify(scopeText)}))
        : [document];
      const scope = scopes.sort((left, right) => left.textContent.length - right.textContent.length)[0] ?? document;
      const button = [...scope.querySelectorAll('button')].find((candidate) =>
        visible(candidate) && candidate.textContent.trim().includes(${JSON.stringify(text)})
      );
      if (!button || button.disabled) return false;
      button.click();
      return true;
    })()`);
    assert.equal(clicked, true, `button ${text} should be clickable`);
  }

  async function clickAria(label) {
    const clicked = await evaluate(`(() => {
      const element = [...document.querySelectorAll('[aria-label=${JSON.stringify(label)}]')]
        .find((candidate) => {
          const rect = candidate.getBoundingClientRect();
          return rect.width > 0 && rect.height > 0 && !candidate.disabled;
        });
      if (!element) return false;
      element.click();
      return true;
    })()`);
    assert.equal(clicked, true, `${label} should be reachable`);
  }

  async function setInput(selector, value) {
    const updated = await evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element) return false;
      element.focus();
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

  async function replaceVisibleInput(currentValue, value, scopeText) {
    const updated = await evaluate(`(() => {
      const visible = (element) => {
        const rect = element.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };
      const scopes = [...document.querySelectorAll('[role=dialog], section, article')]
        .filter((node) => visible(node) && node.textContent.includes(${JSON.stringify(scopeText)}))
        .sort((left, right) => left.textContent.length - right.textContent.length);
      const element = [...(scopes[0]?.querySelectorAll('input') ?? [])]
        .find((input) => visible(input) && input.value === ${JSON.stringify(currentValue)});
      if (!element) return false;
      element.focus();
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(element, ${JSON.stringify(value)});
      element.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: ${JSON.stringify(value)} }));
      element.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    assert.equal(updated, true, `${scopeText} input should accept ${value}`);
  }

  async function setViewport(width, height, mobile) {
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile,
    });
  }

  async function screenshot(path) {
    const result = await cdp.send("Page.captureScreenshot", {
      format: "png",
      captureBeyondViewport: false,
    });
    writeFileSync(path, Buffer.from(result.data, "base64"));
  }

  const requestCount = (path) =>
    state.requests.filter((request) => request.path === path).length;

  async function waitForRequestCount(path, expected, label, timeout = 8_000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (requestCount(path) >= expected) return;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw new Error(
      `timed out waiting for ${label}: ${path} count ${requestCount(path)} < ${expected}`,
    );
  }

  async function assertNoHorizontalOverflow(label) {
    const geometry = await evaluate(`({
      innerWidth,
      documentWidth: document.documentElement.scrollWidth,
      bodyWidth: document.body.scrollWidth,
    })`);
    assert.ok(
      geometry.documentWidth <= geometry.innerWidth + 1 &&
        geometry.bodyWidth <= geometry.innerWidth + 1,
      `${label} should not overflow horizontally: ${JSON.stringify(geometry)}`,
    );
  }

  async function dialogState(titleText) {
    return evaluate(`(() => {
      const dialog = [...document.querySelectorAll('[role=dialog]')]
        .find((node) => node.textContent.includes(${JSON.stringify(titleText)}));
      if (!dialog) return null;
      const rect = dialog.getBoundingClientRect();
      return {
        left: rect.left,
        right: rect.right,
        top: rect.top,
        bottom: rect.bottom,
        width: rect.width,
        labelled: Boolean(dialog.getAttribute('aria-labelledby')),
        described: Boolean(dialog.getAttribute('aria-describedby')),
        activeInside: dialog.contains(document.activeElement),
        text: dialog.textContent,
      };
    })()`);
  }

  await setViewport(1440, 900, false);
  await navigate("/logical-model", "Public-name Registry report");
  await waitFor(
    `document.body?.innerText.includes(${JSON.stringify(`${state.logicalName}-${longSuffix}`)})`,
    "long derived Registry entry",
  );
  const initialBody = await evaluate("document.body.innerText");
  assert.doesNotMatch(initialBody, /browser-secret-patch-value|browser-secret-provider-key/);
  await assertNoHorizontalOverflow("desktop Registry report");
  await screenshot(screenshots.desktopRegistry);

  await clickAria("Rename");
  await waitFor(
    "document.activeElement?.id === 'logical-model-rename'",
    "rename input focus",
  );
  await setInput("#logical-model-rename", "stable-renamed");
  await cdp.send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Enter",
    code: "Enter",
    windowsVirtualKeyCode: 13,
    nativeVirtualKeyCode: 13,
    text: "\r",
    unmodifiedText: "\r",
  });
  await cdp.send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "Enter",
    code: "Enter",
  });
  await waitFor(
    "document.body?.innerText.includes('Rename Logical Model to stable-renamed?')",
    "rename impact",
  );
  await waitFor(
    "[...document.querySelectorAll('[role=dialog] button')].some((button) => button.textContent.includes('Rename Logical Model') && !button.disabled)",
    "rename preview ready",
  );
  await clickButton("Rename Logical Model", "Rename Logical Model to stable-renamed?");
  await waitFor(
    "document.body?.innerText.includes('Logical Model was renamed to stable-renamed.')",
    "rename success",
  );
  assert.equal(state.logicalName, "stable-renamed");

  await setViewport(375, 812, true);
  await navigate("/logical-model", "Public-name Registry report");
  await assertNoHorizontalOverflow("mobile Registry report");
  await clickButton("Rename", "stable-renamed");
  await waitFor(
    "document.activeElement?.id === 'logical-model-rename'",
    "mobile rename focus",
  );
  await setInput("#logical-model-rename", "mobile-candidate");
  await clickButton("Review rename", "Rename Logical Model");
  await waitFor(
    "document.body?.innerText.includes('Rename Logical Model to mobile-candidate?')",
    "mobile rename impact",
  );
  await waitFor(
    "[...document.querySelectorAll('[role=dialog] button')].some((button) => button.textContent.includes('Rename Logical Model') && !button.disabled)",
    "mobile rename preview ready",
  );
  const mobileImpact = await dialogState(
    "Rename Logical Model to mobile-candidate?",
  );
  assert.ok(mobileImpact, "mobile public-name impact should be measurable");
  assert.ok(
    mobileImpact.left >= -1 && mobileImpact.right <= 376,
    `mobile impact should fit viewport: ${JSON.stringify(mobileImpact)}`,
  );
  assert.equal(mobileImpact.labelled, true);
  assert.equal(mobileImpact.described, true);
  assert.equal(mobileImpact.activeInside, true);
  assert.doesNotMatch(
    mobileImpact.text,
    /browser-secret-patch-value|browser-secret-provider-key/,
  );
  await cdp.send("Input.dispatchKeyEvent", {
    type: "rawKeyDown",
    key: "Tab",
    code: "Tab",
  });
  await cdp.send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "Tab",
    code: "Tab",
  });
  await waitFor(
    `(() => {
      const dialog = [...document.querySelectorAll('[role=dialog]')]
        .find((node) => node.textContent.includes('Rename Logical Model to mobile-candidate?'));
      return Boolean(dialog?.contains(document.activeElement));
    })()`,
    "mobile impact focus trap",
  );
  await assertNoHorizontalOverflow("mobile rename impact");
  await screenshot(screenshots.mobileImpact);
  await clickButton("Cancel", "Rename Logical Model to mobile-candidate?");

  await evaluate("localStorage.setItem('lang', 'zh')");
  await cdp.send("Page.reload", { ignoreCache: true });
  await waitFor(
    "document.body?.innerText.includes('公开名称 Registry 报告') && document.body?.innerText.includes('改名')",
    "Chinese Registry and rename copy",
  );
  await assertNoHorizontalOverflow("mobile Chinese Registry");
  await screenshot(screenshots.mobileZh);
  await evaluate("localStorage.setItem('lang', 'en')");

  await setViewport(1440, 900, false);
  await navigate("/provider/edit/7?tab=sources", "Provider Sources");
  await clickAria("Request Patch");
  await waitFor(
    "document.body?.innerText.includes('REQUEST PATCHES') && document.body?.innerText.includes('old')",
    "Source Patch manager",
  );
  await clickAria("Edit Variant");
  await waitFor(
    "document.body?.innerText.includes('Edit Request Patch Variant')",
    "Patch editor",
  );
  await replaceVisibleInput("old", "new", "Edit Request Patch Variant");
  await clickButton("Preview", "Edit Request Patch Variant");
  await waitFor(
    "document.body?.innerText.includes('Names removed') && document.body?.innerText.includes('stable-renamed-old') && document.body?.innerText.includes('stable-renamed-new')",
    "destructive Patch classification",
  );
  await clickButton("Save Changes", "Edit Request Patch Variant");
  await waitFor(
    "document.body?.innerText.includes('Apply Request Patch identity change?')",
    "Patch impact confirmation",
  );
  await waitFor(
    "[...document.querySelectorAll('[role=dialog] button')].some((button) => button.textContent.includes('Apply Variant change') && !button.disabled)",
    "Patch impact ready",
  );
  const patchApplyPath =
    "/ai/manager/api/provider/7/sources/21/request_patch/apply";
  const patchApplyBefore = requestCount(patchApplyPath);
  await clickButton("Apply Variant change", "Apply Request Patch identity change?");
  await waitFor(
    "document.body?.innerText.includes('The public-name preview is stale')",
    "1214 stale Patch state",
  );
  assert.equal(requestCount(patchApplyPath), patchApplyBefore + 1);
  await screenshot(screenshots.desktopPatchStale);
  await clickButton("Load fresh preview", "The public-name preview is stale");
  await waitFor(
    "[...document.querySelectorAll('[role=dialog] button')].some((button) => button.textContent.includes('Apply Variant change') && !button.disabled)",
    "fresh Patch preview",
  );
  await clickButton("Apply Variant change", "Apply Request Patch identity change?");
  await waitForRequestCount(
    patchApplyPath,
    patchApplyBefore + 2,
    "successful Patch apply",
  );
  await waitFor(
    "document.body?.innerText.includes('Request Patch Variant updated.')",
    "Patch updated feedback",
  );
  assert.equal(state.patchSuffix, "new");

  await navigate("/model/edit/11", "Source Config");
  await waitFor(
    "document.querySelector('[aria-label=\"Select Source 22\"]')",
    "Source Config binding checkbox",
  );
  await clickAria("Select Source 22");
  await clickButton("Save Changes", "Source Config");
  await waitFor(
    "document.body?.innerText.includes('Replace Source Config?')",
    "Source Config impact",
  );
  await waitFor(
    "[...document.querySelectorAll('[role=dialog] button')].some((button) => button.textContent.includes('Replace Source Config') && !button.disabled)",
    "Source Config impact ready",
  );
  await waitFor(
    `document.body?.innerText.includes(${JSON.stringify(`${state.logicalName}-${longSuffix}`)})`,
    "Source Config removed derived name",
  );
  await clickButton("Replace Source Config", "Replace Source Config?");
  await waitFor(
    "document.body?.innerText.includes('Source Config saved successfully.')",
    "Source Config success",
  );
  assert.deepEqual(state.bindingIds, [21]);

  await navigate("/provider/edit/7?tab=sources", "Provider Sources");
  const sourceApplyPath =
    "/ai/manager/api/provider/7/sources/21/deletion/apply";
  const sourceApplyBefore = requestCount(sourceApplyPath);
  await clickAria("Delete Source");
  await waitFor(
    "document.body?.innerText.includes('Delete Source OPENAI · #21?')",
    "Source deletion dialog",
  );
  const deleteDisabledDuringPreview = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')]
      .find((node) => node.textContent.includes('Delete Source OPENAI · #21?'));
    return [...(dialog?.querySelectorAll('button') ?? [])]
      .find((button) => button.textContent.includes('Delete Source'))?.disabled ?? null;
  })()`);
  assert.equal(deleteDisabledDuringPreview, true);
  await waitFor(
    "[...document.querySelectorAll('[role=dialog] button')].some((button) => button.textContent.includes('Delete Source') && !button.disabled)",
    "Source deletion preview ready",
  );
  await clickButton("Delete Source", "Delete Source OPENAI · #21?");
  await waitFor(
    "document.body?.innerText.includes('Database committed; Registry runtime is fail-closed')",
    "Source deletion committed state",
  );
  assert.equal(requestCount(sourceApplyPath), sourceApplyBefore + 1);
  await new Promise((resolve) => setTimeout(resolve, 350));
  assert.equal(
    requestCount(sourceApplyPath),
    sourceApplyBefore + 1,
    "committed Source deletion must not replay",
  );
  await screenshot(screenshots.desktopCommitted);
  await clickButton(
    "Close",
    "Database committed; Registry runtime is fail-closed",
  );
  await waitFor(
    "!document.querySelector('[data-cost-source-id=\"21\"]') && document.querySelector('[data-cost-source-id=\"22\"]')",
    "committed Source deletion refresh",
  );

  const failedSourceApplyPath =
    "/ai/manager/api/provider/7/sources/22/deletion/apply";
  const failedSourceApplyBefore = requestCount(failedSourceApplyPath);
  await clickAria("Delete Source");
  await waitFor(
    "document.body?.innerText.includes('The public-name impact could not be loaded') && document.body?.innerText.includes('authoritative Source deletion preview unavailable')",
    "Source deletion preview failure",
  );
  const failedDeleteState = await evaluate(`(() => {
    const dialog = [...document.querySelectorAll('[role=dialog]')]
      .find((node) => node.textContent.includes('Delete Source OPENAI_COMPATIBLE · #22?'));
    if (!dialog) return null;
    const confirm = [...dialog.querySelectorAll('button')]
      .find((button) => button.textContent.includes('Delete Source'));
    return { confirmDisabled: confirm?.disabled ?? null, text: dialog.textContent };
  })()`);
  assert.ok(failedDeleteState, "failed Source deletion dialog should remain open");
  assert.equal(failedDeleteState.confirmDisabled, true);
  assert.doesNotMatch(failedDeleteState.text, /fallback confirmation/i);
  assert.equal(requestCount(failedSourceApplyPath), failedSourceApplyBefore);
  await clickButton("Cancel", "Delete Source OPENAI_COMPATIBLE · #22?");

  const managerRequests = state.requests.filter((request) =>
    request.path.startsWith("/ai/manager/api/"),
  );
  const unmocked = managerRequests.filter(
    (request) => request.method !== "GET" && /unmocked/.test(request.path),
  );
  assert.equal(unmocked.length, 0);
  const applyRequests = managerRequests.filter((request) =>
    /\/apply$/.test(request.path),
  );
  assert.equal(
    applyRequests.every(
      (request) =>
        request.body.contract_version === 1 &&
        /^[0-9a-f]{64}$/.test(request.body.state_fingerprint),
    ),
    true,
    "every R5.3 apply must carry contract version and exact fingerprint",
  );

  console.log(
    JSON.stringify(
      {
        result: "passed",
        chrome: await evaluate("navigator.userAgent"),
        viewports: ["1440x900", "375x812"],
        managerRequestCount: managerRequests.length,
        previewRequestCount: managerRequests.filter((request) =>
          /\/preview$/.test(request.path),
        ).length,
        applyRequestCount: applyRequests.length,
        covered: [
          "DB-backed Registry family/provenance/safe diagnostic",
          "keyboard Logical rename Preview/Apply",
          "mobile impact fit/focus trap and long names",
          "English/Chinese copy",
          "destructive Patch preview, 1214 stale, re-preview, apply",
          "destructive Source Config fingerprint apply",
          "Source deletion committed 1202 refresh without replay",
          "Source deletion preview failure without fallback",
        ],
        screenshotsCapturedAndRemoved: Object.keys(screenshots).length,
      },
      null,
      2,
    ),
  );
} catch (error) {
  console.error(error);
  if (chromeStderr) console.error(chromeStderr.slice(-4_000));
  process.exitCode = 1;
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  await new Promise((resolve) => server.close(resolve));
  await Promise.race([
    chromeExit,
    new Promise((resolve) => setTimeout(resolve, 2_000)),
  ]);
  rmSync(tempRoot, {
    recursive: true,
    force: true,
    maxRetries: 5,
    retryDelay: 100,
  });
}
