
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, database, delay, root, wait } from "../../helpers/nativeConsole.mjs";

import { operationRecord } from "../../helpers/savedOperation.mjs";

export async function run() {
const app = await productionConsole();
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
let page;
try {
  const password = "provider audit browser administrator password";
  const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap admin");
  const config = { channel_type: "OPENAI", config: { base_url_override: null, use_proxy: false, generation_api_policy: { default_api: "responses", disabled_apis: [] } } };
  const auxiliary = app.ok(await app.api("POST", "/api/admin/provider", { provider_key: "audit-load-fault-fixture", name: "Audit load fault fixture", is_enabled: true, channel_type: "OPENAI", channel_config: config, credential_selection_mode: "QUEUE" }, admin.access_token), "auxiliary fixture");
  const auxiliaryVersion = database(app.dbPath,"import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT current_version_id FROM provider WHERE id=?',(int(sys.argv[2]),)).fetchone()[0]));c.close()",[String(auxiliary.id)]);
  page = await app.tab();
  await page.login("admin", password);
  await page.navigate("/app/admin/provider/new");
  await page.wait("Boolean(document.querySelector('#bootstrap-credential'))", "new Provider form");
  await page.fill("#provider-name", "Browser audited Provider");
  await page.fill("#provider-key", "browser-audited-provider");
  await page.fill("#bootstrap-credential", "sk-browser-audited-credential-private");
  // Isolated SQLite fault: append a bad auxiliary current version only after
  // the business version was inserted. The command target and its old immutable versions
  // remain intact; real catalog loading then fails in the product process.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); aux=int(sys.argv[2]); assert c.execute('SELECT COUNT(*) FROM provider WHERE id=?',(aux,)).fetchone()[0]==1
c.executescript(f"""CREATE TRIGGER browser_catalog_fault AFTER INSERT ON provider_version WHEN (SELECT provider_key FROM provider WHERE id=NEW.provider_id)='browser-audited-provider' BEGIN
INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json)
SELECT 90000001,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,json_set(config_json,'$.fixture_invalid',1) FROM provider_version WHERE id=(SELECT current_version_id FROM provider WHERE id={aux});
UPDATE provider SET current_version_id=90000001,revision=revision+1 WHERE id={aux}; END;""")
c.close()`, [String(auxiliary.id)]);
  const before = page.requests.length;
  await page.click("button", messages.providerEditPage.buttonSaveOnly);
  await page.wait("location.pathname.startsWith('/app/admin/provider/edit/')", "committed creation retains its edit identity");
  const id = Number(await page.eval("location.pathname.split('/').at(-1)"));
  let saved;
  await wait(() => {
    saved = database(app.dbPath, `import sqlite3,json,sys
with sqlite3.connect(sys.argv[1]) as c:
    row=c.execute("""SELECT p.provider_key,p.revision,
        (SELECT COUNT(*) FROM provider_credential WHERE provider_id=p.id AND deleted_at IS NULL)
        FROM provider p WHERE p.id=?""", (int(sys.argv[2]),)).fetchone()
    print(json.dumps(dict(zip(['key','revision','credentials'],row)) if row else None))`, [String(id)]);
    return saved !== null;
  }, "saved provider and bootstrap credential visible to the independent SQLite reader");
  assert.equal(saved.key, "browser-audited-provider");
  assert.equal(saved.credentials, 1);
  const record = operationRecord(app, "PROVIDER_BOOTSTRAP");
  assert.equal(record.actor, String(database(app.dbPath, "import sqlite3,json,sys;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute(\"SELECT id FROM users WHERE username='admin'\").fetchone()[0]));c.close()")));
  assert.equal(record.target_id, String(id));
  assert.equal(record.detail.content.post_commit_failure, "CACHE_SYNCHRONIZATION_FAILED");
  assert.ok(!JSON.stringify(record).includes("sk-browser"));
  await delay(600);
  assert.equal(page.requests.slice(before).filter(({ url, method }) => method === "POST" && new URL(url).pathname === "/api/admin/provider/bootstrap").length, 1, "committed bootstrap is not replayed");
  assert.ok(await page.eval(`document.body.textContent.includes(${JSON.stringify(messages.providerEditPage.alert.committedSyncFailed)})`), "explicit saved/sync-failed message");
  // Remove only the controlled fixture fault, then re-read the actual target.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.execute('DROP TRIGGER browser_catalog_fault'); c.execute('UPDATE provider SET current_version_id=? WHERE id=?',(int(sys.argv[2]),int(sys.argv[3]))); c.commit(); c.close()`, [String(auxiliaryVersion), String(auxiliary.id)]);
  await page.navigate(`/app/admin/provider/edit/${id}`);
  await page.wait("document.querySelector('#provider-key')?.value === 'browser-audited-provider'", "saved target readback");
  assert.equal(await page.eval("Boolean(document.querySelector('#bootstrap-credential'))"), false, "saved Provider cannot remain a creation form");
  await page.viewport(390, 844);
  await page.screenshot("provider-audit-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true);
  console.log(JSON.stringify({ result: "passed", chrome: app.version, persistentBootstrap: 1, bootstrapRequests: 1, resultRecord: record.result, artifactDir: app.artifactDir }));
} catch (error) {
  if (page) await page.screenshot("audit-provider-failure").catch(() => {});
  console.error(JSON.stringify({ flow: "audit-provider", artifactDir: app.artifactDir, error: String(error) }));
  throw error;
} finally {
  await app.close();
}

}
