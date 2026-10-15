#!/usr/bin/env node
// Built UI, actual product router, disposable Current SQLite and three roles.
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, wait, database } from "./helpers/productionConsole.mjs";

const env = await productionConsole();
const { api, ok } = env;
const report = { task: 28, passed: false, production_router: true, checks: [], viewports: [[1440, 1000], [390, 844]] };
let tab;
try {
  const adminPassword = "Phase1 browser administrator password 123";
  const admin = ok(await api("POST", "/api/auth/bootstrap", { password: adminPassword }), "bootstrap");
  const access = admin.access_token;
  const approve = async scope => ok(await api("POST", "/api/auth/reauth", { scope, method: "password", password: adminPassword }, access), scope).approval_ticket;
  const createUser = async username => ok(await api("POST", "/api/admin/user", { username, nickname: username, currency_code: "USD", opening_balance_micros: 0, approval_ticket: await approve("user_create") }, access), "create User");
  const alice = await createUser("phase1alice"), manager = await createUser("phase1manager");
  ok(await api("POST", `/api/admin/user/${manager.user.id}/role`, { role: "manager", expected_revision: manager.user.revision, expected_credential_revision: manager.user.credential_revision, approval_ticket: await approve("user_role_change") }, access), "manager role");
  const login = async (username, password) => ok(await api("POST", "/api/auth/login/password", { username, password }), "password login");
  const actors = [{ name: "admin", password: adminPassword, role: "admin", access }, { name: "phase1manager", password: manager.password, role: "manager", access: (await login("phase1manager", manager.password)).access_token }, { name: "phase1alice", password: alice.password, role: "user", access: (await login("phase1alice", alice.password)).access_token }];
  const groups = [];
  for (const name of ["Phase1 A", "Phase1 B", "Phase1 C"]) groups.push(ok(await api("POST", "/api/admin/user-groups", { name, default_action: "DENY", rules: [], is_enabled: true }, access), "create group").state);
  const memberPath = `/api/admin/user/${alice.user.id}/groups`;
  ok(await api("PATCH", memberPath, { add_group_ids: [groups[0].id], remove_group_ids: [] }, access), "initial membership");
  const keys = [];
  for (let i = 0; i < 2; i++) keys.push(ok(await api("POST", "/api/me/keys", { name: "Same label", description: null, expires_at: null }, actors[2].access), "duplicate Key label").key);
  assert.notEqual(keys[0].id, keys[1].id); assert.notEqual(keys[0].key_mask, keys[1].key_mask);
  assert.equal(database(env.dbPath, "import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT COUNT(*) FROM __diesel_schema_migrations').fetchone()[0]))"), 28);

  tab = await env.tab(); await tab.viewport(1440, 1000); await tab.login("admin", adminPassword);
  await tab.navigate(`/app/admin/user/${alice.user.id}`);
  await tab.wait("Boolean(document.querySelector('#detail-nickname'))", "User editor");
  const serverUser = ok(await api("PUT", `/api/admin/user/${alice.user.id}`, { expected_revision: alice.user.revision, expected_policy_revision: alice.user.policy_revision, nickname: "Server nickname", is_enabled: true, rate_limit_rpm: 17, max_concurrent_requests: 4 }, access), "concurrent identity and admission update");
  await tab.fill("#detail-nickname", "Draft nickname"); await tab.fill("#detail-rpm", "99");
  await tab.click("button", "Save");
  await tab.wait("document.querySelector('[data-user-edit-conflict]')?.textContent.includes('Server nickname')", "conflict current state");
  assert.equal(await tab.eval("document.querySelector('#detail-nickname').value"), "Draft nickname");
  assert.equal(await tab.eval("document.querySelector('#detail-rpm').value"), "99");
  assert.match(await tab.eval("document.querySelector('[data-user-edit-conflict]').textContent"), /17.*4/);
  await tab.click("button", "Save");
  await wait(async () => ok(await api("GET", `/api/admin/user/${alice.user.id}`, undefined, access), "saved User").nickname === "Draft nickname", "explicit retry");
  const saved = ok(await api("GET", `/api/admin/user/${alice.user.id}`, undefined, access), "read two revisions");
  assert.equal(saved.revision, serverUser.revision + 1); assert.equal(saved.policy_revision, serverUser.policy_revision + 1);
  assert.equal(saved.rate_limit_rpm, 99);
  report.checks.push("actual User 400/1101 CAS reloads both independent revisions, shows current values and preserves draft; explicit retry succeeds");

  await tab.click("button", "Edit groups");
  await tab.wait(`Boolean(document.querySelector('#member-group-${groups[1].id}'))`, "membership drawer");
  await tab.click(`#member-group-${groups[1].id}`);
  ok(await api("PATCH", memberPath, { add_group_ids: [groups[2].id], remove_group_ids: [] }, access), "concurrent membership addition");
  await tab.click("[data-slot=drawer-content] button", "Save groups");
  await tab.click("[role=alertdialog] button", "Save groups");
  await wait(async () => ok(await api("GET", memberPath, undefined, access), "final membership").group_ids.length === 3, "delta preserves concurrent membership");
  report.checks.push("actual browser delta preserves another editor's addition");
  await tab.screenshot("phase1-user-conflict-and-membership");
  await tab.logout();

  for (const actor of actors) {
    const start = tab.requests.length;
    await tab.login(actor.name, actor.password);
    await tab.navigate("/app/account/keys");
    await tab.wait("Boolean(document.querySelector('[data-self-keys]'))", "own Keys for every role");
    if (actor.role === "user") {
      for (const key of keys) assert.equal(await tab.eval(`document.body.innerText.includes(${JSON.stringify(key.key_mask)})`), true);
      assert.equal(await tab.eval("document.querySelectorAll('[data-self-keys] article').length >= 2 || document.body.innerText.includes('Same label')"), true);
    }
    if (actor.role === "manager") {
      await tab.navigate("/app/admin/user-groups");
      await tab.wait("Boolean(document.querySelector('#group-member'))", "manager six-field selector");
      const selector = ok(await api("GET", "/api/admin/user-groups/users", undefined, actor.access), "six-field selector");
      for (const row of selector.items) assert.deepEqual(Object.keys(row).sort(), ["group_ids", "is_enabled", "nickname", "role", "user_id", "username"]);
      assert.equal((await api("GET", `/api/admin/user/${alice.user.id}`, undefined, actor.access)).status, 403);
      assert.equal((await api("GET", `/api/admin/user/${alice.user.id}/keys`, undefined, actor.access)).status, 403);
      await tab.select("#group-member", "Draft nickname · phase1alice · User");
      await tab.wait("document.body.innerText.includes('Group membership')", "narrow member editing");
      assert.equal(await tab.eval("Boolean(document.querySelector('#user-key-policy'))"), false);
    }
    if (actor.role !== "admin") {
      await tab.navigate("/app/admin/user");
      await tab.wait("location.pathname === '/app/forbidden'", "forbidden User route is closed");
      const ownCalls = tab.requests.slice(start).filter(item => new URL(item.url).pathname.startsWith("/api/admin/user"));
      assert.equal(ownCalls.some(item => /^\/api\/admin\/user(?:\/\d+)?$|\/keys/.test(new URL(item.url).pathname)), false);
    }
    await tab.viewport(390, 844); await tab.navigate("/app/account/keys");
    await tab.wait("Boolean(document.querySelector('[data-self-keys]'))", "mobile own Keys");
    assert.equal(await tab.eval("document.documentElement.scrollWidth <= innerWidth"), true);
    await tab.screenshot(`phase1-${actor.role}-keys-mobile`);
    await tab.viewport(1440, 1000); await tab.logout();
  }
  assert.deepEqual(tab.errors, []);
  report.checks.push("admin/manager/user actual sessions and personal Key views", "duplicate names distinguished by current readonly masks", "manager uses six-field selector and receives 403 for User/Key reads", "browser guards issue no forbidden User/Key calls", "390px layouts have no page overflow");
  report.passed = true;
} catch (error) {
  if (tab) { report.failure_url = await tab.eval("location.pathname").catch(() => null); await tab.screenshot("phase1-task28-failure").catch(() => {}); }
  throw error;
} finally {
  writeFileSync(join(env.artifactDir, "phase1-task28-report.json"), JSON.stringify(report, null, 2));
  await env.close();
  console.log(JSON.stringify({ ...report, artifacts: env.artifactDir }));
}
