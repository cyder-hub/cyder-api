#!/usr/bin/env node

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
const temporaryRoot = mkdtempSync(join(tmpdir(), "cyder-api-key-modal-smoke-"));
const chromeProfile = join(temporaryRoot, "chrome-profile");
const now = 1_788_100_000_000;
const revealedApiKey = "cyder-browser-revealed-secret";

statSync(join(distRoot, "index.html"));

const creditSummary = {
  id: 501,
  currency_code: "CNY",
  status: "OPEN",
  revision: 1,
  balance_revision: 1,
  available_amount_micros: 1000000,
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
  current_version_id: 191,
  credential_id: 291,
  revision: 1,
  can_reveal: true,
  key_prefix: "cyder-ab",
  key_last4: "1234",
  name: "ops-key",
  description: "Browser modal fixture",
  default_action: "ALLOW",
  is_enabled: true,
  expires_at: null,
  rate_limit_rpm: 60,
  max_concurrent_requests: 4,
  quota_daily_requests: null,
  quota_daily_tokens: null,
  quota_monthly_tokens: null,
  credit_account: creditSummary,
  created_at: now,
  updated_at: now,
};

const apiKeyDetail = { ...apiKey, acl_rules: [] };
const runtime = {
  api_key_id: 91,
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

const provider = {
  id: 7,
  provider_key: "openai-main",
  name: "OpenAI Main",
  is_enabled: true,
  source_count: 0,
  enabled_source_count: 0,
  default_source_id: null,
  default_source_profile_type: null,
};

const model = {
  id: 11,
  provider_id: 7,
  provider_key: "openai-main",
  provider_name: "OpenAI Main",
  revision: 1,
  current_version_id: 111,
  public_name: "gpt-4o",
  upstream_model_name: "gpt-4o",
  model_kind: "CHAT",
  billing_mode: "FREE",
  billing_readiness: "FREE",
  source_selection_mode: "INHERIT",
  source_config: {
    source_selection_mode: "INHERIT",
    bindings: [],
    declared_source_count: 0,
    enabled_source_count: 0,
    model_default_source_id: null,
    warnings: [],
  },
  rate_card: null,
  is_enabled: true,
  direct_access_enabled: false,
};

const logicalModel = {
  logical_model: {
    id: 41,
    current_version_id: 141,
    public_name: "stable-chat",
    description: null,
    model_kind: "CHAT",
    target_model_id: 11,
    is_enabled: true,
    revision: 1,
    deleted_at: null,
    created_at: now,
    updated_at: now,
  },
  target: {
    id: 11,
    provider_id: 7,
    public_name: "gpt-4o",
    upstream_model_name: "gpt-4o",
    model_kind: "CHAT",
    provider: {
      id: 7,
      provider_key: "openai-main",
      name: "OpenAI Main",
      is_enabled: true,
    },
    is_enabled: true,
  },
};

const mime = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".svg", "image/svg+xml"],
  [".woff2", "font/woff2"],
]);

function json(res, status, data) {
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
  });
  res.end(JSON.stringify(status < 400 ? { code: 0, data } : data));
}

const server = createServer((req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const path = url.pathname;

  if (path === "/ai/manager/api/auth/bootstrap/status") {
    return json(res, 200, { state: "ready" });
  }
  if (path === "/ai/manager/api/auth/access") {
    return json(res, 200, {
      access_token: "api-key-modal-browser",
      totp_state: "disabled",
      reauth: {
        scope: "secret_governance",
        method: "password",
        verified_until: Math.floor(Date.now() / 1_000) + 3_600,
      },
    });
  }
  if (path === "/ai/manager/api/api_key/list") return json(res, 200, [apiKey]);
  if (path === "/ai/manager/api/api_key/runtime/list") return json(res, 200, [runtime]);
  if (path === "/ai/manager/api/provider/summary/list") return json(res, 200, [provider]);
  if (path === "/ai/manager/api/model/summary/list") return json(res, 200, [model]);
  if (path === "/ai/manager/api/logical_model/list") return json(res, 200, [logicalModel]);
  if (path === "/ai/manager/api/cost-analysis/query") {
    return json(res, 200, {
      top: [{ dimension: "API_KEY", id: 91, snapshot_label: "ops-key", request_count: 1, rated_request_count: 1, known_cost_micros: 12 }],
    });
  }

  if (path === "/ai/manager/api/api_key/91") return json(res, 200, apiKeyDetail);
  if (path === "/ai/manager/api/api_key/91/runtime") return json(res, 200, runtime);
  if (path === "/ai/manager/api/api_key/91/reveal") {
    return json(res, 200, {
      id: apiKey.id,
      credential_id: apiKey.credential_id,
      revision: apiKey.revision,
      name: apiKey.name,
      key_prefix: apiKey.key_prefix,
      key_last4: apiKey.key_last4,
      api_key: revealedApiKey,
      updated_at: apiKey.updated_at,
      can_reveal: true,
    });
  }
  if (path === "/ai/manager/api/credit-accounts/501") {
    return json(res, 200, {
      ...creditSummary,
      api_key_id: 91,
      replenishment_timezone: "Asia/Shanghai",
      replenishment_plan: null,
      created_at: now,
      updated_at: now,
      closed_at: null,
    });
  }
  if (path === "/ai/manager/api/credit-accounts/501/transactions") {
    return json(res, 200, { items: [], next_cursor_created_at: null, next_cursor_id: null });
  }

  if (path.startsWith("/ai/manager/api/")) return json(res, 200, []);

  const prefix = "/ai/manager/ui/";
  if (path.startsWith(prefix) && path !== prefix) {
    const candidate = join(distRoot, normalize(path.slice(prefix.length)));
    try {
      if (statSync(candidate).isFile()) {
        res.writeHead(200, { "content-type": mime.get(extname(candidate)) ?? "application/octet-stream" });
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
  const target = await pollJson(`/json/new?${encodeURIComponent(`http://127.0.0.1:${appPort}/ai/manager/ui/api_key`)}`, { method: "PUT" });
  cdp = new Cdp(target.webSocketDebuggerUrl);
  await cdp.send("Page.enable");
  await cdp.send("Runtime.enable");
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/ai/manager/ui/api_key` });

  async function evaluate(expression) {
    const result = await cdp.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.text ?? "browser evaluation failed");
    return result.result.value;
  }

  async function waitFor(expression, label, timeout = 10_000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (await evaluate(expression)) return;
      await delay(100);
    }
    throw new Error(`timed out waiting for ${label}\nURL: ${await evaluate("location.href")}\nREADY: ${await evaluate("document.readyState")}\nPOPUP: ${await evaluate("JSON.stringify([...document.querySelectorAll('[data-slot=select-content], [data-slot=popover-content], [data-slot=dropdown-menu-content]')].map((node) => ({state: node.getAttribute('data-state'), display: getComputedStyle(node).display})))")}\nLAYERS: ${await evaluate("JSON.stringify([...document.querySelectorAll('[data-dismissable-layer]')].map((node) => ({role: node.getAttribute('role'), modal: node.getAttribute('data-modal-layer'), state: node.getAttribute('data-state'), text: node.textContent.trim().slice(0, 40)})))")}\nACTIVE_INSIDE: ${await evaluate("Boolean(document.querySelector(\"[data-modal-layer='nested'][role='dialog']\")?.contains(document.activeElement))")}\nACTIVE: ${await evaluate("document.activeElement?.outerHTML?.slice(0, 300) ?? ''")}\nHTML: ${await evaluate("document.documentElement?.outerHTML?.slice(0, 2000) ?? ''")}\nBODY:\n${await evaluate("document.body?.innerText ?? ''")}`);
  }

  async function setViewport(width, height, mobile) {
    await cdp.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile });
  }

  async function pressEscape() {
    await cdp.send("Input.dispatchKeyEvent", {
      type: "keyDown",
      key: "Escape",
      code: "Escape",
      windowsVirtualKeyCode: 27,
      nativeVirtualKeyCode: 27,
    });
    await cdp.send("Input.dispatchKeyEvent", {
      type: "keyUp",
      key: "Escape",
      code: "Escape",
      windowsVirtualKeyCode: 27,
      nativeVirtualKeyCode: 27,
    });
  }

  async function openDetail() {
    await waitFor("document.body?.innerText.includes('ops-key')", "API Key row");
    const opened = await evaluate(`(() => {
      const button = [...document.querySelectorAll('button')].find((node) => node.textContent.includes('View'));
      if (!button) return false;
      button.focus();
      button.click();
      return true;
    })()`);
    assert.equal(opened, true, "API Key detail trigger should be reachable");
    await waitFor("document.querySelector(\"[data-modal-layer='base'][role='dialog']\")?.textContent.includes('ops-key')", "API Key detail Drawer");
  }

  async function openEdit() {
    const opened = await evaluate(`(() => {
      const drawer = document.querySelector("[data-modal-layer='base'][role='dialog']");
      const button = [...(drawer?.querySelectorAll('button') ?? [])].find((node) => node.textContent.trim() === 'Edit');
      if (!button) return false;
      button.focus();
      button.click();
      return true;
    })()`);
    assert.equal(opened, true, "API Key edit trigger should be reachable");
    await waitFor("document.querySelector(\"[data-modal-layer='nested'][role='dialog']\")?.textContent.includes('Edit API Key')", "nested API Key edit dialog");
  }

  async function revealAndAssertPlaintext() {
    const opened = await evaluate(`(() => {
      const drawer = document.querySelector("[data-modal-layer='base'][role='dialog']");
      const button = [...(drawer?.querySelectorAll('button') ?? [])]
        .find((node) => node.textContent.trim() === 'More');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    assert.equal(opened, true, "API Key More menu should be reachable");
    await waitFor("Boolean(document.querySelector('[data-slot=dropdown-menu-content][data-state=open]'))", "API Key More menu");
    assert.equal(
      await evaluate(`(() => {
        const menu = document.querySelector('[data-slot=dropdown-menu-content][data-state=open]');
        const item = [...(menu?.querySelectorAll('[role=menuitem]') ?? [])]
          .find((node) => node.textContent.trim() === 'Reveal');
        if (!item) return false;
        item.click();
        return true;
      })()`),
      true,
      "API Key Reveal action should be reachable",
    );
    await waitFor(
      "Boolean([...document.querySelectorAll(\"[data-modal-layer='nested'][role='dialog'] button\")].find((node) => node.textContent.trim() === 'Reveal'))",
      "API Key reveal confirmation",
    );
    assert.equal(
      await evaluate(`(() => {
        const dialog = document.querySelector("[data-modal-layer='nested'][role='dialog']");
        const button = [...(dialog?.querySelectorAll('button') ?? [])]
          .find((node) => node.textContent.trim() === 'Reveal');
        if (!button) return false;
        button.click();
        return true;
      })()`),
      true,
      "API Key reveal confirmation should submit",
    );
    await waitFor(
      `(() => {
        const drawer = document.querySelector("[data-modal-layer='base'][role='dialog']");
        return [...(drawer?.querySelectorAll('input[data-slot=input][readonly]') ?? [])]
          .some((node) => node.value === ${JSON.stringify(revealedApiKey)});
      })()`,
      "visible API Key plaintext",
    );
    const value = await evaluate(`(() => {
      const drawer = document.querySelector("[data-modal-layer='base'][role='dialog']");
      return [...(drawer?.querySelectorAll('input[data-slot=input][readonly]') ?? [])]
        .find((node) => node.value === ${JSON.stringify(revealedApiKey)})?.value ?? null;
    })()`);
    assert.equal(value, revealedApiKey, "API Key reveal should render the returned plaintext");
  }

  async function assertLayeringAndFocus(label) {
    const state = await evaluate(`(() => {
      const drawer = document.querySelector("[data-modal-layer='base'][role='dialog']");
      const nested = document.querySelector("[data-modal-layer='nested'][role='dialog']");
      if (!drawer || !nested) return null;
      const nestedStyle = getComputedStyle(nested);
      const drawerStyle = getComputedStyle(drawer);
      const rect = nested.getBoundingClientRect();
      return {
        drawerZ: Number.parseInt(drawerStyle.zIndex, 10),
        nestedZ: Number.parseInt(nestedStyle.zIndex, 10),
        fits: rect.left >= -1 && rect.right <= innerWidth + 1 && rect.top >= -1 && rect.bottom <= innerHeight + 1,
        focusInside: nested.contains(document.activeElement),
      };
    })()`);
    assert.ok(state, `${label}: both Drawer and nested dialog should be visible`);
    assert.ok(state.nestedZ > state.drawerZ, `${label}: nested dialog must be above Drawer: ${JSON.stringify(state)}`);
    assert.equal(state.fits, true, `${label}: nested dialog must fit viewport: ${JSON.stringify(state)}`);
    assert.equal(state.focusInside, true, `${label}: nested dialog must own focus: ${JSON.stringify(state)}`);
  }

  async function assertCloseRestoresEditFocus(label) {
    await pressEscape();
    await waitFor("!document.querySelector(\"[data-modal-layer='nested'][role='dialog']\")", `${label} nested dialog close`, 2_000);
    const focus = await evaluate(`(() => {
      const drawer = document.querySelector("[data-modal-layer='base'][role='dialog']");
      return Boolean(drawer?.contains(document.activeElement) && document.activeElement.textContent.trim() === 'Edit');
    })()`);
    assert.equal(focus, true, `${label}: focus should return to Edit trigger`);
  }

  async function assertSelectLayerAndEscape(label) {
    const triggerPoint = await evaluate(`(() => {
      const dialog = document.querySelector("[data-modal-layer='nested'][role='dialog']");
      const trigger = dialog?.querySelector("button[role='combobox']");
      if (!trigger) return null;
      trigger.focus();
      const rect = trigger.getBoundingClientRect();
      return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    })()`);
    assert.ok(triggerPoint, `${label}: nested Select trigger should be reachable`);
    await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...triggerPoint, button: "left", clickCount: 1 });
    await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...triggerPoint, button: "left", clickCount: 1 });
    await waitFor("document.querySelector(\"[data-slot='select-content'][data-state='open']\")", `${label} nested Select`);
    const state = await evaluate(`(() => {
      const dialog = document.querySelector("[data-modal-layer='nested'][role='dialog']");
      const popup = document.querySelector("[data-slot='select-content'][data-state='open']");
      if (!dialog || !popup) return null;
      return {
        dialogZ: Number.parseInt(getComputedStyle(dialog).zIndex, 10),
        popupZ: Number.parseInt(getComputedStyle(popup).zIndex, 10),
        fits: (() => { const rect = popup.getBoundingClientRect(); return rect.left >= -1 && rect.right <= innerWidth + 1; })(),
      };
    })()`);
    assert.ok(state, `${label}: Select popup should be visible`);
    assert.ok(state.popupZ > state.dialogZ, `${label}: Select popup must be above its dialog: ${JSON.stringify(state)}`);
    assert.equal(state.fits, true, `${label}: Select popup should fit viewport: ${JSON.stringify(state)}`);
    await pressEscape();
    await waitFor("!document.querySelector(\"[data-slot='select-content'][data-state='open']\") && Boolean(document.querySelector(\"[data-modal-layer='nested'][role='dialog']\"))", `${label} Select Escape`);
    await evaluate("document.querySelector(\"[data-modal-layer='nested'][role='dialog'] input\")?.focus()");
  }

  await setViewport(1440, 900, false);
  await openDetail();
  await revealAndAssertPlaintext();
  await openEdit();
  await assertLayeringAndFocus("desktop");
  await assertSelectLayerAndEscape("desktop");
  await assertCloseRestoresEditFocus("desktop");

  await pressEscape();
  await waitFor("!document.querySelector(\"[data-modal-layer='base'][role='dialog']\")", "desktop Drawer close");
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${appPort}/ai/manager/ui/api_key` });
  await setViewport(390, 844, true);
  await openDetail();
  await openEdit();
  await assertLayeringAndFocus("mobile");
  await assertSelectLayerAndEscape("mobile");
  await assertCloseRestoresEditFocus("mobile");

  console.log(JSON.stringify({
    passed: true,
    checks: [
      "desktop nested API Key edit dialog is above the detail Drawer",
      "API Key reveal renders the returned plaintext in the detail Drawer",
      "desktop nested dialog traps focus and returns it to Edit",
      "mobile nested API Key edit dialog fits and restores focus",
    ],
  }, null, 2));
} catch (error) {
  console.error(error);
  if (chromeStderr) console.error(chromeStderr.slice(-4_000));
  process.exitCode = 1;
} finally {
  cdp?.close();
  chrome.kill("SIGTERM");
  await new Promise((resolve) => server.close(resolve));
  rmSync(temporaryRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
}
