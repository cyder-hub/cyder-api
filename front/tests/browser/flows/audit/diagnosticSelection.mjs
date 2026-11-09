import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, database, delay, wait, root } from "../../helpers/nativeConsole.mjs";

import { operationRecord } from "../../helpers/savedOperation.mjs";

export async function run() {
const app = await productionConsole();
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
let page;
try {
  const password = "Diagnostic settings browser administrator password 123";
  const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap");
  const key = app.ok(await app.api("POST", "/api/me/keys", { name: "Browser diagnostic consumer" }, admin.access_token), "personal Key").key;
  page = await app.tab();
  const path = "/api/admin/model-diagnostics/settings";
  const observed = new Map(), responses = [];
  page.ws.addEventListener("message", (event) => {
    const message = JSON.parse(event.data);
    if (message.method === "Network.responseReceived" && new URL(message.params.response.url).pathname === path) {
      observed.set(message.params.requestId, message.params.response.status);
    } else if (message.method === "Network.loadingFinished" && observed.has(message.params.requestId)) {
      const id = message.params.requestId, status = observed.get(id);
      observed.delete(id);
      void page.send("Network.getResponseBody", { requestId: id }).then(({ body }) => {
        responses.push({ status, body: JSON.parse(body) });
      });
    }
  });
  await page.login("admin", password);
  await page.navigate("/app/admin/settings#model-diagnostics");
  await page.wait("Boolean(document.querySelector('#diagnostic-consumer-key'))", "diagnostic settings");
  await page.click("#diagnostic-consumer-key");
  await page.wait("[...document.querySelectorAll('[role=option]')].some(node=>node.textContent.includes('Browser diagnostic consumer'))", "consumer options");
  const option = await page.eval("[...document.querySelectorAll('[role=option]')].find(node=>node.textContent.includes('Browser diagnostic consumer')).textContent.trim()");
  await page.click("[role=option]", option);
  // Keep fixture rows intact. This metadata read view returns a missing required name
  // only after the real singleton commit, so native DTO reading fails.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); columns=[r[1] for r in c.execute('PRAGMA table_info(api_key)')]; projection=','.join("CASE WHEN (SELECT revision FROM system_setting WHERE setting_key='diagnostic.consumer_key_id')>0 THEN NULL ELSE name END AS name" if name=='name' else '"'+name+'"' for name in columns); c.execute('ALTER TABLE api_key RENAME TO browser_key_version_metadata'); c.execute('CREATE VIEW api_key AS SELECT '+projection+' FROM browser_key_version_metadata'); c.commit(); c.close()`);
  const before = page.requests.length;
  await page.click("#model-diagnostics button", messages.common.save);
  await page.wait(`document.querySelector('#model-diagnostics [role=alert]')?.textContent === ${JSON.stringify(messages.settingsPage.modelDiagnostics.savedReadbackFailed)}`, "saved setting and failed read-back");
  await wait(() => responses.some(({ status, body }) => status === 503 && body.code === 1236), "actual saved receipt");
  await delay(150);
  assert.equal(page.requests.slice(before).filter(({ method, url }) => method === "PUT" && new URL(url).pathname === path).length, 1);
  assert.equal(await page.eval(`[...document.querySelectorAll('#model-diagnostics button')].find(node=>node.textContent.trim()===${JSON.stringify(messages.common.save)}).disabled`), true);
  const saved = operationRecord(app, "DIAGNOSTIC_SETTINGS_UPDATE");
  assert.equal(saved.detail.content.post_commit_failure, "RESULT_READ_FAILED");
  assert.equal(saved.detail.content.changes.fields[0].change.after, String(key.id));
  assert.deepEqual(database(app.dbPath, String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]);value,revision=c.execute("SELECT value_json,revision FROM system_setting WHERE setting_key='diagnostic.consumer_key_id'").fetchone();print(json.dumps([json.loads(value),revision]));c.close()`), [key.id, 1]);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.execute('DROP VIEW api_key'); c.execute('ALTER TABLE browser_key_version_metadata RENAME TO api_key'); c.commit(); c.close()`);
  await page.click("#model-diagnostics button", messages.common.refresh);
  await page.wait("document.querySelector('#diagnostic-consumer-key')?.textContent.includes('Browser diagnostic consumer') && !document.querySelector('#model-diagnostics [role=alert]')", "actual saved selection read-back");
  assert.equal(page.requests.slice(before).filter(({ method, url }) => method === "PUT" && new URL(url).pathname === path).length, 1);
  await page.viewport(390, 844);
  await page.screenshot("diagnostic-settings-audit-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
  assert.equal(page.errors.length, 0);
  console.log(JSON.stringify({ result: "passed", chrome: app.version, settingsRequests: 1, receiptCode: 1236, resultRecord: saved.result, artifactDir: app.artifactDir }));
} catch (error) {
  if (page) await page.screenshot("audit-diagnosticSelection-failure").catch(() => {});
  console.error(JSON.stringify({ flow: "audit-diagnosticSelection", artifactDir: app.artifactDir, error: String(error) }));
  throw error;
} finally { await app.close(); }

}
