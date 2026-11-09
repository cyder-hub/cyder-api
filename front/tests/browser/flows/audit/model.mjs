import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, database, delay, root } from "../../helpers/nativeConsole.mjs";

import { operationRecord } from "../../helpers/savedOperation.mjs";

export async function run() {
const app = await productionConsole();
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
let page;
try {
  const password = "model audit browser administrator password";
  const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap admin");
  const config = { channel_type: "OPENAI", config: { base_url_override: null, use_proxy: false, generation_api_policy: { default_api: "responses", disabled_apis: [] } } };
  const provider = (key) => ({ provider_key: key, name: key, is_enabled: true, channel_type: "OPENAI", channel_config: config, credential_selection_mode: "QUEUE" });
  const auxiliary = app.ok(await app.api("POST", "/api/admin/provider", provider("model-audit-fault-fixture"), admin.access_token), "auxiliary fixture");
  const target = app.ok(await app.api("POST", "/api/admin/provider", provider("browser-audited-model-provider"), admin.access_token), "target Provider");
  const auxiliaryVersion = database(app.dbPath,"import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT current_version_id FROM provider WHERE id=?',(int(sys.argv[2]),)).fetchone()[0]));c.close()",[String(auxiliary.id)]);
  page = await app.tab();
  await page.login("admin", password);
  await page.navigate(`/app/admin/provider/edit/${target.id}`);
  await page.wait("document.querySelector('#provider-key')?.value === 'browser-audited-model-provider'", "saved Provider");
  await page.click("[role=tab]", messages.providerEditPage.tabs.models);
  await page.click("button", messages.providerEditPage.buttonAddModel);
  await page.wait("Boolean(document.querySelector('#upstream_model_name'))", "Model creation drawer");
  await page.fill("#upstream_model_name", "browser-audited-model");
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); aux=int(sys.argv[2]); assert c.execute('SELECT COUNT(*) FROM provider WHERE id=?',(aux,)).fetchone()[0]==1
c.executescript(f"""CREATE TRIGGER browser_model_catalog_fault AFTER INSERT ON model_version WHEN NEW.upstream_model_name='browser-audited-model' BEGIN
INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json)
SELECT 90000002,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,json_set(config_json,'$.fixture_invalid',1) FROM provider_version WHERE id=(SELECT current_version_id FROM provider WHERE id={aux});
UPDATE provider SET current_version_id=90000002,revision=revision+1 WHERE id={aux}; END;"""); c.close()`, [String(auxiliary.id)]);
  const before = page.requests.length;
  await page.click("[role=dialog] button", messages.common.save);
  await page.wait("!document.querySelector('[role=dialog] #upstream_model_name')", "committed creation closes its creation form");
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.modelEditPage.alert.committedSyncFailed)})`, "explicit saved/sync-failed message");
  await delay(600);
  const saved = database(app.dbPath, String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]); m=c.execute("SELECT id,revision FROM model WHERE current_public_name='browser-audited-model'").fetchall(); assert len(m)==1
print(json.dumps({'id':m[0][0],'revision':m[0][1],'profiles':c.execute('SELECT COUNT(*) FROM model_billing_profile WHERE model_id=?',(m[0][0],)).fetchone()[0]})); c.close()`);
  const record = operationRecord(app, "MODEL_CREATE");
  assert.equal(record.target_id, String(saved.id));
  assert.equal(record.detail.content.post_commit_failure, "CACHE_SYNCHRONIZATION_FAILED");
  assert.equal(saved.profiles, 1);
  assert.equal(record.actor, String(database(app.dbPath, "import sqlite3,json,sys;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute(\"SELECT id FROM users WHERE username='admin'\").fetchone()[0]));c.close()")));
  assert.equal(record.detail.content.changes.fields.find(field => field.field === "PUBLIC_NAME").change.after, "browser-audited-model");
  assert.equal(page.requests.slice(before).filter(({ url, method }) => method === "POST" && new URL(url).pathname === "/api/admin/model").length, 1, "committed creation is not replayed");
  assert.ok(await page.eval("document.body.textContent.includes('browser-audited-model')"), "readback retains the saved Model identity");
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.execute('DROP TRIGGER browser_model_catalog_fault'); c.execute('UPDATE provider SET current_version_id=? WHERE id=?',(int(sys.argv[2]),int(sys.argv[3]))); c.commit(); c.close()`, [String(auxiliaryVersion), String(auxiliary.id)]);
  await page.navigate(`/app/admin/model/edit/${saved.id}`);
  await page.wait("document.querySelector('#upstream_model_name')?.value === 'browser-audited-model'", "saved Model edit readback");
  await page.viewport(390, 844);
  await page.screenshot("model-audit-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true);
  assert.equal(page.errors.length, 0);
  console.log(JSON.stringify({ result: "passed", chrome: app.version, persistentModel: 1, modelRequests: 1, resultRecord: record.result, artifactDir: app.artifactDir }));
} catch (error) {
  if (page) await page.screenshot("audit-model-failure").catch(() => {});
  console.error(JSON.stringify({ flow: "audit-model", artifactDir: app.artifactDir, error: String(error) }));
  throw error;
} finally {
  await app.close();
}

}
