#!/usr/bin/env node
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, database, delay, root } from "./helpers/productionConsole.mjs";

const app = await productionConsole();
const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
try {
  const password = "Key wallet browser administrator password 123";
  const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap");
  const approval = app.ok(await app.api("POST", "/api/auth/reauth", { scope: "user_create", method: "password", password }, admin.access_token), "create approval");
  const created = app.ok(await app.api("POST", "/api/admin/user", { username: "browser_key_wallet", nickname: "Browser wallet owner", currency_code: "USD", opening_balance_micros: 0, approval_ticket: approval.approval_ticket }, admin.access_token), "create User");
  const uid = created.user.id, account = created.user.wallet.account_id;
  const page = await app.tab(); await page.login("admin", password);
  await page.navigate(`/app/admin/user/${uid}`);
  await page.wait("Boolean(document.querySelector('#detail-nickname'))", "User detail");
  // Change only mutable fixture governance metadata after the real receipt is written.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); uid=int(sys.argv[2]); account=int(sys.argv[3]); c.executescript(f"CREATE TRIGGER browser_wallet_fault AFTER INSERT ON credit_adjustment_receipt WHEN NEW.credit_account_id={account} BEGIN UPDATE users SET rate_limit_rpm=2147483648 WHERE id={uid}; END;"); c.close()`, [String(uid), String(account)]);
  await page.click("button", messages.userPage.adjustWallet);
  await page.wait("Boolean(document.querySelector('#wallet-amount'))", "wallet adjustment");
  await page.fill("#wallet-amount", "0.00001"); await page.fill("#wallet-reason", "Private browser wallet reason");
  const before = page.requests.length;
  await page.eval("document.querySelector('#wallet-adjust-form').dispatchEvent(new Event('submit',{bubbles:true,cancelable:true}))");
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.userPage.childSavedReadFailed.replace("{id}", String(account)))})`, "saved wallet and failed read-back");
  await delay(150);
  await page.wait("!document.querySelector('#wallet-amount')", "committed wallet form closes after its transition");
  assert.equal(page.requests.slice(before).filter(({ method, url }) => method === "POST" && new URL(url).pathname === `/api/admin/user/${uid}/wallet/adjustments`).length, 1);
  const wallet = database(app.dbPath, String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]); uid=int(sys.argv[2]); rows=c.execute("SELECT id,root_payload FROM operation_audit WHERE operation_kind='USER_WALLET_ADJUST'").fetchall(); assert len(rows)==1; oid,payload=rows[0]; root=json.loads(payload); print(json.dumps({'root':root,'phases':[r[0] for r in c.execute('SELECT phase FROM operation_audit_stage WHERE operation_id=? ORDER BY sequence',(oid,))],'receipts':c.execute('SELECT COUNT(*) FROM credit_adjustment_receipt WHERE credit_account_id=?',(root['target']['id'],)).fetchone()[0]})); c.close()`, [String(uid)]);
  assert.deepEqual(wallet.phases, ["COMMITTED", "COMMITTED_SYNC_FAILED"]); assert.equal(wallet.receipts, 1); assert.equal(wallet.root.summary.amount_picos, 10_000_000);
  assert.ok(!JSON.stringify(wallet.root).includes("Private browser"));
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.execute('DROP TRIGGER browser_wallet_fault'); c.execute('UPDATE users SET rate_limit_rpm=NULL WHERE id=?',(int(sys.argv[2]),)); c.commit(); c.close()`, [String(uid)]);
  await page.click("button", messages.userPage.checkAgain);
  await page.wait(`!document.body.textContent.includes(${JSON.stringify(messages.userPage.childSavedReadFailed.replace("{id}", String(account)))})`, "actual wallet read-back");
  // The existing plan form also handles a real saved result without replay.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); uid=int(sys.argv[2]); account=int(sys.argv[3]); c.executescript(f"CREATE TRIGGER browser_plan_fault AFTER INSERT ON credit_replenishment_plan_version WHEN (SELECT credit_account_id FROM credit_replenishment_plan WHERE id=NEW.plan_id)={account} BEGIN UPDATE users SET rate_limit_rpm=2147483648 WHERE id={uid}; END;"); c.close()`, [String(uid), String(account)]);
  await page.click("button", messages.userPage.createPlan);
  await page.wait("Boolean(document.querySelector('#user-plan-grant'))", "plan form");
  await page.fill("#user-plan-grant", "0.00001"); await page.fill("#user-plan-cap", "1");
  const planBefore = page.requests.length;
  await page.eval("document.querySelector('#user-plan-form').dispatchEvent(new Event('submit',{bubbles:true,cancelable:true}))");
  await page.wait(`document.body.textContent.includes('Command saved for resource') && document.body.textContent.includes('current state could not be read')`, "saved plan and failed read-back");
  const plan = database(app.dbPath, String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]); rows=c.execute("SELECT id,root_payload FROM operation_audit WHERE operation_kind='USER_PLAN_REPLACE'").fetchall(); assert len(rows)==1; oid,payload=rows[0]; root=json.loads(payload); print(json.dumps({'root':root,'phases':[r[0] for r in c.execute('SELECT phase FROM operation_audit_stage WHERE operation_id=? ORDER BY sequence',(oid,))]})); c.close()`);
  assert.deepEqual(plan.phases, ["COMMITTED", "COMMITTED_SYNC_FAILED"]);
  assert.equal(page.requests.slice(planBefore).filter(({ method, url }) => method === "PUT" && new URL(url).pathname === `/api/admin/user/${uid}/plan`).length, 1);
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); c.execute('DROP TRIGGER browser_plan_fault'); c.execute('UPDATE users SET rate_limit_rpm=NULL WHERE id=?',(int(sys.argv[2]),)); c.commit(); c.close()`, [String(uid)]);
  await page.click("button", messages.userPage.checkAgain);
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.userPage.editPlan)})`, "actual plan read-back");
  await page.click("button", messages.userPage.issueKey);
  await page.wait("Boolean(document.querySelector('#user-key-name'))", "Key issue form");
  await page.fill("#user-key-name", "Browser audited Key"); const keyBefore = page.requests.length;
  await page.eval("document.querySelector('#user-key-form').dispatchEvent(new Event('submit',{bubbles:true,cancelable:true}))");
  await page.wait("Boolean(document.querySelector('[data-modal-layer=system] input[type=password]'))", "Key approval");
  await page.fill("[data-modal-layer=system] input[type=password]", password); await page.click("[data-modal-layer=system] button", messages.managerReauth.confirm);
  await page.wait("document.body.textContent.includes('Browser audited Key') && !document.querySelector('#user-key-name')", "Key result");
  assert.equal(page.requests.slice(keyBefore).filter(({ method, url }) => method === "POST" && new URL(url).pathname === `/api/admin/user/${uid}/keys`).length, 1);
  await page.click("button", messages.userPage.secretAcknowledge);
  await page.viewport(390, 844); await page.screenshot("key-wallet-audit-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true); assert.equal(page.errors.length, 0);
  console.log(JSON.stringify({ result: "passed", chrome: app.version, walletRequests: 1, planRequests: 1, keyRequests: 1, walletStages: wallet.phases, planStages: plan.phases, artifactDir: app.artifactDir }));
} finally { await app.close(); }
