#!/usr/bin/env node

// Production policy APIs, disposable migrated SQLite, built UI and real Chrome.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import {
  existsSync,
  mkdtempSync,
  mkdirSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { createServer as createHttpServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../../../", import.meta.url)));
const binary = join(root, "target/debug/cyder-api");
const dist = join(root, "front/dist");
assert.ok(
  existsSync(binary),
  "build cyder-api before the console browser smoke",
);
assert.ok(
  existsSync(join(dist, "index.html")),
  "build front before the console browser smoke",
);
const temporary = mkdtempSync(join(tmpdir(), "cyder-sensitive-content-"));
const dataDir = join(temporary, "data");
const configDir = join(dataDir, "config");
const dbDir = join(dataDir, "db");
for (const path of [dataDir, configDir, dbDir])
  mkdirSync(path, { recursive: true, mode: 0o700 });
symlinkSync(dist, join(temporary, "public"));
const dbPath = join(dbDir, "console.sqlite");
const source = spawnSync(
  "cargo",
  [
    "test",
    "--locked",
    "-p",
    "cyder-api",
    "--test",
    "user_login_browser_fixture",
    "write_step17_browser_source",
    "--",
    "--ignored",
    "--exact",
    "--test-threads=1",
  ],
  {
    cwd: root,
    env: { ...process.env, CYDER_USER_LOGIN_BROWSER_SOURCE_PATH: dbPath },
    encoding: "utf8",
    timeout: 120_000,
  },
);
assert.equal(
  source.status,
  0,
  `disposable source generation failed: ${source.stdout?.slice(-300)} ${source.stderr?.slice(-300)}`,
);
// The frozen migration fixture intentionally carries a pre-runtime provider
// recipe. Add a current, valid version for this browser execution without
// altering its retained provider version or request evidence.
const recipe = spawnSync(
  "python3",
  [
    "-c",
    String.raw`import json,sqlite3,sys
c=sqlite3.connect(sys.argv[1]); p=c.execute('SELECT current_version_id FROM provider WHERE id=1').fetchone(); assert p
v=c.execute('SELECT provider_id,version_no,name,credential_selection_mode,channel_type FROM provider_version WHERE id=?',p).fetchone(); assert v
config=json.dumps({'base_url_override':None,'use_proxy':False,'generation_api_policy':{'default_api':'chat_completions','disabled_apis':[]}})
c.execute('INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(?,?,?,?,?,?,?,?,?,?)',(9001,v[0],v[1]+1,v[2],1,v[3],1790000000000,v[4],2,config))
c.execute('UPDATE provider SET current_version_id=9001,revision=revision+1,updated_at=1790000000000 WHERE id=1')
for profile_id,model_id,version_no in c.execute('SELECT p.id,p.model_id,v.version_no FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id').fetchall():
    new_id=90000+profile_id
    c.execute('INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(?,?,?,?,?,?,?)',(new_id,profile_id,model_id,version_no+1,'COST_ONLY',None,1790000000000))
    c.execute('UPDATE model_billing_profile SET current_version_id=?,revision=revision+1,updated_at=1790000000000 WHERE id=?',(new_id,profile_id))
c.commit(); c.close()`,
    dbPath,
  ],
  { encoding: "utf8", timeout: 10_000 },
);
assert.equal(
  recipe.status,
  0,
  `disposable active recipe failed: ${recipe.stderr?.slice(-300)}`,
);
const listener = createServer();
await new Promise((resolve) => listener.listen(0, "127.0.0.1", resolve));
const port = listener.address().port;
await new Promise((resolve) => listener.close(resolve));
const base = `http://127.0.0.1:${port}`;
const adminPassword = "browser migration admin password";
const redisUrl =
  process.argv
    .find((value) => value.startsWith("--redis-url="))
    ?.slice("--redis-url=".length) ?? null;
const redisConfig = redisUrl
  ? `redis:\n  url: ${JSON.stringify(redisUrl)}\ncache:\n  catalog:\n    backend: redis\n    redis:\n      key_prefix: 'console-${randomBytes(8).toString("hex")}:'\n`
  : "";
const configPath = join(configDir, "config.yaml");
writeFileSync(
  configPath,
  `host: 127.0.0.1\nport: ${port}\njwt_secret: '${randomBytes(48).toString("base64")}'\ndb_url: '${dbPath}'\nwallet:\n  default_currency: USD\nmanager_auth:\n  browser_origin: '${base}'\nsecret_encryption:\n  encryption_key: '${randomBytes(32).toString("hex")}'\n${redisConfig}`,
  { mode: 0o600 },
);
const childEnv = {
  ...process.env,
  CYDER_DATA_DIR: dataDir,
  CYDER_CONFIG_PATH: configPath,
  CYDER_MANAGER_AUTH_BROWSER_ORIGIN: base,
};
for (const key of ["CYDER_HOST", "CYDER_PORT", "CYDER_BASE_PATH"])
  delete childEnv[key];
const server = spawn(binary, ["serve"], {
  cwd: temporary,
  env: childEnv,
  stdio: ["ignore", "pipe", "pipe"],
});
let serverLog = "";
for (const stream of [server.stdout, server.stderr])
  stream.on("data", (chunk) => {
    serverLog += chunk.toString();
  });
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function ready() {
  for (let n = 0; n < 600; n += 1) {
    if (server.exitCode !== null)
      throw new Error(`server exited: ${server.exitCode}`);
    try {
      if ((await fetch(`${base}/api/ready`)).status === 200) return;
    } catch {
      /* Starting. */
    }
    await delay(100);
  }
  throw new Error("server did not become ready");
}
async function api(method, path, body, access) {
  const response = await fetch(`${base}${path}`, {
    method,
    headers: {
      Origin: base,
      "Sec-Fetch-Site": "same-origin",
      "X-Cyder-Auth": "1",
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      ...(access ? { Authorization: `Bearer ${access}` } : {}),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const payload = (response.headers.get("content-type") ?? "").includes("json")
    ? await response.json()
    : null;
  return {
    status: response.status,
    data: payload?.data,
    code: payload?.code,
    message: payload?.msg,
  };
}
function expectOk(value, label) {
  assert.equal(
    value.status,
    200,
    `${label}: HTTP ${value.status} code ${value.code} ${value.message ?? ""}`,
  );
  return value.data;
}
class Cdp {
  constructor(url) {
    this.socket = new WebSocket(url);
    this.id = 0;
    this.pending = new Map();
    this.requests = [];
    this.commands = [];
    this.errors = [];
    this.intercept = null;
    this.ready = new Promise((resolve, reject) => {
      this.socket.onopen = resolve;
      this.socket.onerror = reject;
    });
    this.socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) {
        if (message.method === "Network.requestWillBeSent") {
          this.requests.push(message.params.request.url);
          this.commands.push({
            method: message.params.request.method,
            url: message.params.request.url,
          });
        }
        if (message.method === "Fetch.requestPaused")
          this.intercept?.(message.params);
        if (message.method === "Runtime.exceptionThrown")
          this.errors.push(message.params.exceptionDetails.text);
        return;
      }
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      message.error
        ? pending.reject(new Error(message.error.message))
        : pending.resolve(message.result);
    };
  }
  async send(method, params = {}) {
    await this.ready;
    const id = ++this.id;
    const result = new Promise((resolve, reject) =>
      this.pending.set(id, { resolve, reject }),
    );
    this.socket.send(JSON.stringify({ id, method, params }));
    return result;
  }
  async eval(expression) {
    const result = await this.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails)
      throw new Error(
        result.exceptionDetails.exception?.description ??
          result.exceptionDetails.text,
      );
    return result.result.value;
  }
  close() {
    this.socket.close();
  }
}
let chrome, tab, summaryUpstream;
try {
  await ready();
  const admin = expectOk(
    await api("POST", "/api/auth/login/password", {
      username: "admin",
      password: adminPassword,
    }),
    "admin login",
  );
  const group = expectOk(
    await api(
      "POST",
      "/api/admin/user-groups",
      {
        name: "Sensitive content browser",
        description: null,
        default_action: "ALLOW",
        is_enabled: true,
        rules: [],
      },
      admin.access_token,
    ),
    "group",
  );
  const groupDefault = expectOk(
    await api(
      "GET",
      "/api/admin/user-groups/default",
      undefined,
      admin.access_token,
    ),
    "default group",
  );
  expectOk(
    await api(
      "PUT",
      "/api/admin/user-groups/default",
      {
        expected_access_revision: groupDefault.access_revision,
        group_id: group.state.id,
      },
      admin.access_token,
    ),
    "set default",
  );
  async function createUser(username) {
    const approval = expectOk(
      await api(
        "POST",
        "/api/auth/reauth",
        { scope: "user_create", method: "password", password: adminPassword },
        admin.access_token,
      ),
      "approval",
    );
    return expectOk(
      await api(
        "POST",
        "/api/admin/user",
        {
          username,
          nickname: username,
          currency_code: "USD",
          opening_balance_micros: 1_000_000,
          approval_ticket: approval.approval_ticket,
        },
        admin.access_token,
      ),
      "create User",
    );
  }
  const alice = await createUser("sensitivealice"),
    bob = await createUser("sensitivebob");
  const aliceAccess = expectOk(
    await api("POST", "/api/auth/login/password", {
      username: "sensitivealice",
      password: alice.password,
    }),
    "Alice API login",
  ).access_token;
  const BASE = "/api/me/sensitive-content";
  const readPolicy = () =>
    api("GET", BASE, undefined, aliceAccess).then((r) =>
      expectOk(r, "read policy"),
    );
  const stored = await readPolicy();
  assert.equal(stored.revision, 0);
  assert.equal(stored.catalog.length, 7);
  assert.equal(
    stored.policy.presets.every((r) => !r.enabled && r.action === "REPLACE"),
    true,
  );
  assert.ok(stored.providers.length > 0, "visible Provider projection is real");
  const recordsBefore = expectOk(
    await api("GET", "/api/me/request-records", undefined, aliceAccess),
    "records before previews",
  ).total;
  const debug = createServer();
  await new Promise((resolve) => debug.listen(0, "127.0.0.1", resolve));
  const debugPort = debug.address().port;
  await new Promise((resolve) => debug.close(resolve));
  chrome = spawn(
    process.env.CHROME_BIN || "/usr/bin/google-chrome",
    [
      "--headless=new",
      "--disable-gpu",
      "--disable-dev-shm-usage",
      "--no-first-run",
      "--no-default-browser-check",
      `--remote-debugging-port=${debugPort}`,
      `--user-data-dir=${join(temporary, "chrome")}`,
      "--lang=en-US",
      "about:blank",
    ],
    { stdio: ["ignore", "ignore", "pipe"] },
  );
  async function debugJson(path, init) {
    for (let n = 0; n < 100; n++) {
      try {
        const r = await fetch(`http://127.0.0.1:${debugPort}${path}`, init);
        if (r.ok) return r.json();
      } catch {
        /* Starting. */
      }
      await delay(100);
    }
    throw new Error("Chrome did not start");
  }
  await debugJson("/json/version");
  tab = new Cdp(
    (
      await debugJson(`/json/new?${encodeURIComponent("about:blank")}`, {
        method: "PUT",
      })
    ).webSocketDebuggerUrl,
  );
  await tab.send("Page.enable");
  await tab.send("Runtime.enable");
  await tab.send("Network.enable");
  const waitFor = async (expression, label) => {
    for (let n = 0; n < 160; n++) {
      try {
        if (await tab.eval(expression)) return;
      } catch {
        /* Navigation. */
      }
      await delay(100);
    }
    throw new Error(
      `timeout: ${label}; exceptions=${JSON.stringify(tab.errors)}`,
    );
  };
  async function clickAt(selector, text) {
    await waitFor(
      `Boolean([...document.querySelectorAll(${JSON.stringify(selector)})].find((node) => { const rect = node.getBoundingClientRect(); return rect.width > 0 && rect.height > 0 && (${text === undefined ? "true" : `node.textContent.trim() === ${JSON.stringify(text)}`}); }))`,
      `visible control ${text ?? selector}`,
    );
    await delay(200); // Allow the existing overlay transition to settle.
    const point = await tab.eval(
      `(() => { const node = [...document.querySelectorAll(${JSON.stringify(selector)})].find((node) => { const rect = node.getBoundingClientRect(); return rect.width > 0 && rect.height > 0 && (${text === undefined ? "true" : `node.textContent.trim() === ${JSON.stringify(text)}`}); }); if (!node) return null; node.scrollIntoView({ block: 'center', behavior: 'instant' }); const rect = node.getBoundingClientRect(); const x = rect.left + rect.width / 2, y = rect.top + rect.height / 2; const hit = document.elementFromPoint(x,y); return { x, y, reachable: hit === node || node.contains(hit) }; })()`,
    );
    assert.ok(point, `click ${text ?? selector}`);
    assert.equal(
      point.reachable,
      true,
      `control reachable ${text ?? selector}`,
    );
    delete point.reachable;
    await tab.send("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      ...point,
    });
    await tab.send("Input.dispatchMouseEvent", {
      type: "mousePressed",
      button: "left",
      clickCount: 1,
      ...point,
    });
    await tab.send("Input.dispatchMouseEvent", {
      type: "mouseReleased",
      button: "left",
      clickCount: 1,
      ...point,
    });
  }
  const click = (selector) => clickAt(selector);
  const clickText = (selector, text) => clickAt(selector, text);
  async function fill(selector, value) {
    assert.equal(
      await tab.eval(
        `(() => { const node = document.querySelector(${JSON.stringify(selector)}); if (!node) return false; const prototype = node instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(prototype, 'value').set.call(node, ${JSON.stringify(value)}); node.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`,
      ),
      true,
      `fill ${selector}`,
    );
  }
  async function select(selector, label) {
    await click(selector);
    await waitFor(
      "Boolean(document.querySelector('[role=option]'))",
      "select options",
    );
    await clickText("[role=option]", label);
  }
  async function navigate(path) {
    await tab.send("Page.navigate", { url: `${base}${path}` });
  }
  async function login(username, password) {
    await waitFor(
      "Boolean(document.querySelector('input[autocomplete=username]'))",
      "login form",
    );
    await fill("input[autocomplete=username]", username);
    await fill("input[autocomplete=current-password]", password);
    await tab.eval(
      "document.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))",
    );
    await waitFor("location.pathname === '/app/account'", "account home");
  }
  async function saved(revision) {
    await waitFor(
      `document.querySelector('[data-policy-revision]')?.textContent.includes('Saved revision ${revision}')`,
      "saved revision",
    );
  }
  async function openPreview(text) {
    await click("[data-open-preview]");
    await waitFor(
      "Boolean(document.querySelector('#sensitive-preview-text'))",
      "preview sheet",
    );
    await fill("#sensitive-preview-text", text);
    await click("[data-run-preview]");
    await waitFor(
      "Boolean(document.querySelector('[data-preview-result]'))",
      "preview result",
    );
  }
  async function closePreview() {
    await clickText("[data-sensitive-preview] button", "Close");
    await waitFor(
      "!document.querySelector('#sensitive-preview-text')",
      "preview clears on close",
    );
  }
  await navigate("/app/login");
  await tab.send("Page.bringToFront");
  await login("sensitivealice", alice.password);
  const userRequestStart = tab.requests.length;
  await navigate("/app/account/sensitive-content");
  await saved(0);
  assert.equal(
    await tab.eval(
      "document.querySelectorAll('[data-self-sensitive-content] [role=checkbox][data-state=checked]').length",
    ),
    0,
  );
  await openPreview("synthetic-disabled-preview");
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-preview-result]').textContent.includes('No enabled rules')",
    ),
    true,
  );
  await closePreview();
  await clickText("[role=tab]", "Exact text");
  await click("[data-add-exact]");
  await waitFor(
    "Boolean(document.querySelector('#sensitive-original'))",
    "exact sheet",
  );
  assert.equal(
    await tab.eval(
      "document.querySelector('#sensitive-exact-enabled').getAttribute('data-state')",
    ),
    "checked",
  );
  assert.equal(
    await tab.eval(
      "document.querySelector('#sensitive-exact-mode').textContent.trim()",
    ),
    "SHA-256 marker",
  );
  await fill("#sensitive-original", "abc1234");
  assert.equal(
    await tab.eval("document.querySelector('[data-apply-exact]').disabled"),
    true,
  );
  await fill("#sensitive-original", "中文");
  await waitFor(
    "Boolean(document.querySelector('[data-sensitive-warnings]')) && !document.querySelector('[data-apply-exact]').disabled",
    "short Unicode warning allows saving",
  );
  await fill("#sensitive-original", "😀".repeat(64));
  assert.equal(
    await tab.eval("document.querySelector('[data-apply-exact]').disabled"),
    false,
  );
  await fill("#sensitive-original", "😀".repeat(64) + "a");
  assert.equal(
    await tab.eval("document.querySelector('[data-apply-exact]').disabled"),
    true,
  );
  const original = "synthetic-browser-original",
    custom = "synthetic-browser-target";
  await fill("#sensitive-original", original);
  await select("#sensitive-exact-mode", "Full custom text");
  assert.equal(
    await tab.eval(
      "Boolean(document.querySelector('#sensitive-exact-prefix'))",
    ),
    false,
    "CUSTOM removes hash fields",
  );
  await fill("#sensitive-custom", " ");
  assert.equal(
    await tab.eval("document.querySelector('[data-apply-exact]').disabled"),
    false,
    "custom whitespace remains valid",
  );
  await fill("#sensitive-custom", custom);
  await click("[data-apply-exact]");
  await waitFor(
    "!document.querySelector('#sensitive-original')",
    "apply closes and clears editor",
  );
  assert.equal(
    (await readPolicy()).revision,
    0,
    "applying to draft does not save",
  );
  await click("[data-save-policy]");
  await saved(1);
  assert.equal((await readPolicy()).policy.exact_rules[0].final_target, custom);
  await openPreview(`${original} ${original} ${custom}`);
  assert.equal(
    await tab.eval("document.querySelector('#sensitive-preview-result').value"),
    `${custom} ${custom} ${custom}`,
  );
  assert.equal(
    await tab.eval(
      "document.querySelector('#sensitive-preview-restored').value",
    ),
    `${original} ${original} ${original}`,
    "custom ambiguity is visible",
  );
  await fill("#sensitive-preview-text", "changed input");
  assert.equal(
    await tab.eval("Boolean(document.querySelector('[data-preview-result]'))"),
    false,
    "editing invalidates result",
  );
  await click("[data-run-preview]");
  await waitFor(
    "document.querySelector('[data-preview-result]')?.textContent.includes('No match')",
    "unmatched preview",
  );
  await closePreview();
  await clickText("[data-self-sensitive-content] button", "Edit");
  await waitFor(
    "Boolean(document.querySelector('#sensitive-original'))",
    "edit saved exact",
  );
  assert.equal(
    await tab.eval("document.querySelector('#sensitive-original').value"),
    original,
  );
  await select("#sensitive-exact-mode", "SHA-256 marker");
  assert.equal(
    await tab.eval("Boolean(document.querySelector('#sensitive-custom'))"),
    false,
  );
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-marker-format]').textContent.includes('TEXT_HIDDEN_BY_CYDER_') && document.querySelector('[data-marker-format]').textContent.endsWith('_END')",
    ),
    true,
  );
  await fill("#sensitive-exact-prefix", "only-prefix-");
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-marker-format]').textContent.includes('_END')",
    ),
    false,
    "one affix overrides the whole pair",
  );
  await select("#sensitive-exact-digest", "64");
  await click("[data-apply-exact]");
  await click("[data-save-policy]");
  await saved(2);
  const hashed = await readPolicy();
  assert.match(
    hashed.policy.exact_rules[0].final_target,
    /^only-prefix-[0-9a-f]{64}$/,
  );
  await openPreview(original);
  assert.equal(
    await tab.eval(
      "document.querySelector('#sensitive-preview-restored').value",
    ),
    original,
  );
  await closePreview();
  await clickText("[data-self-sensitive-content] button", "Edit");
  await select("#sensitive-exact-action", "Block request");
  await click("[data-apply-exact]");
  await openPreview(original);
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-preview-result]').textContent.includes('Request blocked')",
    ),
    true,
  );
  assert.equal(
    await tab.eval(
      "Boolean(document.querySelector('#sensitive-preview-result'))",
    ),
    false,
    "blocked preview has no sent text",
  );
  assert.equal(
    (await readPolicy()).revision,
    2,
    "preview uses unsaved BLOCK draft",
  );
  await closePreview();
  await clickText("[data-self-sensitive-content] button", "Edit");
  await select("#sensitive-exact-action", "Replace and restore");
  await click("[data-apply-exact]");
  await clickText("[role=tab]", "Built-in rules");
  await click("#preset-openai_api_key");
  await click("[data-save-policy]");
  await saved(3);
  await openPreview(
    stored.catalog.find((p) => p.rule_id === "openai_api_key").example,
  );
  assert.equal(
    await tab.eval(
      "document.querySelector('#sensitive-preview-result').value.startsWith('OPENAI_API_KEY_HIDDEN_BY_CYDER_')",
    ),
    true,
  );
  await closePreview();
  const provider = stored.providers[0];
  await clickText("[role=tab]", "Provider exclusions");
  await click(`#exclude-provider-${provider.id}`);
  await click("[data-save-policy]");
  await saved(4);
  await openPreview(original);
  await select("#sensitive-preview-provider", provider.name);
  await click("[data-run-preview]");
  await waitFor(
    "document.querySelector('[data-preview-result]')?.textContent.includes('Provider excluded')",
    "Provider exclusion preview",
  );
  assert.equal(
    await tab.eval("document.querySelector('#sensitive-preview-result').value"),
    original,
  );
  await closePreview();

  // A real concurrent save causes CAS 409; the browser must GET without retrying PUT.
  const external = await readPolicy();
  external.policy.exact_rules[0].original = "synthetic-concurrent-original";
  const externalDraft = {
    presets: external.policy.presets,
    exact_rules: external.policy.exact_rules.map(
      ({ final_target, ...rule }) => rule,
    ),
    excluded_provider_ids: external.policy.excluded_provider_ids,
  };
  expectOk(
    await api(
      "PUT",
      BASE,
      { expected_revision: 4, draft_policy: externalDraft },
      aliceAccess,
    ),
    "concurrent save",
  );
  await click(`#exclude-provider-${provider.id}`);
  let writesBefore = tab.commands.filter(
    (r) => r.method === "PUT" && r.url.endsWith(BASE),
  ).length;
  await click("[data-save-policy]");
  await saved(5);
  await waitFor(
    "document.querySelector('[data-policy-message]')?.textContent.includes('Another save')",
    "409 readback message",
  );
  assert.equal(
    tab.commands.filter((r) => r.method === "PUT" && r.url.endsWith(BASE))
      .length - writesBefore,
    1,
  );

  // Lose an actual successful PUT response after the server commits. Readback
  // must reveal revision 6 without an automatic second mutation.
  await click(`#exclude-provider-${provider.id}`);
  let lostResponse = false;
  tab.intercept = (event) => {
    if (
      !lostResponse &&
      event.request.method === "PUT" &&
      event.responseStatusCode === 200
    ) {
      lostResponse = true;
      void tab.send("Fetch.failRequest", {
        requestId: event.requestId,
        errorReason: "Failed",
      });
    } else
      void tab.send("Fetch.continueRequest", { requestId: event.requestId });
  };
  await tab.send("Fetch.enable", {
    patterns: [{ urlPattern: `*${BASE}`, requestStage: "Response" }],
  });
  writesBefore = tab.commands.filter(
    (r) => r.method === "PUT" && r.url.endsWith(BASE),
  ).length;
  await click("[data-save-policy]");
  await saved(6);
  await waitFor(
    "document.querySelector('[data-policy-message]')?.textContent.includes('save response was uncertain')",
    "uncertain committed save readback",
  );
  assert.equal(lostResponse, true);
  assert.equal(
    tab.commands.filter((r) => r.method === "PUT" && r.url.endsWith(BASE))
      .length - writesBefore,
    1,
  );
  await tab.send("Fetch.disable");
  tab.intercept = null;
  assert.equal((await readPolicy()).revision, 6);
  assert.equal(
    expectOk(
      await api("GET", "/api/me/request-records", undefined, aliceAccess),
      "records after previews",
    ).total,
    recordsBefore,
    "preview is not a billable request",
  );

  // Capacity counts disabled entries. A real policy larger than the old 4096B
  // personal body limit must remain editable through the feature's own limit.
  const smallPolicy = await readPolicy();
  const smallDraft = {
    presets: smallPolicy.policy.presets,
    exact_rules: smallPolicy.policy.exact_rules.map(
      ({ final_target, ...rule }) => rule,
    ),
    excluded_provider_ids: smallPolicy.policy.excluded_provider_ids,
  };
  const bulkDraft = {
    ...smallDraft,
    exact_rules: Array.from({ length: 100 }, (_, at) => ({
      id: null,
      enabled: false,
      action: "REPLACE",
      original: `synthetic-bulk-${at}`,
      replacement: { mode: "HASH", prefix: "", suffix: "", digest_length: 16 },
    })),
  };
  assert.ok(Buffer.byteLength(JSON.stringify(bulkDraft)) > 4096);
  expectOk(
    await api(
      "PUT",
      BASE,
      { expected_revision: 6, draft_policy: bulkDraft },
      aliceAccess,
    ),
    "100 disabled entries",
  );
  await navigate("/app/account/sensitive-content");
  await saved(7);
  await clickText("[role=tab]", "Exact text");
  assert.equal(
    await tab.eval("document.querySelector('[data-add-exact]').disabled"),
    true,
  );
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-self-sensitive-content]').textContent.includes('100 / 100 entries')",
    ),
    true,
  );
  expectOk(
    await api(
      "PUT",
      BASE,
      {
        expected_revision: 7,
        draft_policy: {
          ...smallDraft,
          exact_rules: smallDraft.exact_rules.map((rule) => ({
            ...rule,
            id: null,
          })),
        },
      },
      aliceAccess,
    ),
    "restore browser policy",
  );
  await navigate("/app/account/sensitive-content");
  await saved(8);

  await tab.send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 844,
    deviceScaleFactor: 1,
    mobile: true,
  });
  assert.equal(
    await tab.eval("document.documentElement.scrollWidth <= innerWidth + 1"),
    true,
    "mobile page fits",
  );
  await clickText("[role=tab]", "Exact text");
  await click("[data-add-exact]");
  await waitFor(
    "Boolean(document.querySelector('#sensitive-original'))",
    "mobile editor",
  );
  await fill("#sensitive-original", "synthetic-mobile-draft");
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-exact-rule-sheet]').getAttribute('data-vaul-drawer-direction')",
    ),
    "bottom",
  );
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-apply-exact]').getBoundingClientRect().bottom <= innerHeight + 1",
    ),
    true,
    "mobile footer visible",
  );
  await clickText("[data-exact-rule-sheet] button", "Cancel");
  await tab.eval("localStorage.setItem('lang', 'zh')");
  await navigate("/app/account/sensitive-content");
  await waitFor(
    "document.querySelector('[data-policy-revision]')?.textContent.includes('已保存版本 8')",
    "Chinese policy",
  );
  await clickText("[role=tab]", "精确词条");
  await click("[data-add-exact]");
  await waitFor(
    "Boolean(document.querySelector('#sensitive-original'))",
    "Chinese editor",
  );
  await fill("#sensitive-original", "中文");
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-apply-exact]').textContent.trim()",
    ),
    "应用到草稿",
  );
  await clickText("[data-exact-rule-sheet] button", "取消");
  await tab.eval("localStorage.setItem('lang', 'en')");
  await navigate("/app/account/sensitive-content");
  await saved(8);
  await openPreview("synthetic-concurrent-original");
  assert.equal(
    await tab.eval(
      `(() => { const values = (s) => Array.from({ length: s.length }, (_, at) => s.getItem(s.key(at)) ?? ''); return [...values(localStorage), ...values(sessionStorage)].some((v) => v.includes(${JSON.stringify(original)}) || v.includes(${JSON.stringify(custom)}) || v.includes('synthetic-concurrent-original')); })()`,
    ),
    false,
    "policy and preview do not persist in browser storage",
  );
  await closePreview();
  await clickText("[role=tab]", "Exact text");
  await click("[data-add-exact]");
  await fill("#sensitive-original", "synthetic-left-page");
  await clickText("[data-exact-rule-sheet] button", "Cancel");
  await click('button[aria-label="Toggle Sidebar"]');
  await waitFor(
    "Boolean([...document.querySelectorAll('a[href=\"/app/account/records\"]')].find((node) => node.getBoundingClientRect().width > 0))",
    "mobile navigation",
  );
  await click('a[href="/app/account/records"]');
  await waitFor(
    "location.pathname === '/app/account/records' && !document.querySelector('[data-self-sensitive-content]')",
    "SPA leave clears policy",
  );
  assert.equal(
    await tab.eval(
      "document.documentElement.outerHTML.includes('synthetic-concurrent-original') || document.documentElement.outerHTML.includes('synthetic-left-page')",
    ),
    false,
  );
  await navigate("/app/account/sensitive-content");
  await saved(8);
  await click('button[aria-label="Account menu"]');
  await waitFor(
    "Boolean(document.querySelector('[role=menuitem]'))",
    "logout menu",
  );
  await clickText("[role=menuitem]", "Log out this session");
  await waitFor("location.pathname === '/app/login'", "logout");
  assert.equal(
    await tab.eval(
      "document.documentElement.outerHTML.includes('synthetic-concurrent-original')",
    ),
    false,
  );
  await login("sensitivebob", bob.password);
  await navigate("/app/account/sensitive-content");
  await saved(0);
  assert.equal(
    await tab.eval(
      "document.documentElement.outerHTML.includes('synthetic-concurrent-original')",
    ),
    false,
    "Alice policy absent after account switch",
  );
  assert.deepEqual(
    tab.requests
      .slice(userRequestStart)
      .filter((url) => url.includes("/api/admin/")),
    [],
    "personal page makes no admin requests",
  );
  assert.deepEqual(tab.errors, [], "no browser exceptions");
  assert.equal(
    serverLog.includes(original) ||
      serverLog.includes(custom) ||
      serverLog.includes("synthetic-concurrent-original"),
    false,
    "plaintext is not logged",
  );
  // Real proxy facts for the two existing request-detail surfaces.
  const upstreamRequests = [];
  summaryUpstream = createHttpServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = JSON.parse(Buffer.concat(chunks));
    upstreamRequests.push(body);
    const text = body.messages?.[0]?.content ?? "safe reply";
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(
      JSON.stringify({
        id: "chatcmpl-summary-browser",
        object: "chat.completion",
        created: 1,
        model: "summary-upstream-model",
        choices: [
          {
            index: 0,
            message: { role: "assistant", content: text },
            finish_reason: "stop",
          },
        ],
        usage: {
          prompt_tokens: 3,
          completion_tokens: 2,
          total_tokens: 5,
          prompt_tokens_details: { cached_tokens: 0 },
        },
      }),
    );
  });
  await new Promise((resolve) =>
    summaryUpstream.listen(0, "127.0.0.1", resolve),
  );
  const upstreamBase = `http://127.0.0.1:${summaryUpstream.address().port}/v1`;
  const providerSummary = expectOk(
    await api(
      "POST",
      "/api/admin/provider",
      {
        name: "Summary browser Provider",
        provider_key: "summary-browser",
        is_enabled: true,
        credential_selection_mode: "QUEUE",
        channel_type: "OPENAI",
        channel_config: {
          channel_type: "OPENAI",
          config: {
            base_url_override: upstreamBase,
            use_proxy: false,
            generation_api_policy: {
              default_api: "chat_completions",
              disabled_apis: ["responses"],
            },
          },
        },
      },
      admin.access_token,
    ),
    "summary Provider",
  );
  expectOk(
    await api(
      "POST",
      `/api/admin/provider/${providerSummary.id}/credentials`,
      { api_key: "synthetic-summary-provider-key", description: "synthetic" },
      admin.access_token,
    ),
    "summary credential",
  );
  expectOk(
    await api(
      "POST",
      "/api/admin/model",
      {
        provider_id: providerSummary.id,
        public_name: "summary-model",
        upstream_model_name: "summary-upstream-model",
        capabilities: ["CONVERSATION"],
        is_enabled: true,
        direct_access_enabled: true,
        billing_profiles: [
          {
            scene: "CONVERSATION",
            accounting_mode: "COST_ONLY",
            rate_card_id: null,
          },
        ],
      },
      admin.access_token,
    ),
    "summary model",
  );
  const summaryKey = expectOk(
    await api(
      "POST",
      "/api/me/keys",
      { name: "summary-browser-key" },
      aliceAccess,
    ),
    "summary Key",
  );
  const summaryOriginal = "synthetic-summary-original",
    summaryTarget = "SUMMARY_TARGET_NO_DOM";
  const currentPolicy = await readPolicy();
  const summaryDraft = {
    presets: currentPolicy.policy.presets.map((rule) => ({
      ...rule,
      enabled: false,
    })),
    exact_rules: [
      {
        id: null,
        enabled: true,
        action: "REPLACE",
        original: summaryOriginal,
        replacement: { mode: "CUSTOM", text: summaryTarget },
      },
    ],
    excluded_provider_ids: [],
  };
  const summaryPolicy = expectOk(
    await api(
      "PUT",
      BASE,
      { expected_revision: 8, draft_policy: summaryDraft },
      aliceAccess,
    ),
    "summary policy",
  );
  const exactId = summaryPolicy.policy.exact_rules[0].id;
  async function proxy(text) {
    const response = await fetch(`${base}/ai/chat/completions`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${summaryKey.api_key}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        model: "summary-browser/summary-model",
        messages: [{ role: "user", content: text }],
      }),
    });
    return { status: response.status, body: await response.json() };
  }
  const restoredResponse = await proxy(summaryOriginal);
  assert.equal(restoredResponse.status, 200, "replacement proxy");
  assert.equal(
    restoredResponse.body.choices[0].message.content,
    summaryOriginal,
  );
  assert.equal(upstreamRequests[0].messages[0].content, summaryTarget);
  const unmatchedResponse = await proxy("safe text without matches");
  assert.equal(unmatchedResponse.status, 200, "unmatched proxy");
  const blockingDraft = {
    ...summaryDraft,
    exact_rules: [
      { ...summaryDraft.exact_rules[0], id: exactId, action: "BLOCK" },
    ],
  };
  expectOk(
    await api(
      "PUT",
      BASE,
      { expected_revision: 9, draft_policy: blockingDraft },
      aliceAccess,
    ),
    "blocking policy",
  );
  assert.equal((await proxy(summaryOriginal)).status, 400);
  assert.equal(
    upstreamRequests.length,
    2,
    "blocked request never reaches upstream",
  );
  let ownRecords;
  for (let n = 0; n < 100; n++) {
    ownRecords = expectOk(
      await api("GET", "/api/me/request-records", undefined, aliceAccess),
      "summary records",
    );
    if (ownRecords.items.length === 3) break;
    await delay(100);
  }
  assert.equal(
    ownRecords.items.length,
    3,
    "all three terminal facts persisted",
  );
  const ownDetails = [];
  for (const item of ownRecords.items)
    ownDetails.push(
      expectOk(
        await api(
          "GET",
          `/api/me/request-records/${item.request_id}`,
          undefined,
          aliceAccess,
        ),
        "summary detail",
      ),
    );
  const replacedDetail = ownDetails.find(
    (value) => value.sensitive_content?.restorations === 1,
  );
  const blockedDetail = ownDetails.find(
    (value) => value.sensitive_content?.status === "BLOCKED",
  );
  const unmatchedDetail = ownDetails.find(
    (value) =>
      value.sensitive_content?.status === "EVALUATED" &&
      value.sensitive_content.candidates === 0,
  );
  assert.ok(replacedDetail && blockedDetail && unmatchedDetail);
  assert.equal(replacedDetail.sensitive_content.replacements, 1);
  assert.equal(replacedDetail.sensitive_content.mappings, 1);
  assert.equal(replacedDetail.sensitive_content.rules[0].rule_id.id, exactId);
  // Remove the current rule. Historical views still show its frozen identity.
  expectOk(
    await api(
      "PUT",
      BASE,
      {
        expected_revision: 10,
        draft_policy: { ...summaryDraft, exact_rules: [] },
      },
      aliceAccess,
    ),
    "delete current exact rule",
  );
  const bobAccess = expectOk(
    await api("POST", "/api/auth/login/password", {
      username: "sensitivebob",
      password: bob.password,
    }),
    "Bob API login",
  ).access_token;
  assert.equal(
    (
      await api(
        "GET",
        `/api/me/request-records/${replacedDetail.summary.request_id}`,
        undefined,
        bobAccess,
      )
    ).status,
    404,
  );
  assert.equal(
    (
      await api(
        "GET",
        `/api/admin/request-records/${replacedDetail.summary.request_id}`,
        undefined,
        bobAccess,
      )
    ).status,
    403,
  );
  await navigate("/app/account/records");
  await waitFor(
    "document.body.innerText.includes('No records match these filters.')",
    "Bob empty records",
  );
  assert.equal(
    await tab.eval(
      "Boolean(document.querySelector('[data-sensitive-content-summary]'))",
    ),
    false,
  );
  async function logoutBrowser() {
    await click('button[aria-label="Account menu"]');
    await waitFor(
      "Boolean(document.querySelector('[role=menuitem]'))",
      "identity menu",
    );
    await clickText("[role=menuitem]", "Log out this session");
    await waitFor("location.pathname === '/app/login'", "logout");
  }
  await logoutBrowser();
  await login("sensitivealice", alice.password);
  await navigate("/app/account/records");
  await waitFor(
    "document.querySelectorAll('[data-self-record-item]').length === 3",
    "Alice records",
  );
  async function openOwnDetail(detail, label) {
    const index = ownRecords.items.findIndex(
      (item) => item.request_id === detail.summary.request_id,
    );
    await tab.eval(
      `document.querySelectorAll('[data-self-record-item]')[${index}].click()`,
    );
    await waitFor(
      `document.querySelector('[data-sensitive-summary-status]')?.textContent.includes(${JSON.stringify(label)})`,
      "self summary status",
    );
    assert.equal(
      await tab.eval(
        `document.documentElement.outerHTML.includes(${JSON.stringify(summaryOriginal)}) || document.documentElement.outerHTML.includes(${JSON.stringify(summaryTarget)}) || location.href.includes(${JSON.stringify(summaryOriginal)})`,
      ),
      false,
      "self detail contains safe facts only",
    );
  }
  await openOwnDetail(replacedDetail, "Evaluated");
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-sensitive-restorations]').textContent.trim()",
    ),
    "1",
  );
  assert.equal(
    await tab.eval(
      `document.querySelector('[data-sensitive-content-summary]').textContent.includes(${JSON.stringify(exactId)})`,
    ),
    true,
    "deleted exact identity remains visible",
  );
  const safeSelfText = await tab.eval(
    "document.querySelector('[data-sensitive-content-summary]').textContent",
  );
  await tab.send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: "Escape",
    code: "Escape",
    windowsVirtualKeyCode: 27,
  });
  await tab.send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: "Escape",
    code: "Escape",
    windowsVirtualKeyCode: 27,
  });
  await waitFor(
    "!document.querySelector('[data-sensitive-content-summary]')",
    "self detail closes",
  );
  await openOwnDetail(blockedDetail, "Blocked");
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-sensitive-summary-reason]').textContent.includes('blocking rule')",
    ),
    true,
  );
  await navigate("/app/account/records");
  await waitFor(
    "document.querySelectorAll('[data-self-record-item]').length === 3",
    "reloaded records",
  );
  await openOwnDetail(unmatchedDetail, "Evaluated, no match");
  await navigate("/app/account");
  await logoutBrowser();
  await login("admin", adminPassword);
  await tab.send("Emulation.setDeviceMetricsOverride", {
    width: 1280,
    height: 900,
    deviceScaleFactor: 1,
    mobile: false,
  });
  const adminDetail = expectOk(
    await api(
      "GET",
      `/api/admin/request-records/${replacedDetail.summary.request_id}`,
      undefined,
      admin.access_token,
    ),
    "admin summary detail",
  );
  assert.deepEqual(
    adminDetail.sensitive_content,
    replacedDetail.sensitive_content,
  );
  await navigate(
    `/app/admin/record?request_id=${replacedDetail.summary.request_id}&record_tab=diagnostics`,
  );
  await waitFor(
    "Boolean(document.querySelector('[data-sensitive-content-summary]'))",
    "admin diagnostics summary",
  );
  assert.equal(
    await tab.eval(
      "document.querySelector('[data-sensitive-content-summary]').textContent",
    ),
    safeSelfText,
    "both views show the same fact",
  );
  assert.equal(
    await tab.eval(
      `document.documentElement.outerHTML.includes(${JSON.stringify(summaryOriginal)}) || document.documentElement.outerHTML.includes(${JSON.stringify(summaryTarget)})`,
    ),
    false,
    "admin diagnostics DOM has no policy text",
  );
  await tab.eval("localStorage.setItem('lang', 'zh')");
  await navigate(
    `/app/admin/record?request_id=${blockedDetail.summary.request_id}&record_tab=diagnostics`,
  );
  await waitFor(
    "document.querySelector('[data-sensitive-summary-status]')?.textContent.includes('已阻断')",
    "Chinese admin summary",
  );
  await tab.eval("localStorage.setItem('lang', 'en')");
  await navigate("/app/account");
  await logoutBrowser();
  await login("admin", adminPassword);
  const historicalOwner = spawnSync(
    "python3",
    [
      "-c",
      "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); print(c.execute('SELECT user_id FROM request_record WHERE record_id=3001').fetchone()[0])",
      dbPath,
    ],
    { encoding: "utf8", timeout: 10_000 },
  );
  assert.equal(historicalOwner.status, 0);
  const historicalUser = expectOk(
    await api(
      "GET",
      `/api/admin/user/${Number(historicalOwner.stdout.trim())}`,
      undefined,
      admin.access_token,
    ),
    "historical User",
  );
  if (!historicalUser.is_enabled)
    expectOk(
      await api(
        "PUT",
        `/api/admin/user/${historicalUser.id}`,
        {
          expected_revision: historicalUser.revision,
          nickname: historicalUser.nickname,
          is_enabled: true,
          rate_limit_rpm: historicalUser.rate_limit_rpm,
          max_concurrent_requests: historicalUser.max_concurrent_requests,
        },
        admin.access_token,
      ),
      "enable historical User",
    );
  const approval = expectOk(
    await api(
      "POST",
      "/api/auth/reauth",
      {
        scope: "user_password_reset",
        method: "password",
        password: adminPassword,
      },
      admin.access_token,
    ),
    "reset approval",
  );
  const historicalPassword = expectOk(
    await api(
      "POST",
      `/api/admin/user/${historicalUser.id}/password/reset`,
      {
        expected_credential_revision: historicalUser.credential_revision,
        approval_ticket: approval.approval_ticket,
      },
      admin.access_token,
    ),
    "historical password",
  );
  await logoutBrowser();
  await login(historicalUser.username, historicalPassword.password);
  await tab.send("Emulation.setDeviceMetricsOverride", {
    width: 390,
    height: 844,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await navigate("/app/account/records");
  await waitFor(
    "document.querySelectorAll('[data-self-record-item]').length > 0",
    "historical records",
  );
  await click("[data-self-record-item]");
  await waitFor(
    "document.querySelector('[data-sensitive-content-summary]')?.textContent.includes('No protection record')",
    "real migrated historical absence",
  );
  assert.equal(
    await tab.eval(
      "Boolean(document.querySelector('[data-sensitive-summary-status]'))",
    ),
    false,
    "historical absence is not disabled",
  );
  assert.deepEqual(tab.errors, [], "request detail browser exceptions");
  assert.equal(
    serverLog.includes(summaryOriginal) || serverLog.includes(summaryTarget),
    false,
    "summary secrets never logged",
  );
  console.log(
    JSON.stringify({
      passed: true,
      real_router: true,
      migrated_sqlite: true,
      chrome: true,
      cas409: true,
      lost_committed_response: true,
      no_write_replay: true,
      custom_hash: true,
      utf8_boundary: true,
      providers: true,
      offline_preview: true,
      mobile: true,
      languages: ["en", "zh"],
      account_isolation: true,
      real_request_details: true,
      immutable_deleted_rule: true,
      shared_summary: true,
      historical_absence: true,
      cross_account_details: true,
    }),
  );
} catch (error) {
  if (tab)
    console.error(
      `policy_state=${JSON.stringify(await tab.eval("({ revision:document.querySelector('[data-policy-revision]')?.textContent, message:document.querySelector('[data-policy-message]')?.textContent, validation:[...document.querySelectorAll('[role=alert]')].map((n)=>n.textContent.trim()) })").catch(() => ({})))}`,
    );
  if (tab)
    console.error(
      `control_states=${JSON.stringify(await tab.eval("[...document.querySelectorAll('[data-apply-exact], [data-run-preview], [data-save-policy]')].map((node) => ({ text: node.textContent.trim(), disabled: node.disabled, x:node.getBoundingClientRect().x, y:node.getBoundingClientRect().y, width:node.getBoundingClientRect().width, height:node.getBoundingClientRect().height }))").catch(() => []))}`,
    );
  if (tab)
    console.error(
      `tab_states=${JSON.stringify(await tab.eval("[...document.querySelectorAll('[role=tab]')].map((node) => ({ text: node.textContent.trim(), state: node.getAttribute('data-state'), disabled: node.disabled }))").catch(() => []))}`,
    );
  console.error(error);
  console.error(`server_exit=${server.exitCode}; logs_omitted=true`);
  process.exitCode = 1;
} finally {
  summaryUpstream?.closeAllConnections();
  if (summaryUpstream?.listening)
    await new Promise((resolve) => summaryUpstream.close(resolve));
  tab?.close();
  chrome?.kill("SIGTERM");
  server.kill("SIGTERM");
  await Promise.race([
    new Promise((resolve) => server.once("exit", resolve)),
    delay(20_000),
  ]);
  if (server.exitCode === null) server.kill("SIGKILL");
  rmSync(temporary, {
    recursive: true,
    force: true,
    maxRetries: 5,
    retryDelay: 100,
  });
}
