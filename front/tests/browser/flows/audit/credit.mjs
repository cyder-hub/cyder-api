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
  const password = "Key wallet browser administrator password 123";
  const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap");
  const approval = app.ok(await app.api("POST", "/api/auth/reauth", { scope: "user_create", method: "password", password }, admin.access_token), "create approval");
  const created = app.ok(await app.api("POST", "/api/admin/user", { username: "browser_key_wallet", nickname: "Browser wallet owner", currency_code: "USD", opening_balance_micros: 0, approval_ticket: approval.approval_ticket }, admin.access_token), "create User");
  const uid = created.user.id;
  const policy = database(app.dbPath,"import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT * FROM user_admission_policy WHERE user_id=?',(int(sys.argv[2]),)).fetchone()));c.close()",[String(uid)]);
  page = await app.tab(); await page.login("admin", password);
  await page.navigate(`/app/admin/user/${uid}`);
  await page.wait("Boolean(document.querySelector('#detail-nickname'))", "User detail");
  // Remove only disposable admission metadata after the actual receipt is written;
  // restore its exact six fields after verifying the committed response.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); uid=int(sys.argv[2]); c.executescript(f"CREATE TRIGGER browser_wallet_fault AFTER INSERT ON credit_adjustment_receipt WHEN NEW.user_id={uid} BEGIN DELETE FROM user_admission_policy WHERE user_id={uid}; END;"); c.close()`, [String(uid)]);
  await page.click("button", messages.userPage.adjustWallet);
  await page.wait("Boolean(document.querySelector('#wallet-amount'))", "wallet adjustment");
  await page.fill("#wallet-amount", "0.00001"); await page.fill("#wallet-reason", "Private browser wallet reason");
  const before = page.requests.length;
  await page.eval("document.querySelector('#wallet-adjust-form').dispatchEvent(new Event('submit',{bubbles:true,cancelable:true}))");
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.userPage.childSavedReadFailed)})`, "saved wallet and failed read-back");
  await delay(150);
  await page.wait("!document.querySelector('#wallet-amount')", "committed wallet form closes after its transition");
  assert.equal(page.requests.slice(before).filter(({ method, url }) => method === "POST" && new URL(url).pathname === `/api/admin/user/${uid}/wallet/adjustments`).length, 1);
  const wallet = operationRecord(app, "USER_WALLET_ADJUST");
  assert.equal(wallet.target_id, String(uid));
  assert.equal(wallet.detail.content.post_commit_failure, "RESULT_READ_FAILED");
  const reference = wallet.detail.content.changes.financial[0];
  assert.equal(reference.kind, "WALLET_ADJUSTMENT");
  assert.equal(database(app.dbPath, String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]);uid=int(sys.argv[2]);receipt=c.execute('SELECT r.operation_id,t.id FROM credit_adjustment_receipt r JOIN credit_transaction t ON t.adjustment_operation_id=r.operation_id WHERE r.user_id=?',(uid,)).fetchall(); assert len(receipt)==1; assert receipt[0][0]==sys.argv[3]; assert str(receipt[0][1])==sys.argv[4]; print(json.dumps(c.execute('SELECT amount_picos FROM credit_transaction WHERE id=?',(receipt[0][1],)).fetchone()[0]));c.close()`, [String(uid), reference.adjustment_receipt_id, reference.transaction_id]), 10_000_000);
  assert.ok(!JSON.stringify(wallet).includes("Private browser"));
  database(app.dbPath, String.raw`import sqlite3,sys,json
c=sqlite3.connect(sys.argv[1]); c.execute('DROP TRIGGER browser_wallet_fault'); c.execute('INSERT INTO user_admission_policy VALUES(?,?,?,?,?,?)',json.loads(sys.argv[2])); c.commit(); c.close()`, [JSON.stringify(policy)]);
  await page.click("button", messages.userPage.checkAgain);
  await page.wait(`!document.body.textContent.includes(${JSON.stringify(messages.userPage.childSavedReadFailed)})`, "actual wallet read-back");
  // Native plan publication succeeds; the following User read fails. Keep its
  // truthful synchronized audit and prove the client retains the saved result without replay.
  database(app.dbPath, String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]); uid=int(sys.argv[2]); c.executescript(f"CREATE TRIGGER browser_plan_fault AFTER INSERT ON credit_replenishment_plan_version WHEN NEW.user_id={uid} BEGIN DELETE FROM user_admission_policy WHERE user_id={uid}; END;"); c.close()`, [String(uid)]);
  await page.click("button", messages.userPage.createPlan);
  await page.wait("Boolean(document.querySelector('#user-plan-grant'))", "plan form");
  await page.fill("#user-plan-grant", "0.00001"); await page.fill("#user-plan-cap", "1");
  const planBefore = page.requests.length;
  await page.eval("document.querySelector('#user-plan-form').dispatchEvent(new Event('submit',{bubbles:true,cancelable:true}))");
  await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.userPage.childSavedReadFailed)})`, "saved plan and failed read-back");
  const plan = operationRecord(app, "USER_PLAN_REPLACE");
  assert.equal(plan.target_id, String(uid));
  assert.equal(Object.hasOwn(plan.detail.content, "post_commit_failure"), false);
  assert.equal(plan.detail.content.changes.versions.length, 1);
  assert.equal(page.requests.slice(planBefore).filter(({ method, url }) => method === "PUT" && new URL(url).pathname === `/api/admin/user/${uid}/plan`).length, 1);
  database(app.dbPath, String.raw`import sqlite3,sys,json
c=sqlite3.connect(sys.argv[1]); c.execute('DROP TRIGGER browser_plan_fault'); c.execute('INSERT INTO user_admission_policy VALUES(?,?,?,?,?,?)',json.loads(sys.argv[2])); c.commit(); c.close()`, [JSON.stringify(policy)]);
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
  await page.wait("!document.querySelector('[role=dialog]')", "acknowledged secret dialog has closed");
  await page.viewport(390, 844); await page.screenshot("key-wallet-audit-mobile");
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true); assert.equal(page.errors.length, 0);
  console.log(JSON.stringify({ result: "passed", chrome: app.version, walletRequests: 1, planRequests: 1, keyRequests: 1, walletResult: wallet.result, planResult: plan.result, artifactDir: app.artifactDir }));
} catch (error) {
  if (page) await page.screenshot("audit-credit-failure").catch(() => {});
  console.error(JSON.stringify({ flow: "audit-credit", artifactDir: app.artifactDir, error: String(error) }));
  throw error;
} finally { await app.close(); }

}
