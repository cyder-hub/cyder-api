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
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));
const distRoot = join(here, "..", "..", "dist");
const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const tempRoot = mkdtempSync(join(tmpdir(), "cyder-r94-r95-browser-"));
const chromeProfile = join(tempRoot, "chrome-profile");
const packagePath = join(tempRoot, "portable-config.cyderpc");
const screenshotPath = join(tempRoot, "portable-config-mobile-zh.png");

statSync(join(distRoot, "index.html"));
writeFileSync(packagePath, Buffer.from("CYDERPC1-test-package"));

const packageBytes = Buffer.from("CYDERPC1-encrypted-test-package");
const receipt = {
  container_version: 1,
  resource_schema_version: 2,
  exported_at: 1_700_000_000_000,
  applied_at: 1_700_000_001_000,
  modules: {
    providers: 1,
    sources: 1,
    provider_credentials: 1,
    physical_models: 1,
    source_bindings: 1,
    logical_models: 1,
    patch_variants: 1,
    patch_rules: 1,
    rate_cards: 1,
    rate_versions: 1,
    price_bands: 1,
    price_items: 1,
    time_windows: 1,
    model_rate_card_bindings: 1,
    pricing_adjustments: 1,
    api_keys: 3,
  },
  inserted: {
    providers: 1,
    sources: 1,
    provider_credentials: 1,
    physical_models: 1,
    source_bindings: 1,
    logical_models: 1,
    patch_variants: 1,
    patch_rules: 1,
    rate_cards: 1,
    rate_versions: 1,
    price_bands: 1,
    price_items: 1,
    time_windows: 1,
    model_rate_card_bindings: 1,
    pricing_adjustments: 1,
    api_keys: 1,
    skipped_existing: 1,
    skipped_expired: 1,
  },
};

const state = {
  requests: [],
  inspectCalls: 0,
  previewCalls: 0,
  applyCalls: 0,
  applied: false,
  browserErrors: [],
};

function safeModules() {
  return {
    providers: 1,
    sources: 1,
    provider_credentials: 1,
    physical_models: 1,
    source_bindings: 1,
    logical_models: 1,
    patch_variants: 1,
    patch_rules: 1,
    rate_cards: 1,
    rate_versions: 1,
    price_bands: 1,
    price_items: 1,
    time_windows: 1,
    model_rate_card_bindings: 1,
    pricing_adjustments: 1,
    api_keys: 3,
  };
}

function inspectResponse() {
  return {
    structure: "UNTRUSTED_METADATA",
    versions: { container: 1, resource_schema: 2 },
    exported_at: 1_700_000_000_000,
    modules: [
      {
        module: "PROVIDER_CONNECTIVITY",
        schema_version: 1,
        providers: 1,
        sources: 1,
        provider_credentials: 1,
      },
      {
        module: "PHYSICAL_MODEL",
        schema_version: 1,
        physical_models: 1,
        source_bindings: 1,
      },
      { module: "LOGICAL_MODEL", schema_version: 1, logical_models: 1 },
      {
        module: "REQUEST_PATCH",
        schema_version: 1,
        patch_variants: 1,
        patch_rules: 1,
      },
      {
        module: "COST_CONFIGURATION",
        schema_version: 1,
        rate_cards: 1,
        rate_versions: 1,
        price_bands: 1,
        price_items: 1,
        time_windows: 1,
        model_rate_card_bindings: 1,
        pricing_adjustments: 1,
      },
      { module: "DOWNSTREAM_API_KEY", schema_version: 1, api_keys: 3 },
    ],
    file_size: packageBytes.byteLength,
    ciphertext_len: packageBytes.byteLength - 8,
    digest: "a".repeat(64),
    checks: { structure: "VALID", digest: "VALID", compatibility: "UNKNOWN" },
  };
}

function previewResponse() {
  return {
    preview_contract_version: 2,
    state: "READY_TO_APPLY",
    manifest_id: "123e4567-e89b-42d3-a456-426614174000",
    package_digest: "a".repeat(64),
    plan_fingerprint: "b".repeat(64),
    configuration_target_eligibility: "CLEAN",
    modules: safeModules(),
    details: {
      providers: [],
      physical_models: [],
      logical_models: [],
      patch_variants: [],
      rate_cards: [],
      model_rate_card_bindings: [],
      pricing_adjustments: [],
      downstream_api_keys: [],
    },
    key_plan: {
      will_import: 1,
      skipped_existing: 1,
      skipped_expired: 1,
      plaintext_credentials: 1,
      verifier_only_credentials: 0,
    },
    dispositions: [
      {
        field_category: "downstream_api_key.governance",
        disposition: "RESET_WITH_WARNING",
        message: "server-only compatibility message must not be rendered",
      },
      {
        field_category: "database_identity",
        disposition: "MAPPED",
        message: "server-only identity message must not be rendered",
      },
    ],
    reset_warnings: ["server-only reset detail must not be rendered"],
  };
}

function json(res, status, data) {
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
  });
  res.end(JSON.stringify(status < 400 ? { code: 0, data } : data));
}

async function readBody(req) {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  return Buffer.concat(chunks);
}

const mime = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".svg", "image/svg+xml"],
  [".woff2", "font/woff2"],
]);

const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const body = req.method === "GET" || req.method === "HEAD" ? null : await readBody(req);
  if (url.pathname.startsWith("/ai/manager/api/")) {
    state.requests.push({
      method: req.method,
      path: url.pathname,
      contentType: req.headers["content-type"] ?? "",
      bodyLength: body?.byteLength ?? 0,
    });
  }

  if (url.pathname === "/ai/manager/api/auth/bootstrap/status") {
    return json(res, 200, { state: "ready" });
  }
  if (url.pathname === "/ai/manager/api/auth/access") {
    return json(res, 200, {
      access_token: "r94-r95-browser-smoke",
      totp_state: "disabled",
      reauth: null,
    });
  }
  if (url.pathname === "/ai/manager/api/auth/reauth") {
    return json(res, 200, {
      scope: "secret_governance",
      method: "password",
      verified_until: Math.floor(Date.now() / 1000) + 3_600,
    });
  }
  if (url.pathname === "/ai/manager/api/portable-config/status") {
    return json(res, 200, {
      activation_state: state.applied ? "RESTART_REQUIRED" : "NO_IMPORT",
      configuration_target_eligibility: "CLEAN",
      last_import: state.applied ? receipt : null,
    });
  }
  if (url.pathname === "/ai/manager/api/portable-config/inspect") {
    state.inspectCalls += 1;
    if (state.inspectCalls === 1) {
      return json(res, 422, { code: 1544, msg: "resource version 1 is unsupported" });
    }
    return json(res, 200, inspectResponse());
  }
  if (url.pathname === "/ai/manager/api/portable-config/export") {
    res.writeHead(200, {
      "content-type": "application/vnd.cyder.portable-config",
      "content-disposition":
        'attachment; filename="cyder-portable-config-20260904T010203Z.cyderpc"',
      "content-length": String(packageBytes.byteLength),
      "cache-control": "no-store",
      "x-cyder-portable-config-exported-keys": "3",
      "x-cyder-portable-config-skipped-disabled-keys": "1",
      "x-cyder-portable-config-skipped-deleted-keys": "1",
      "x-cyder-portable-config-skipped-expired-keys": "1",
      "x-cyder-portable-config-skipped-invalid-credential-keys": "1",
    });
    return res.end(packageBytes);
  }
  if (url.pathname === "/ai/manager/api/portable-config/import/preview") {
    state.previewCalls += 1;
    if (state.previewCalls === 1) {
      return json(res, 401, { code: 1550, msg: "authentication failed" });
    }
    if (state.previewCalls === 2) {
      return json(res, 409, {
        code: 1554,
        msg: "target is not empty",
        details: {
          provider_connectivity: 1,
          physical_model: 0,
          logical_model: 0,
          request_patch: 0,
          cost_configuration: 0,
        },
      });
    }
    return json(res, 200, previewResponse());
  }
  if (url.pathname === "/ai/manager/api/portable-config/import/apply") {
    state.applyCalls += 1;
    if (state.applyCalls === 1) {
      return json(res, 409, { code: 1556, msg: "target changed" });
    }
    state.applied = true;
    return json(res, 200, {
      outcome: "APPLIED_RESTART_REQUIRED",
      last_import: receipt,
    });
  }
  if (url.pathname.startsWith("/ai/manager/api/")) {
    return json(res, 200, []);
  }

  const assetPrefix = "/ai/manager/ui/";
  if (url.pathname.startsWith(assetPrefix)) {
    const relative = normalize(url.pathname.slice(assetPrefix.length));
    const candidate = join(distRoot, relative);
    try {
      if (statSync(candidate).isFile()) {
        res.writeHead(200, {
          "content-type": mime.get(extname(candidate)) ?? "application/octet-stream",
        });
        return res.end(readFileSync(candidate));
      }
    } catch {
      // Fall through to the SPA entry for history-mode routes.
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
      if (!message.id) {
        if (message.method === "Runtime.exceptionThrown") {
          state.browserErrors.push({
            type: "page",
            text: message.params?.exceptionDetails?.text ?? "uncaught browser exception",
          });
        }
        if (message.method === "Runtime.consoleAPICalled" && message.params?.type === "error") {
          state.browserErrors.push({
            type: "console",
            text: (message.params.args ?? [])
              .map((argument) => argument.value ?? argument.description ?? "")
              .join(" "),
          });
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
    `/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/ai/manager/ui/portable-config`)}`,
    { method: "PUT" },
  );
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await cdp.send("Page.enable");
  await cdp.send("Runtime.enable");
  await cdp.send("DOM.enable");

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
    throw new Error(`timed out waiting for ${label}\nBODY:\n${await evaluate("document.body?.innerText ?? ''")}`);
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

  async function setInput(selector, value) {
    const updated = await evaluate(`(() => {
      const element = document.querySelector(${JSON.stringify(selector)});
      if (!element) return false;
      element.focus();
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(element, ${JSON.stringify(value)});
      element.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: ${JSON.stringify(value)} }));
      element.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    assert.equal(updated, true, `${selector} should accept input`);
  }

  async function setVisibleDialogPassword(value) {
    const updated = await evaluate(`(() => {
      const visible = (element) => {
        const rect = element.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      };
      const dialog = [...document.querySelectorAll('[role=dialog]')]
        .find((candidate) => visible(candidate) && candidate.textContent.includes('Verify sensitive access'));
      const element = [...(dialog?.querySelectorAll('input[type=password]') ?? [])].find(visible);
      if (!element) return false;
      element.focus();
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(element, ${JSON.stringify(value)});
      element.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: ${JSON.stringify(value)} }));
      element.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    assert.equal(updated, true, "global Manager re-auth dialog should accept password");
  }

  async function clickButton(text, scopeText = null) {
    const clicked = await evaluate(`(() => {
      const visible = (element) => {
        const rect = element.getBoundingClientRect();
        const style = getComputedStyle(element);
        return rect.width > 0 && rect.height > 0 && style.visibility !== 'hidden' && style.display !== 'none';
      };
      const scopes = ${JSON.stringify(scopeText)}
        ? [...document.querySelectorAll('section, article, [role=dialog]')]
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

  async function setFile(selector, path) {
    const documentNode = await cdp.send("DOM.getDocument", { depth: -1 });
    const queried = await cdp.send("DOM.querySelector", {
      nodeId: documentNode.root.nodeId,
      selector,
    });
    assert.ok(queried.nodeId, `${selector} should exist`);
    await cdp.send("DOM.setFileInputFiles", {
      nodeId: queried.nodeId,
      files: [path],
    });
  }

  async function clickCheckbox(id) {
    const clicked = await evaluate(`(() => {
      const checkbox = document.querySelector(${JSON.stringify(`#${id}`)});
      if (!checkbox || checkbox.getAttribute('role') !== 'checkbox' || checkbox.getAttribute('aria-disabled') === 'true') return false;
      checkbox.click();
      return true;
    })()`);
    assert.equal(clicked, true, "Apply confirmation checkbox should be reachable");
  }

  async function assertNoHorizontalOverflow(label) {
    const geometry = await evaluate(`(() => ({
      innerWidth,
      documentWidth: document.documentElement.scrollWidth,
      bodyWidth: document.body.scrollWidth,
      offenders: [...document.querySelectorAll('body *')]
        .map((element) => ({
          tag: element.tagName,
          className: typeof element.className === 'string' ? element.className.slice(0, 120) : '',
          left: Math.round(element.getBoundingClientRect().left),
          right: Math.round(element.getBoundingClientRect().right),
          width: Math.round(element.getBoundingClientRect().width),
        }))
        .filter((item) => item.right > innerWidth + 1 || item.left < -1)
        .slice(0, 8),
    }))()`);
    assert.ok(
      geometry.documentWidth <= geometry.innerWidth + 1 && geometry.bodyWidth <= geometry.innerWidth + 1,
      `${label} should not overflow horizontally: ${JSON.stringify(geometry)}`,
    );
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

  await setViewport(1440, 900, false);
  await navigate("/settings#portable-config", "No import recorded");
  await waitFor("document.body?.innerText.includes('No import recorded')", "initial no-import status");
  assert.match(await evaluate("document.body.innerText"), /not a backup/i);
  await assertNoHorizontalOverflow("desktop Portable Config");

  const exportPassphrase = "correct horse battery staple";
  await clickButton("Export");
  await setInput("#portable-config-export-passphrase", exportPassphrase);
  await setInput("#portable-config-export-confirm", exportPassphrase);
  await clickButton("Create encrypted package");
  await waitFor("[...document.querySelectorAll('[role=dialog]')].some((dialog) => dialog.textContent.includes('Verify sensitive access'))", "global ManagerReauthDialog");
  await clickButton("Cancel", "Verify sensitive access");
  await waitFor(`![...document.querySelectorAll('[role=dialog]')].some((dialog) => dialog.textContent.includes('Verify sensitive access'))`, "cancelled global ManagerReauthDialog");
  assert.match(
    await evaluate("document.activeElement?.id ?? ''"),
    /^portable-config-export-(passphrase|confirm)$/,
    "focus should return to the underlying export operation after re-auth cancellation",
  );
  await setInput("#portable-config-export-passphrase", exportPassphrase);
  await setInput("#portable-config-export-confirm", exportPassphrase);
  await clickButton("Create encrypted package");
  await waitFor("[...document.querySelectorAll('[role=dialog]')].some((dialog) => dialog.textContent.includes('Verify sensitive access'))", "reopened global ManagerReauthDialog");
  await setVisibleDialogPassword("manager-password-for-smoke");
  await clickButton("Verify and continue", "Verify sensitive access");
  await waitFor("document.body?.innerText.includes('Package created and downloaded.')", "package export success");
  const exportBody = await evaluate("document.body.innerText");
  assert.match(exportBody, /Exported keys: 3/);
  assert.match(exportBody, /Disabled keys skipped: 1/);
  assert.equal(state.requests.filter((request) => request.path.endsWith("/export")).length, 1);

  await setFile("#portable-config-file", packagePath);
  await clickButton("Inspect metadata");
  await waitFor("document.body?.innerText.includes('Only Container V1 / Resource V2 packages can be imported.')", "Resource V1 unsupported error");
  await clickButton("Inspect metadata");
  await waitFor("document.body?.innerText.includes('Container V1 / Resource V2')", "outer-only Inspect result");
  await setInput("#portable-config-import-passphrase", exportPassphrase);
  await setInput("#portable-config-import-confirm", exportPassphrase);
  const inspectedBody = await evaluate("document.body.innerText");
  assert.match(inspectedBody, /Provider connectivity/);
  assert.doesNotMatch(inspectedBody, /123e4567-e89b-42d3-a456-426614174000|a{64}|server-secret|https:\/\//);

  await clickButton("Load server Preview");
  await waitFor("document.body?.innerText.includes('The package passphrase or authentication data is invalid.')", "wrong passphrase error");
  await clickButton("Load server Preview");
  await waitFor("document.body?.innerText.includes('The target configuration domain is not empty.')", "configuration target nonempty error");
  const nonEmptyBody = await evaluate("document.body.innerText");
  assert.match(nonEmptyBody, /Provider connectivity/);

  await clickButton("Load server Preview");
  await waitFor("document.body?.innerText.includes('READY_TO_APPLY')", "safe Preview");
  const previewBody = await evaluate("document.body.innerText");
  assert.match(previewBody, /Will import/);
  assert.match(previewBody, /Existing verifier skipped/);
  assert.match(previewBody, /Expired at Preview time/);
  assert.match(previewBody, /ALLOW/);
  assert.match(previewBody, /METERED/);
  assert.match(previewBody, /verifier-only/i);
  assert.doesNotMatch(previewBody, /server-only compatibility message|server-only identity message|server-only reset detail/);
  assert.doesNotMatch(previewBody, /123e4567-e89b-42d3-a456-426614174000|a{64}|https:\/\//);
  assert.equal(await evaluate(`(() => {
    const button = [...document.querySelectorAll('button')].find((candidate) => candidate.textContent.includes('Apply after restart review'));
    return Boolean(button?.disabled);
  })()`), true, "Apply must remain disabled until the current Preview is explicitly confirmed");

  await clickCheckbox("portable-config-apply-confirmation");
  await clickButton("Apply after restart review");
  await waitFor("document.body?.innerText.includes('The target changed after Preview.')", "stale Preview rejection");
  assert.equal((await evaluate("document.body.innerText")).includes("READY_TO_APPLY"), false);

  await clickButton("Load server Preview");
  await waitFor("document.body?.innerText.includes('READY_TO_APPLY')", "fresh Preview after stale rejection");
  await clickCheckbox("portable-config-apply-confirmation");
  await clickButton("Apply after restart review");
  await waitFor("document.body?.innerText.includes('Restart required before activation')", "restart-required blocking state");
  await waitFor("!document.querySelector('[data-testid=portable-import-dialog]')", "closed import dialog after Apply");
  const restartBody = await evaluate("document.body.innerText");
  assert.match(restartBody, /No automatic restart is available/);
  assert.match(restartBody, /Inserted API Keys: 1/);
  assert.match(restartBody, /Existing keys skipped: 1/);
  assert.match(restartBody, /Expired keys skipped: 1/);
  assert.equal(restartBody.includes("Inspect metadata"), false);

  await navigate("/route-leave-check", "Page Not Found");
  await navigate("/settings#portable-config", "Restart required before activation");
  await setViewport(375, 812, true);
  await assertNoHorizontalOverflow("mobile Portable Config");
  await screenshot(screenshotPath);
  await evaluate("localStorage.setItem('lang', 'zh'); true");
  await cdp.send("Page.reload", { ignoreCache: true });
  await waitFor("document.body?.innerText.includes('生效前需要重启')", "Chinese restart blocking copy");
  const mobileChineseBody = await evaluate("document.body.innerText");
  assert.match(mobileChineseBody, /配置目标为空/);
  assert.match(mobileChineseBody, /不提供自动重启/);
  await assertNoHorizontalOverflow("mobile Chinese Portable Config");

  assert.equal(state.previewCalls, 4);
  assert.equal(state.applyCalls, 2);
  assert.equal(state.requests.filter((request) => request.path.endsWith("/auth/reauth")).length, 1);
  assert.deepEqual(state.browserErrors, [], `browser smoke errors: ${JSON.stringify(state.browserErrors)}`);

  console.log(JSON.stringify({
    result: "passed",
    chrome: await evaluate("navigator.userAgent"),
    viewports: ["1440x900", "375x812"],
    interactions: {
      export: 1,
      inspect: state.inspectCalls,
      preview: state.previewCalls,
      apply: state.applyCalls,
      reauth: 1,
      reauthCancelled: 1,
      unsupportedResourceV1: 1,
      stalePreview: 1,
      restartRequired: true,
      bilingual: true,
    },
  }));
} catch (error) {
  console.error(error);
  if (cdp) {
    try {
      console.error(await cdp.send("Runtime.evaluate", {
        expression: "document.body?.innerText ?? ''",
        returnByValue: true,
      }));
    } catch {
      // Keep the original failure.
    }
  }
  if (chromeStderr) console.error(chromeStderr.slice(-4_000));
  process.exitCode = 1;
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  await Promise.race([
    chromeExit,
    new Promise((resolve) => setTimeout(resolve, 2_000)),
  ]);
  await new Promise((resolve) => server.close(resolve));
  rmSync(tempRoot, { recursive: true, force: true });
}
