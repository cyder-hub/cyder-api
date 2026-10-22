#!/usr/bin/env node
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, database, delay, root } from "./helpers/productionConsole.mjs";

const app=await productionConsole();
const messages=JSON.parse(readFileSync(join(root,"front/src/i18n/locales/en/messages.json"),"utf8"));
try {
  const password="User audit browser administrator password 123";
  app.ok(await app.api("POST","/api/auth/bootstrap",{password}),"bootstrap");
  const page=await app.tab();await page.login("admin",password);
  await page.navigate("/app/admin/user");await page.wait("document.body.textContent.includes('Users')","User list");
  await page.click("button",messages.userPage.create);
  await page.wait("Boolean(document.querySelector('#new-username'))","User create");
  await page.wait("Boolean(document.querySelector('#new-balance'))","configured currency");
  await page.fill("#new-username","browser_audited_user");await page.fill("#new-nickname","Browser saved User");
  // Only mutable fixture governance metadata is made unreadable, after the
  // actual business + audit transaction. Financial and credential facts stay exact.
  database(app.dbPath,String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.executescript("""CREATE TABLE browser_user_policy_restore AS SELECT * FROM user_admission_policy WHERE 0; CREATE TRIGGER browser_user_saved_fault AFTER INSERT ON operation_audit_stage WHEN NEW.sequence=0 AND (SELECT operation_kind FROM operation_audit WHERE id=NEW.operation_id)='USER_CREATE' BEGIN INSERT INTO browser_user_policy_restore SELECT * FROM user_admission_policy WHERE user_id=(SELECT json_extract(root_payload,'$.target.id') FROM operation_audit WHERE id=NEW.operation_id); DELETE FROM user_admission_policy WHERE user_id=(SELECT json_extract(root_payload,'$.target.id') FROM operation_audit WHERE id=NEW.operation_id); END;"""); c.close()`);
  const before=page.requests.length;
  await page.eval("document.querySelector('#create-user-form').dispatchEvent(new Event('submit',{bubbles:true,cancelable:true}))");
  await page.wait("Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))","one-use create approval");
  await page.fill("[data-modal-layer=system] input[type=password]",password);
  await page.click("[data-modal-layer=system] button",messages.managerReauth.confirm);
  await page.wait("/\\/user\\/\\d+$/.test(location.pathname)","saved User stable detail identity");
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.userPage.savedReadFailed)})`,"saved state remains explicit when read-back fails");
  await delay(200);
  const saved=database(app.dbPath,String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]); a=c.execute("SELECT id,root_payload FROM operation_audit WHERE operation_kind='USER_CREATE'").fetchall(); assert len(a)==1
oid,payload=a[0]; root=json.loads(payload); uid=root['target']['id']; print(json.dumps({'id':uid,'root':root,'phases':[r[0] for r in c.execute('SELECT phase FROM operation_audit_stage WHERE operation_id=? ORDER BY sequence',(oid,))],'userCount':c.execute("SELECT COUNT(*) FROM users WHERE username='browser_audited_user'").fetchone()[0]})); c.close()`);
  assert.deepEqual(saved.phases,["COMMITTED","COMMITTED_SYNC_FAILED"]);assert.equal(saved.userCount,1);
  assert.ok(!JSON.stringify(saved.root).includes("Browser saved User"));
  assert.equal(page.requests.slice(before).filter(({url,method})=>method==="POST"&&new URL(url).pathname.replace(/\/$/,"")==="/api/admin/user").length,1);
  assert.equal(await page.eval("Boolean(document.querySelector('#issued-user-password'))"),false);
  database(app.dbPath,String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);c.execute('DROP TRIGGER browser_user_saved_fault');assert c.execute('SELECT count(*) FROM browser_user_policy_restore').fetchone()[0]==1;c.execute('INSERT INTO user_admission_policy SELECT * FROM browser_user_policy_restore');c.execute('DROP TABLE browser_user_policy_restore');c.commit();c.close()`,[String(saved.id)]);
  await page.navigate(`/app/admin/user/${saved.id}?saved=1&created=1`);
  await page.wait("document.querySelector('#detail-nickname')?.value==='Browser saved User'","actual saved User read-back");
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.userPage.createdSaved)})`,"lost one-time password directs an explicit reset");
  await page.fill("#detail-nickname","Browser updated User");
  const updateBefore=page.requests.length;await page.click("button",messages.userPage.save);
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.userPage.userEnabledSaved)})`,"updated User saved");
  assert.equal(page.requests.slice(updateBefore).filter(({url,method})=>method==="PUT"&&new URL(url).pathname===`/api/admin/user/${saved.id}`).length,1);
  await page.viewport(390,844);await page.screenshot("user-audit-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"),true);
  assert.equal(page.errors.length,0);
  console.log(JSON.stringify({result:"passed",chrome:app.version,createRequests:1,updateRequests:1,stages:saved.phases,artifactDir:app.artifactDir}));
} finally {await app.close();}
