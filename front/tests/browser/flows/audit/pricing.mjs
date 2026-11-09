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
  const password = "pricing audit browser administrator password";
  app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap admin");
  page = await app.tab();
  await page.login("admin", password);
  await page.navigate("/app/admin/pricing-schedule/new");
  await page.wait("Boolean(document.querySelector('#schedule-name'))", "schedule creation form");
  await page.fill("#schedule-name", "Browser saved pricing schedule");
  await page.fill("#rule-name-0", "Every day");
  // Fault only the following detail GET, after the command and its SUCCESS result.
  // Native post-commit publication failures are also covered by pricing_http.rs.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.executescript("""CREATE TRIGGER browser_pricing_catalog_fault AFTER INSERT ON operation_audit WHEN NEW.operation_kind='PRICING_SCHEDULE_CREATE' BEGIN
UPDATE pricing_schedule SET name=' INVALID_RUNTIME_NAME ' WHERE id=NEW.target_id; END;"""); c.close()`);
  const before = page.requests.length;
  await page.click("button", messages.pricingSchedulePage.create);
  await page.wait("/\\/pricing-schedule\\/\\d+\\/edit$/.test(location.pathname)", "committed schedule keeps its saved edit identity");
  await page.wait("Boolean(document.querySelector('[role=alert]'))", "following detail GET fails while the saved edit identity remains");
  await delay(300);
  const record = operationRecord(app, "PRICING_SCHEDULE_CREATE");
  const saved = {id: record.target_id, versionCount: database(app.dbPath, "import sqlite3,json,sys;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT COUNT(*) FROM pricing_schedule_version WHERE schedule_id=?',(sys.argv[2],)).fetchone()[0]));c.close()", [record.target_id])};
  assert.equal(Object.hasOwn(record.detail.content, "post_commit_failure"), false, "a later detail GET failure does not rewrite the completed command");
  assert.equal(saved.versionCount, 1);
  assert.equal(record.detail.content.changes.fields.find(field => field.field === "NAME").change.after, "Browser saved pricing schedule");
  assert.equal(page.requests.slice(before).filter(({ url, method }) => method === "POST" && new URL(url).pathname.replace(/\/$/, "") === "/api/admin/pricing-schedule").length, 1);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.execute('DROP TRIGGER browser_pricing_catalog_fault'); c.execute("UPDATE pricing_schedule SET name='Browser saved pricing schedule' WHERE id=?",(int(sys.argv[2]),)); c.commit(); c.close()`, [String(saved.id)]);
  // Exercise the existing saved-receipt recovery URL separately from the successful command.
  await page.navigate(`/app/admin/pricing-schedule/${saved.id}/edit?saved=1`);
  await page.wait("document.querySelector('#schedule-meta-name')?.value === 'Browser saved pricing schedule' || document.body.textContent.includes('Browser saved pricing schedule')", "real saved schedule read-back");
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.pricingSchedulePage.savedSyncFailed)})`, "saved synchronization warning");
  await page.viewport(390, 844);
  await page.screenshot("pricing-audit-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true);
  assert.equal(page.errors.length, 0);
  console.log(JSON.stringify({ result: "passed", chrome: app.version, scheduleRequests: 1, resultRecord: record.result, postCommandReadFailure: true, savedQueryRecoveryView: true, artifactDir: app.artifactDir }));
} catch (error) {
  if (page) await page.screenshot("audit-pricing-failure").catch(() => {});
  console.error(JSON.stringify({ flow: "audit-pricing", artifactDir: app.artifactDir, error: String(error) }));
  throw error;
} finally { await app.close(); }

}
