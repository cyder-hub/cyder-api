#!/usr/bin/env node

// Frozen R9.7 historical reproducer. It consumes the R9.7 harness environment
// and its then-current Manager routes; it is not a current User-login smoke.

import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHmac } from "node:crypto";
import { request as httpsRequest } from "node:https";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";

function parseArgs(argv) {
  let environment = "";
  for (let index = 2; index < argv.length; index += 1) {
    if (argv[index] === "--environment" && argv[index + 1]) {
      environment = argv[++index];
      continue;
    }
    throw new Error(`usage: ${basename(argv[1])} --environment <path>`);
  }
  if (!environment) throw new Error("--environment is required");
  return resolve(environment);
}

const environmentPath = parseArgs(process.argv);
const environment = JSON.parse(readFileSync(environmentPath, "utf8"));
assert.equal(environment.schema, "cyder-r97-browser-environment-v1");
assert.equal(environment.layouts.length, 2);
assert.deepEqual(
  new Set(environment.layouts.map((layout) => layout.layout)),
  new Set(["minimal", "full"]),
);

const evidenceRoot = join(dirname(environmentPath), "evidence");
mkdirSync(evidenceRoot, { recursive: true, mode: 0o700 });
chmodSync(evidenceRoot, 0o700);

const chromeBinary = process.env.CHROME_BIN || "/usr/bin/google-chrome";
const temporaryRoot = mkdtempSync(join(tmpdir(), "cyder-r97-browser-"));
chmodSync(temporaryRoot, 0o700);

const results = [];
const delay = (milliseconds) => new Promise((resolveDelay) => setTimeout(resolveDelay, milliseconds));

function base32Decode(value) {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = "";
  for (const character of value.toUpperCase().replaceAll("=", "").replaceAll(/\s/g, "")) {
    const position = alphabet.indexOf(character);
    assert.notEqual(position, -1, "TOTP secret must be valid base32");
    bits += position.toString(2).padStart(5, "0");
  }
  const bytes = [];
  for (let offset = 0; offset + 8 <= bits.length; offset += 8) {
    bytes.push(Number.parseInt(bits.slice(offset, offset + 8), 2));
  }
  return Buffer.from(bytes);
}

function totp(secret, counter = Math.floor(Date.now() / 30_000)) {
  const buffer = Buffer.alloc(8);
  buffer.writeBigUInt64BE(BigInt(counter));
  const digest = createHmac("sha1", base32Decode(secret)).update(buffer).digest();
  const offset = digest[digest.length - 1] & 0x0f;
  const binary =
    ((digest[offset] & 0x7f) << 24) |
    ((digest[offset + 1] & 0xff) << 16) |
    ((digest[offset + 2] & 0xff) << 8) |
    (digest[offset + 3] & 0xff);
  return String(binary % 1_000_000).padStart(6, "0");
}

async function nextTotpCounter(previous) {
  while (Math.floor(Date.now() / 30_000) <= previous) await delay(250);
  return Math.floor(Date.now() / 30_000);
}

async function unusedTcpPort() {
  const { createServer } = await import("node:net");
  const server = createServer();
  await new Promise((resolveListen, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolveListen);
  });
  const port = server.address().port;
  await new Promise((resolveClose) => server.close(resolveClose));
  return port;
}

async function exactOriginStatus(layout) {
  const body = JSON.stringify({ password: layout.manager_password });
  const url = new URL(`${layout.base_url}/ai/manager/api/auth/login/password`);
  const browserHost = url.host;
  url.hostname = "127.0.0.1";
  return new Promise((resolveStatus, rejectStatus) => {
    const request = httpsRequest(
      url,
      {
        method: "POST",
        ca: readFileSync(environment.ca_certificate),
        headers: {
          origin: new URL(environment.cross_origin_url).origin,
          host: browserHost,
          "content-type": "text/plain",
          "content-length": Buffer.byteLength(body),
        },
      },
      (response) => {
        response.resume();
        response.once("end", () => resolveStatus(response.statusCode));
      },
    );
    request.once("error", rejectStatus);
    request.end(body);
  });
}

async function pollJson(url, init) {
  const deadline = Date.now() + 20_000;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(url, init);
      if (response.ok) return response.json();
      lastError = new Error(`HTTP ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await delay(100);
  }
  throw lastError ?? new Error(`timed out polling ${url}`);
}

async function restartBrowserInstance(layout) {
  const manifestPath = join(dirname(environmentPath), "resource-manifest.json");
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  assert.equal(manifest.schema, "cyder-r97-runtime-resources-v1");
  assert.equal(manifest.run_id, environment.run_id);
  assert.equal(resolve(manifest.output_dir), dirname(environmentPath));
  const instance = manifest.compose_instances.find(
    (entry) => entry.layout === layout.layout && entry.role === "browser" && entry.active === true,
  );
  assert.ok(instance, `${layout.layout} browser Compose instance should be active`);
  assert.equal(instance.project, layout.project);
  assert.match(instance.project, /^cyder-r97-runtime-/);
  for (const path of [instance.directory, instance.compose_file, instance.override_file, instance.env_file]) {
    assert.ok(resolve(path).startsWith(`${resolve(manifest.output_dir)}/`) || resolve(path).startsWith(`${resolve(process.cwd())}/`));
  }
  const command = spawnSync(
    "docker",
    [
      "compose", "--project-name", instance.project,
      "--env-file", instance.env_file,
      "-f", instance.compose_file,
      "-f", instance.override_file,
      "restart", "--timeout", "35", "cyder-api",
    ],
    { cwd: instance.directory, encoding: "utf8", timeout: 120_000, maxBuffer: 1024 * 1024 },
  );
  if (command.status !== 0) throw new Error(`${layout.layout} browser target restart failed`);
  const deadline = Date.now() + 90_000;
  while (Date.now() < deadline) {
    const container = spawnSync(
      "docker",
      [
        "compose", "--project-name", instance.project,
        "--env-file", instance.env_file,
        "-f", instance.compose_file,
        "-f", instance.override_file,
        "ps", "-q", "cyder-api",
      ],
      { cwd: instance.directory, encoding: "utf8", timeout: 30_000, maxBuffer: 1024 * 1024 },
    ).stdout?.trim();
    if (container) {
      const inspected = spawnSync(
        "docker",
        ["inspect", container, "--format", "{{json .State.Health.Status}}"],
        { encoding: "utf8", timeout: 30_000, maxBuffer: 1024 * 1024 },
      );
      if (inspected.status === 0 && inspected.stdout.trim() === '"healthy"') return;
    }
    await delay(500);
  }
  throw new Error(`${layout.layout} browser target did not become healthy after restart`);
}

class Cdp {
  constructor(webSocketUrl) {
    this.socket = new WebSocket(webSocketUrl);
    this.sequence = 0;
    this.pending = new Map();
    this.listeners = new Map();
    this.ready = new Promise((resolveReady, rejectReady) => {
      this.socket.onopen = resolveReady;
      this.socket.onerror = rejectReady;
    });
    this.socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) {
        for (const listener of this.listeners.get(message.method) ?? []) listener(message.params ?? {});
        return;
      }
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      if (message.error) pending.reject(new Error(message.error.message));
      else pending.resolve(message.result);
    };
  }

  on(method, listener) {
    const listeners = this.listeners.get(method) ?? [];
    listeners.push(listener);
    this.listeners.set(method, listeners);
  }

  async send(method, params = {}) {
    await this.ready;
    const id = ++this.sequence;
    const response = new Promise((resolveResponse, rejectResponse) => {
      this.pending.set(id, { resolve: resolveResponse, reject: rejectResponse });
    });
    this.socket.send(JSON.stringify({ id, method, params }));
    return response;
  }

  close() {
    this.socket.close();
  }
}

const instrumentation = String.raw`(() => {
  if (globalThis.__r97Security) return;
  const state = { created: 0, revoked: 0, active: new Set(), messages: [] };
  const classify = (channel, value) => {
    let serialized = "";
    try { serialized = JSON.stringify(value); } catch { serialized = "[unserializable]"; }
    state.messages.push({
      channel,
      bytes: serialized.length,
      sensitive: /access_token|bearer\s|(^|[^a-z])token([^a-z]|$)|eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+/i.test(serialized),
    });
  };
  const create = URL.createObjectURL.bind(URL);
  const revoke = URL.revokeObjectURL.bind(URL);
  URL.createObjectURL = (blob) => {
    const url = create(blob);
    state.created += 1;
    state.active.add(url);
    return url;
  };
  URL.revokeObjectURL = (url) => {
    state.revoked += 1;
    state.active.delete(url);
    return revoke(url);
  };
  const post = window.postMessage.bind(window);
  window.postMessage = (message, ...rest) => {
    classify("window", message);
    return post(message, ...rest);
  };
  if (globalThis.BroadcastChannel) {
    const broadcast = BroadcastChannel.prototype.postMessage;
    BroadcastChannel.prototype.postMessage = function(message) {
      classify("broadcast", message);
      return broadcast.call(this, message);
    };
  }
  globalThis.__r97Security = state;
})()`;

async function runLayout(layout) {
  const layoutRoot = join(temporaryRoot, layout.layout);
  const profile = join(layoutRoot, "profile");
  const downloads = join(layoutRoot, "downloads");
  mkdirSync(profile, { recursive: true, mode: 0o700 });
  mkdirSync(downloads, { recursive: true, mode: 0o700 });
  const debugPort = await unusedTcpPort();
  const chrome = spawn(
    chromeBinary,
    [
      "--headless=new",
      "--disable-gpu",
      "--disable-dev-shm-usage",
      "--no-first-run",
      "--no-default-browser-check",
      `--ignore-certificate-errors-spki-list=${environment.certificate_spki_sha256}`,
      "--host-resolver-rules=MAP *.cyder-r97.test 127.0.0.1",
      `--remote-debugging-port=${debugPort}`,
      "--remote-debugging-address=127.0.0.1",
      `--user-data-dir=${profile}`,
      "--lang=en-US",
      "about:blank",
    ],
    { stdio: ["ignore", "ignore", "pipe"] },
  );
  const chromeExit = new Promise((resolveExit) => chrome.once("exit", resolveExit));
  let chromeDiagnostic = "";
  chrome.stderr.on("data", (chunk) => {
    chromeDiagnostic = `${chromeDiagnostic}${chunk}`.slice(-4000);
  });

  const network = [];
  const browserErrors = [];
  let cdp;
  const result = {
    layout: layout.layout,
    viewport_checks: [],
    cors: null,
    session_cookie: null,
    storage: null,
    cross_tab_messages: null,
    portable_import: null,
    artifact_download: null,
    logout: null,
    screenshots: [],
  };

  try {
    await pollJson(`http://127.0.0.1:${debugPort}/json/version`);
    const target = await pollJson(
      `http://127.0.0.1:${debugPort}/json/new?${encodeURIComponent("about:blank")}`,
      { method: "PUT" },
    );
    cdp = new Cdp(target.webSocketDebuggerUrl);
    cdp.on("Runtime.exceptionThrown", (params) => {
      browserErrors.push(params.exceptionDetails?.text ?? "uncaught browser exception");
    });
    cdp.on("Runtime.consoleAPICalled", (params) => {
      if (params.type === "error") browserErrors.push("console error");
    });
    cdp.on("Network.responseReceived", (params) => {
      const url = new URL(params.response.url);
      network.push({ method: params.response.requestHeadersText ? "UNKNOWN" : undefined, path: url.pathname, status: params.response.status });
    });
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("DOM.enable");
    await cdp.send("Network.enable");
    await cdp.send("Page.setDownloadBehavior", { behavior: "allow", downloadPath: downloads });
    await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source: instrumentation });

    async function evaluate(expression) {
      const response = await cdp.send("Runtime.evaluate", {
        expression,
        awaitPromise: true,
        returnByValue: true,
      });
      if (response.exceptionDetails) throw new Error(response.exceptionDetails.text ?? "browser evaluation failed");
      return response.result.value;
    }

    async function waitFor(expression, label, timeout = 20_000) {
      const deadline = Date.now() + timeout;
      while (Date.now() < deadline) {
        try {
          if (await evaluate(expression)) return;
        } catch {
          // Navigation replaces the execution context transiently.
        }
        await delay(100);
      }
      throw new Error(`timed out waiting for ${label}`);
    }

    async function navigate(url, text = null) {
      await cdp.send("Page.navigate", { url });
      await waitFor("document.readyState === 'complete'", `navigation to ${new URL(url).pathname}`);
      if (text) {
        await waitFor(`document.body?.innerText.includes(${JSON.stringify(text)})`, text);
      }
    }

    async function setInput(selector, value) {
      const updated = await evaluate(`(() => {
        const element = document.querySelector(${JSON.stringify(selector)});
        if (!element) return false;
        element.focus();
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(element, ${JSON.stringify(value)});
        element.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: ${JSON.stringify(value)} }));
        element.dispatchEvent(new Event("change", { bubbles: true }));
        return true;
      })()`);
      assert.equal(updated, true, `${selector} should accept input`);
    }

    async function setLabelInput(label, value) {
      const updated = await evaluate(`(() => {
        const visible = (node) => node.getBoundingClientRect().width > 0 && node.getBoundingClientRect().height > 0;
        const label = [...document.querySelectorAll("label")].find((node) => visible(node) && node.textContent.includes(${JSON.stringify(label)}));
        const input = label?.querySelector("input");
        if (!input) return false;
        input.focus();
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, ${JSON.stringify(value)});
        input.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: ${JSON.stringify(value)} }));
        input.dispatchEvent(new Event("change", { bubbles: true }));
        return true;
      })()`);
      assert.equal(updated, true, `${label} input should accept input`);
    }

    async function setFile(selector, path) {
      const documentNode = await cdp.send("DOM.getDocument", { depth: -1 });
      const queried = await cdp.send("DOM.querySelector", { nodeId: documentNode.root.nodeId, selector });
      assert.ok(queried.nodeId, `${selector} should exist`);
      await cdp.send("DOM.setFileInputFiles", { nodeId: queried.nodeId, files: [path] });
    }

    async function clickCheckbox(id) {
      const clicked = await evaluate(`(() => {
        const checkbox = document.querySelector(${JSON.stringify(`#${id}`)});
        if (!checkbox || checkbox.getAttribute("role") !== "checkbox" || checkbox.getAttribute("aria-disabled") === "true") return false;
        checkbox.click();
        return true;
      })()`);
      assert.equal(clicked, true, `${id} should be operable`);
    }

    async function clickText(text, selector = "button", scopeText = null) {
      const clicked = await evaluate(`(() => {
        const visible = (node) => {
          const rect = node.getBoundingClientRect();
          const style = getComputedStyle(node);
          return rect.width > 0 && rect.height > 0 && style.visibility !== "hidden" && style.display !== "none";
        };
        const scopes = ${JSON.stringify(scopeText)}
          ? [...document.querySelectorAll("section, [role=dialog], [role=menu], [role=listbox]")]
              .filter((node) => visible(node) && node.textContent.includes(${JSON.stringify(scopeText)}))
          : [document];
        const scope = scopes.sort((left, right) => left.textContent.length - right.textContent.length)[0] ?? document;
        const node = [...scope.querySelectorAll(${JSON.stringify(selector)})]
          .find((candidate) => visible(candidate) && candidate.textContent.trim().includes(${JSON.stringify(text)}));
        if (!node || node.disabled || node.getAttribute("aria-disabled") === "true") return false;
        node.click();
        return true;
      })()`);
      assert.equal(clicked, true, `${selector} containing ${text} should be clickable`);
    }

    async function pointerClickText(text, selector) {
      const found = await evaluate(`(() => {
        const candidates = [...document.querySelectorAll(${JSON.stringify(selector)})]
          .filter((candidate) => candidate.getBoundingClientRect().width > 0);
        const node = candidates.find((candidate) => candidate.textContent.trim() === ${JSON.stringify(text)}) ??
          candidates.find((candidate) => candidate.textContent.trim().includes(${JSON.stringify(text)}));
        if (!node) return false;
        node.scrollIntoView({ block: "center", inline: "center" });
        return true;
      })()`);
      assert.equal(found, true, `${selector} containing ${text} should exist`);
      await delay(150);
      const point = await evaluate(`(() => {
        const candidates = [...document.querySelectorAll(${JSON.stringify(selector)})]
          .filter((candidate) => candidate.getBoundingClientRect().width > 0);
        const node = candidates.find((candidate) => candidate.textContent.trim() === ${JSON.stringify(text)}) ??
          candidates.find((candidate) => candidate.textContent.trim().includes(${JSON.stringify(text)}));
        if (!node) return null;
        const rect = node.getBoundingClientRect();
        return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
      })()`);
      assert.ok(point, `${selector} containing ${text} should have a pointer target`);
      assert.ok(point.x >= 0 && point.x <= 1440 && point.y >= 0 && point.y <= 900, `${text} pointer target should be in the viewport`);
      await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", x: point.x, y: point.y, button: "left", clickCount: 1 });
      await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: point.x, y: point.y, button: "left", clickCount: 1 });
    }

    async function keyboardActivateText(text, selector) {
      const focused = await evaluate(`(() => {
        const candidates = [...document.querySelectorAll(${JSON.stringify(selector)})]
          .filter((candidate) => candidate.getBoundingClientRect().width > 0);
        const node = candidates.find((candidate) => candidate.textContent.trim() === ${JSON.stringify(text)}) ??
          candidates.find((candidate) => candidate.textContent.trim().includes(${JSON.stringify(text)}));
        if (!node) return false;
        node.scrollIntoView({ block: "center", inline: "center" });
        node.focus();
        return document.activeElement === node;
      })()`);
      assert.equal(focused, true, `${selector} containing ${text} should be keyboard focusable`);
      await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
      await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
    }

    async function viewport(width, height, mobile) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile });
      await delay(150);
    }

    async function assertNoOverflow(label) {
      const geometry = await evaluate(`({
        innerWidth,
        documentWidth: document.documentElement.scrollWidth,
        bodyWidth: document.body.scrollWidth,
      })`);
      assert.ok(geometry.documentWidth <= geometry.innerWidth + 1, `${label} document overflow`);
      assert.ok(geometry.bodyWidth <= geometry.innerWidth + 1, `${label} body overflow`);
      result.viewport_checks.push(label);
    }

    async function screenshot(label) {
      assert.equal(await evaluate("[...document.querySelectorAll('input[type=password]')].some((node) => node.getBoundingClientRect().width > 0)"), false);
      const capture = await cdp.send("Page.captureScreenshot", { format: "png", captureBeyondViewport: false });
      const path = join(evidenceRoot, `${layout.layout}-${label}.png`);
      writeFileSync(path, Buffer.from(capture.data, "base64"), { mode: 0o600 });
      chmodSync(path, 0o600);
      result.screenshots.push(basename(path));
    }

    async function waitForDownload(previousNames, label) {
      const deadline = Date.now() + 20_000;
      while (Date.now() < deadline) {
        const names = readdirSync(downloads).filter((name) => !name.endsWith(".crdownload"));
        const added = names.find((name) => !previousNames.includes(name));
        if (added) return join(downloads, added);
        await delay(100);
      }
      throw new Error(`timed out waiting for ${label} download`);
    }

    await viewport(1440, 900, false);

    // The fixture is a distinct exact Origin. A credentialed Manager request must
    // be rejected by CORS without disabling browser web security.
    await navigate(environment.cross_origin_url);
    const corsProbe = await evaluate(`fetch(${JSON.stringify(`${layout.base_url}/ai/manager/api/auth/login/password`)}, {
      method: "POST",
      credentials: "include",
      // Keep this a CORS-safelisted request so the observed 403 belongs to the
      // exact-Origin policy, rather than to an OPTIONS route that is absent.
      headers: { "content-type": "text/plain" },
      body: JSON.stringify({ password: ${JSON.stringify(layout.manager_password)} }),
    }).then((response) => ({ resolved: true, status: response.status })).catch((error) => ({ resolved: false, name: error.name }))`);
    assert.equal(corsProbe.resolved, false, "cross-Origin credentialed Manager request must be browser-blocked");
    assert.equal(await exactOriginStatus(layout), 403, "exact-Origin rejection should return HTTP 403");
    result.cors = { exact_origin_rejected: true, browser_fetch_blocked: true, status: 403 };

    await navigate(`${layout.manager_ui_url}/login`, "Admin Login");
    await setInput('input[autocomplete="current-password"]', layout.manager_password);
    await clickText("Confirm");
    await waitFor("document.body?.innerText.includes('Authenticator verification')", "TOTP login step");
    const loginCounter = Math.floor(Date.now() / 30_000);
    await setInput('input[name="totp"]', totp(layout.totp_secret, loginCounter));
    await clickText("Verify and sign in");
    let loginSucceeded = false;
    for (let attempt = 0; attempt < 30; attempt += 1) {
      if (await evaluate("document.querySelector('button[aria-label=\"Administrator menu\"]') !== null")) {
        loginSucceeded = true;
        break;
      }
      await delay(100);
    }
    let acceptedLoginCounter = loginCounter;
    if (!loginSucceeded) {
      assert.match(await evaluate("document.body?.innerText ?? ''"), /already used|too old/i);
      acceptedLoginCounter = await nextTotpCounter(loginCounter);
      await setInput('input[name="totp"]', totp(layout.totp_secret, acceptedLoginCounter));
      await clickText("Verify and sign in");
    }
    await waitFor("document.querySelector('button[aria-label=\"Administrator menu\"]') !== null", "authenticated console");

    const managerHostname = new URL(layout.base_url).hostname;
    const cookies = (await cdp.send("Network.getAllCookies")).cookies.filter(
      (cookie) => cookie.domain.replace(/^\./, "") === managerHostname && cookie.path.startsWith("/ai/manager"),
    );
    assert.ok(cookies.length >= 1, "Manager session cookie should exist");
    assert.ok(cookies.every((cookie) => cookie.secure && cookie.httpOnly && cookie.sameSite === "Strict"));
    result.session_cookie = { count: cookies.length, secure: true, http_only: true, same_site: "Strict" };

    const storage = await evaluate(`(() => ({
      local: Object.entries(localStorage),
      session: Object.entries(sessionStorage),
      messages: globalThis.__r97Security.messages,
    }))()`);
    const stored = [...storage.local, ...storage.session];
    assert.equal(stored.some(([key]) => /access|token|auth/i.test(key)), false, "auth material must not use Web Storage keys");
    assert.equal(stored.some(([, value]) => /eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+/.test(value)), false, "JWT must not use Web Storage values");
    assert.equal(storage.messages.some((message) => message.sensitive), false, "cross-tab messages must not contain tokens");
    result.storage = { local_keys: storage.local.map(([key]) => key).sort(), session_keys: storage.session.map(([key]) => key).sort(), token_material: false };
    result.cross_tab_messages = { observed: storage.messages.length, sensitive: false };

    // Restore the real session through the Secure cookie, then explicitly
    // expire only the client-side ephemeral grant. This exercises the same
    // missing-grant branch without waiting five wall-clock minutes; the
    // reauthentication request and authorization decision remain real.
    await pointerClickText("", 'button[aria-label="Administrator menu"]');
    await waitFor("[...document.querySelectorAll('[role=menuitem]')].some((node) => node.textContent.includes('Settings'))", "Settings menu item");
    await pointerClickText("Settings", '[role="menuitem"]');
    await waitFor("document.body?.innerText.includes('Export and import')", "Settings reached through avatar menu");
    await navigate(`${layout.manager_ui_url}/portable-config`, "Export and import");
    assert.equal(await evaluate("location.pathname.endsWith('/settings') && location.hash === '#portable-config'"), true, "legacy Portable route should redirect to the current Settings anchor");
    await waitFor("document.body?.innerText.includes('Export and import')", "Portable Config settings");
    const clearedReauth = await evaluate(`(() => {
      const app = document.querySelector("#app")?.__vue_app__;
      const provides = app?._context?.provides ?? {};
      const pinia = Reflect.ownKeys(provides).map((key) => provides[key]).find((value) => value?._s instanceof Map);
      const auth = pinia?._s?.get("auth");
      if (!auth?.clearReauth) return false;
      auth.clearReauth();
      return auth.reauth == null;
    })()`);
    assert.equal(clearedReauth, true, "client ephemeral grant should be cleared for missing-grant acceptance");
    assert.match(await evaluate("document.body.innerText"), /Enabled/);
    await assertNoOverflow(`${layout.layout} desktop settings`);
    await screenshot("settings-desktop");

    await setFile("#portable-config-file", layout.legacy_resource_v1_package);
    await waitFor("document.body?.innerText.includes('Import a package')", "legacy package import dialog");
    await clickText("Inspect metadata");
    await waitFor("document.body?.innerText.includes('Only Container V1 / Resource V2 packages can be imported.')", "Resource V1 rejection");
    await clickText("Cancel", "button", "Import a package");
    await waitFor("![...document.querySelectorAll('[role=dialog]')].some((node) => node.textContent.includes('Import a package'))", "legacy import dialog cleanup");

    await setFile("#portable-config-file", layout.portable_package);
    await waitFor("document.body?.innerText.includes('Import a package')", "Resource V2 import dialog");
    await clickText("Inspect metadata");
    await waitFor("document.body?.innerText.includes('Container V1 / Resource V2')", "Resource V2 outer inspection");
    await setInput("#portable-config-import-passphrase", layout.portable_passphrase);
    await setInput("#portable-config-import-confirm", layout.portable_passphrase);
    const reauthBeforePortable = network.filter((entry) => entry.path.endsWith("/auth/reauth")).length;
    await clickText("Load server Preview");
    await waitFor("[...document.querySelectorAll('[role=dialog]')].some((node) => node.textContent.includes('Verify sensitive access'))", "Portable Config reauthentication dialog");
    const reauthCounter = await nextTotpCounter(acceptedLoginCounter);
    await setInput('input[name="totp"]', totp(layout.totp_secret, reauthCounter));
    await clickText("Verify and continue", "button", "Verify sensitive access");
    await waitFor("document.body?.innerText.includes('READY_TO_APPLY')", "server-owned Portable Preview", 30_000);
    const previewText = await evaluate("document.body.innerText");
    assert.match(previewText, /Resources to import/);
    assert.match(previewText, /Governance reset warnings/);
    assert.match(previewText, /Will import/);
    assert.doesNotMatch(previewText, /https:\/\/|Bearer\s|eyJ[A-Za-z0-9_-]+\./);
    await clickCheckbox("portable-config-apply-confirmation");
    await clickText("Apply after restart review");
    await waitFor("document.body?.innerText.includes('Restart required before activation')", "Portable restart-required state", 30_000);
    await waitFor("!document.querySelector('[data-testid=portable-import-dialog]')", "Portable sensitive dialog cleanup");
    await navigate(`${layout.manager_ui_url}/settings#portable-config`, "Restart required before activation");
    assert.ok(network.filter((entry) => entry.path.endsWith("/auth/reauth")).length > reauthBeforePortable);
    result.portable_import = { resource_v1_rejected: true, resource_v2_previewed: true, missing_grant_prompted: true, reauthenticated_with_totp: true, applied_restart_required: true, sensitive_fields_unmounted: true };

    await restartBrowserInstance(layout);
    await cdp.send("Page.reload", { ignoreCache: true });
    await waitFor("document.readyState === 'complete'", "post-restart page reload");
    await waitFor(`(() => {
      const text = document.body?.innerText ?? "";
      return text.includes("Imported configuration active") || text.includes("Admin Login");
    })()`, "post-restart Manager state");
    let restartSession = "mediator-restored";
    if (await evaluate("document.body?.innerText.includes('Admin Login')")) {
      restartSession = "password-totp-login";
      await setInput('input[autocomplete="current-password"]', layout.manager_password);
      await clickText("Confirm");
      await waitFor("document.body?.innerText.includes('Authenticator verification')", "post-restart TOTP login");
      const restartLoginCounter = await nextTotpCounter(reauthCounter);
      await setInput('input[name="totp"]', totp(layout.totp_secret, restartLoginCounter));
      await clickText("Verify and sign in");
      await waitFor("document.querySelector('button[aria-label=\"Administrator menu\"]') !== null", "post-restart authenticated console");
      await navigate(`${layout.manager_ui_url}/settings#portable-config`, "Imported configuration active");
    }
    result.portable_import.activation_state_after_restart = "ACTIVE";
    result.portable_import.session_after_restart = restartSession;
    const clearedArtifactReauth = await evaluate(`(() => {
      const app = document.querySelector("#app")?.__vue_app__;
      const provides = app?._context?.provides ?? {};
      const pinia = Reflect.ownKeys(provides).map((key) => provides[key]).find((value) => value?._s instanceof Map);
      const auth = pinia?._s?.get("auth");
      if (!auth?.clearReauth) return false;
      auth.clearReauth();
      return auth.reauth == null;
    })()`);
    assert.equal(clearedArtifactReauth, true, "Artifact acceptance should start without a client grant");

    const proxyResult = await evaluate(`fetch(${JSON.stringify(`${layout.base_url}/ai/openai/v1/chat/completions`)}, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: ${JSON.stringify(`Bearer ${layout.api_key}`)} },
      body: JSON.stringify({ model: ${JSON.stringify(layout.model)}, messages: [{ role: "user", content: "browser artifact acceptance" }] }),
    }).then(async (response) => ({ status: response.status, requestId: response.headers.get("x-request-id") }))`);
    assert.equal(proxyResult.status, 200, "imported downstream API key and Provider Secret should execute after restart");
    assert.match(proxyResult.requestId ?? "", /^[0-9a-f-]{36}$/);
    const artifactRequestId = proxyResult.requestId;

    // A fresh page again has no in-memory grant. Artifact reads are session-only
    // and must neither display the reauthentication dialog nor call /auth/reauth.
    await navigate(`${layout.manager_ui_url}/record`, "Request Records");
    await clickText("Advanced filters");
    await waitFor("[...document.querySelectorAll('label')].some((node) => node.textContent.includes('Exact request ID'))", "exact request-id filter");
    await setLabelInput("Exact request ID", artifactRequestId);
    await clickText("Apply Filter");
    await waitFor("document.querySelectorAll('tbody tr[tabindex=\"0\"]').length === 1", "one exact record");
    await delay(300);
    const keyboardOpened = await evaluate(`(() => {
      const row = document.querySelector('tbody tr[tabindex="0"]');
      if (!row) return false;
      row.focus();
      row.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
      return true;
    })()`);
    assert.equal(keyboardOpened, true, "desktop exact record should open by keyboard Enter");
    await waitFor("document.body?.innerText.includes('Request details')", "request details drawer");
    await pointerClickText("Payload", '[role="tab"]');
    await delay(1_000);
    const payloadTabState = await evaluate(`(() => ({
      recordTab: new URLSearchParams(location.search).get("record_tab"),
      tabs: [...document.querySelectorAll("[role=tab]")].map((node) => ({
        label: node.textContent.trim(),
        ariaSelected: node.getAttribute("aria-selected"),
        state: node.getAttribute("data-state"),
      })),
    }))()`);
    const activePayloadTab = payloadTabState.recordTab === "payload" && payloadTabState.tabs.some(
      (tab) => tab.label.includes("Payload") && (tab.ariaSelected === "true" || tab.state === "active"),
    );
    if (!activePayloadTab) throw new Error(`Payload tab activation failed: ${JSON.stringify(payloadTabState)}`);
    await waitFor(`(() => {
      const text = document.body?.innerText ?? "";
      return text.includes("Four-stage evidence matrix") || text.includes("Payload metadata is unavailable") || text.includes("Failed to load request details");
    })()`, "Payload metadata outcome");
    const payloadReady = await evaluate("document.body?.innerText.includes('Four-stage evidence matrix')");
    if (!payloadReady) {
      const recentArtifactResponses = network.filter((entry) => entry.path.includes("artifact")).slice(-4);
      throw new Error(`Payload metadata did not load: ${JSON.stringify(recentArtifactResponses)}`);
    }
    const stageLabels = ["Downstream request", "Upstream request", "Upstream response", "Downstream response"];
    await pointerClickText("Downstream request", '[role="combobox"]');
    await waitFor("document.querySelectorAll('[role=option]').length === 4", "four Artifact stages");
    const renderedStages = await evaluate("[...document.querySelectorAll('[role=option]')].map((node) => node.textContent.trim())");
    for (const stage of stageLabels) assert.ok(renderedStages.some((label) => label.includes(stage)), `${stage} should be selectable`);
    await pointerClickText("Upstream request", '[role="option"]');

    const artifactDownloads = readdirSync(downloads);
    const reauthBeforeArtifact = network.filter((entry) => entry.path.endsWith("/auth/reauth")).length;
    const artifactObjectUrlsBefore = await evaluate("__r97Security.created");
    await keyboardActivateText("More", "button");
    await waitFor("[...document.querySelectorAll('[role=menuitem]')].some((node) => node.textContent.includes('Download selected stage'))", "Artifact download menu item");
    await keyboardActivateText("Download selected stage", '[role="menuitem"]');
    const artifactPath = await waitForDownload(artifactDownloads, "Artifact");
    assert.ok(statSync(artifactPath).size > 0, "Artifact download must not be empty");
    await waitFor("__r97Security.active.size === 0", "Artifact Object URL release");
    const artifactObjectUrls = await evaluate("({ created: __r97Security.created, revoked: __r97Security.revoked, active: __r97Security.active.size })");
    assert.ok(artifactObjectUrls.created > artifactObjectUrlsBefore && artifactObjectUrls.revoked >= 1);
    assert.equal(artifactObjectUrls.active, 0);
    assert.equal(network.filter((entry) => entry.path.endsWith("/auth/reauth")).length, reauthBeforeArtifact);
    assert.equal(await evaluate("[...document.querySelectorAll('[role=dialog]')].some((node) => node.textContent.includes('Verify sensitive access'))"), false, "Artifact download must not show Manager reauthentication");
    assert.ok(network.some((entry) => entry.path.includes("/artifacts/") && entry.path.endsWith("/content") && entry.status === 200));
    result.artifact_download = { four_stage_selector: true, keyboard_open: true, session_only: true, reauth_calls_added: 0, status: 200, object_urls_released: true };
    await assertNoOverflow(`${layout.layout} desktop record workbench`);
    await screenshot("record-desktop");

    await viewport(390, 844, true);
    await assertNoOverflow(`${layout.layout} mobile record workbench`);
    assert.equal(await evaluate("[...document.querySelectorAll('button')].some((node) => node.textContent.trim().includes('More') && node.getBoundingClientRect().width > 0)"), true, "mobile Payload More action should remain visible");
    await screenshot("record-mobile");
    await navigate(`${layout.manager_ui_url}/settings#portable-config`, "Settings");
    await waitFor("document.body?.innerText.includes('Export and import')", "mobile settings");
    await assertNoOverflow(`${layout.layout} mobile settings`);
    assert.equal(await evaluate("[...document.querySelectorAll('button')].some((node) => node.textContent.trim() === 'Export' && node.getBoundingClientRect().width > 0)"), true, "mobile Portable Export action should remain visible");
    await screenshot("settings-mobile");

    await viewport(1440, 900, false);
    await navigate(`${layout.manager_ui_url}/`, "AI Gateway Manager");
    await pointerClickText("", 'button[aria-label="Administrator menu"]');
    await waitFor("[...document.querySelectorAll('[role=menuitem]')].some((node) => node.textContent.includes('Log out this session'))", "session logout menu");
    await pointerClickText("Log out this session", '[role="menuitem"]');
    await waitFor("document.body?.innerText.includes('Admin Login')", "logout invalidation");
    await navigate(`${layout.manager_ui_url}/record`, "Admin Login");
    const afterLogoutCookies = (await cdp.send("Network.getAllCookies")).cookies.filter(
      (cookie) => cookie.domain.replace(/^\./, "") === managerHostname && cookie.path.startsWith("/ai/manager"),
    );
    assert.equal(afterLogoutCookies.length, 0, "logout must clear the Manager cookie");
    const logoutMessages = await evaluate("globalThis.__r97Security?.messages ?? []");
    assert.equal(logoutMessages.some((message) => message.sensitive), false);
    result.logout = { server_session_invalidated: true, protected_route_rejected: true, cookie_cleared: true };

    assert.equal(browserErrors.length, 0, `${layout.layout} emitted browser errors`);
    return result;
  } catch (error) {
    const safeMessage = error instanceof Error ? error.message.replaceAll(layout.manager_password, "[redacted]").replaceAll(layout.totp_secret, "[redacted]").replaceAll(layout.portable_passphrase, "[redacted]") : "browser smoke failed";
    throw new Error(`${layout.layout}: ${safeMessage}${chromeDiagnostic.includes("DevTools listening") ? "" : "; Chrome did not expose DevTools"}`);
  } finally {
    cdp?.close();
    chrome.kill("SIGTERM");
    await Promise.race([chromeExit, delay(5_000)]);
    if (chrome.exitCode === null) chrome.kill("SIGKILL");
  }
}

try {
  for (const layout of environment.layouts) {
    process.stdout.write(`r9.7 browser security smoke: ${layout.layout}\n`);
    results.push(await runLayout(layout));
  }
  const report = {
    schema: "cyder.r9.7.browser-report.v1",
    run_id: environment.run_id,
    generated_at: new Date().toISOString(),
    chrome: "system Google Chrome",
    certificate_trust: "exact SPKI pin",
    forbidden_browser_flags_used: false,
    source: environment.source,
    layouts: results,
  };
  const reportPath = join(evidenceRoot, "browser-report.json");
  writeFileSync(reportPath, `${JSON.stringify(report, null, 2)}\n`, { mode: 0o600 });
  chmodSync(reportPath, 0o600);
  process.stdout.write(`r9.7 browser security smoke passed for ${results.length} layouts\n`);
} finally {
  rmSync(temporaryRoot, { recursive: true, force: true });
}
