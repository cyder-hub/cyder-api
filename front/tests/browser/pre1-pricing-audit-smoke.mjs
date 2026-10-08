#!/usr/bin/env node
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, database, delay, root } from "./helpers/productionConsole.mjs";

const app = await productionConsole();
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
try {
  const password = "pricing audit browser administrator password";
  app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap admin");
  const page = await app.tab();
  await page.login("admin", password);
  await page.navigate("/app/admin/pricing-schedule/new");
  await page.wait("Boolean(document.querySelector('#schedule-name-key'))", "schedule creation form");
  await page.fill("#schedule-name-key", "browser-audited-schedule");
  await page.fill("#schedule-name", "Browser saved pricing schedule");
  await page.fill("#rule-name-0", "Every day");
  // Corrupt only mutable fixture metadata after the real atomic commit. The
  // existing immutable schedule version and all financial facts are preserved.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.executescript("""CREATE TRIGGER browser_pricing_catalog_fault AFTER INSERT ON operation_audit_stage WHEN NEW.sequence=0 AND NEW.phase='COMMITTED' AND (SELECT operation_kind FROM operation_audit WHERE id=NEW.operation_id)='PRICING_SCHEDULE_CREATE' BEGIN
UPDATE pricing_schedule SET name_key='INVALID_RUNTIME_KEY' WHERE id=(SELECT json_extract(root_payload,'$.target.id') FROM operation_audit WHERE id=NEW.operation_id); END;"""); c.close()`);
  const before = page.requests.length;
  await page.click("button", messages.pricingSchedulePage.create);
  await page.wait("/\\/pricing-schedule\\/\\d+\\/edit$/.test(location.pathname)", "committed schedule keeps its saved edit identity");
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.pricingSchedulePage.savedReadFailed)})`, "saved state is explicit even if read-back fails");
  await delay(300);
  const saved = database(app.dbPath, String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]); rows=c.execute("SELECT id,root_payload FROM operation_audit WHERE operation_kind='PRICING_SCHEDULE_CREATE'").fetchall(); assert len(rows)==1
a=json.loads(rows[0][1]); sid=a['target']['id']; phases=[r[0] for r in c.execute('SELECT phase FROM operation_audit_stage WHERE operation_id=? ORDER BY sequence',(rows[0][0],))]
print(json.dumps({'id':sid,'root':a,'phases':phases,'versionCount':c.execute('SELECT COUNT(*) FROM pricing_schedule_version WHERE schedule_id=?',(sid,)).fetchone()[0]})); c.close()`);
  assert.deepEqual(saved.phases, ["COMMITTED", "COMMITTED_SYNC_FAILED"]);
  assert.equal(saved.versionCount, 1);
  assert.ok(!JSON.stringify(saved.root).includes("Browser saved pricing schedule"));
  assert.equal(page.requests.slice(before).filter(({ url, method }) => method === "POST" && new URL(url).pathname.replace(/\/$/, "") === "/api/admin/pricing-schedule").length, 1);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.execute('DROP TRIGGER browser_pricing_catalog_fault'); c.execute("UPDATE pricing_schedule SET name_key='browser-audited-schedule' WHERE id=?",(int(sys.argv[2]),)); c.commit(); c.close()`, [String(saved.id)]);
  await page.navigate(`/app/admin/pricing-schedule/${saved.id}/edit?saved=1`);
  await page.wait("document.querySelector('#schedule-meta-name')?.value === 'Browser saved pricing schedule' || document.body.textContent.includes('Browser saved pricing schedule')", "real saved schedule read-back");
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.pricingSchedulePage.savedSyncFailed)})`, "saved synchronization warning");
  await page.viewport(390, 844);
  await page.screenshot("pricing-audit-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true);
  assert.equal(page.errors.length, 0);
  console.log(JSON.stringify({ result: "passed", chrome: app.version, scheduleRequests: 1, stages: saved.phases, artifactDir: app.artifactDir }));
} finally { await app.close(); }
