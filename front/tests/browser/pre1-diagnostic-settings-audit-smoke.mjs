#!/usr/bin/env node
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, database, delay, wait, root } from "./helpers/productionConsole.mjs";

const app = await productionConsole();
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
try {
  const password = "Diagnostic settings browser administrator password 123";
  const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap");
  const key = app.ok(await app.api("POST", "/api/me/keys", { name: "Browser diagnostic consumer" }, admin.access_token), "personal Key").key;
  const page = await app.tab();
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
  // Keep fixture rows intact. This metadata read view returns an invalid
  // enum only after the real singleton commit, so native DTO reading fails.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); columns=[r[1] for r in c.execute('PRAGMA table_info(api_key_version)')]; projection=','.join("CASE WHEN (SELECT revision FROM diagnostic_settings WHERE id=1)>0 THEN 'BROWSER_METADATA_UNAVAILABLE' ELSE default_action END AS default_action" if name=='default_action' else '"'+name+'"' for name in columns); c.execute('ALTER TABLE api_key_version RENAME TO browser_key_version_metadata'); c.execute('CREATE VIEW api_key_version AS SELECT '+projection+' FROM browser_key_version_metadata'); c.commit(); c.close()`);
  const before = page.requests.length;
  await page.click("#model-diagnostics button", messages.common.save);
  await page.wait(`document.querySelector('#model-diagnostics [role=alert]')?.textContent === ${JSON.stringify(messages.settingsPage.modelDiagnostics.savedReadbackFailed)}`, "saved setting and failed read-back");
  await wait(() => responses.some(({ status, body }) => status === 503 && body.code === 1236), "actual saved receipt");
  await delay(150);
  assert.equal(page.requests.slice(before).filter(({ method, url }) => method === "PUT" && new URL(url).pathname === path).length, 1);
  assert.equal(await page.eval(`[...document.querySelectorAll('#model-diagnostics button')].find(node=>node.textContent.trim()===${JSON.stringify(messages.common.save)}).disabled`), true);
  const saved = database(app.dbPath, String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]); rows=c.execute("SELECT id,root_payload FROM operation_audit WHERE operation_kind='DIAGNOSTIC_SETTINGS_UPDATE' AND revision IS NOT NULL").fetchall(); assert len(rows)==1; oid,payload=rows[0]; print(json.dumps({'root':json.loads(payload),'phases':[r[0] for r in c.execute('SELECT phase FROM operation_audit_stage WHERE operation_id=? ORDER BY sequence',(oid,))],'setting':c.execute('SELECT default_api_key_id,revision FROM diagnostic_settings WHERE id=1').fetchone()})); c.close()`);
  assert.deepEqual(saved.phases, ["COMMITTED", "RUNTIME_SYNCHRONIZED"]);
  assert.deepEqual(saved.setting, [key.id, 1]);
  assert.equal(saved.root.summary.consumer_key_id, key.id);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.execute('DROP VIEW api_key_version'); c.execute('ALTER TABLE browser_key_version_metadata RENAME TO api_key_version'); c.commit(); c.close()`);
  await page.click("#model-diagnostics button", messages.common.refresh);
  await page.wait("document.querySelector('#diagnostic-consumer-key')?.textContent.includes('Browser diagnostic consumer') && !document.querySelector('#model-diagnostics [role=alert]')", "actual saved selection read-back");
  assert.equal(page.requests.slice(before).filter(({ method, url }) => method === "PUT" && new URL(url).pathname === path).length, 1);
  await page.viewport(390, 844);
  await page.screenshot("diagnostic-settings-audit-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
  assert.equal(page.errors.length, 0);
  console.log(JSON.stringify({ result: "passed", chrome: app.version, settingsRequests: 1, receiptCode: 1236, stages: saved.phases, artifactDir: app.artifactDir }));
} finally { await app.close(); }
