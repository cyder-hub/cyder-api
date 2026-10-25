import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { database, productionConsole, initializeFx, root } from "../helpers/productionConsole.mjs";

export async function runNotificationRetirementSmoke() {
  const app = await productionConsole({ prometheus: true });
  const messages = JSON.parse(readFileSync(join(root, "front/src/i18n/locales/en/messages.json"), "utf8"));
  const report = { result: "pending", production_router: true, chrome: app.version, sections: ["retirement"], checks: [], artifactDir: app.artifactDir };
  const oldPaths = ["/app/admin/settings/notifications", "/app/operations/events", "/app/operations/events/1"];
  const snapshot = () => database(app.dbPath, String.raw`import sqlite3,json,sys,hashlib
c=sqlite3.connect(sys.argv[1]);actual={r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'__diesel_schema_migrations'")};retired=['operations_notification_settings','operations_notification_gate','operations_event','operations_event_stage','operations_notification_admission','operations_notification_outbox','operations_notification_attempt','operation_audit_stage','diagnostic_settings','request_diagnostic_context','request_transform_issue_projection','request_transform_segment_projection'];assert not actual.intersection(retired);assert len(actual)==43;assert c.execute('SELECT count(*) FROM __diesel_schema_migrations').fetchone()[0]==30
preserved=['credit_account','credit_transaction','credit_adjustment_receipt','credit_replenishment_plan','credit_replenishment_plan_version','credit_replenishment_cycle','fx_rate_fact','operation_audit','provider_credential'];print(json.dumps({'schema_tables':len(actual),'steps':30,'retired_absent':sorted(retired),'preserved_hashes':{t:hashlib.sha256(repr(c.execute('SELECT * FROM '+t+' ORDER BY 1').fetchall()).encode()).hexdigest() for t in preserved}}));c.close()`);
  let page;
  try {
    const password = "Notification retirement browser administrator password 123";
    const admin = app.ok(await app.api("POST", "/api/auth/bootstrap", { password }), "bootstrap");
    await initializeFx(app, admin.access_token);
    const approve = async scope => app.ok(await app.api("POST", "/api/auth/reauth", { scope, method: "password", password }, admin.access_token), "approval").approval_ticket;
    const create = async username => app.ok(await app.api("POST", "/api/admin/user", { username, nickname: username, currency_code: "USD", opening_balance_micros: 0, approval_ticket: await approve("user_create") }, admin.access_token), "create account");
    const manager = await create("retirementmanager"), user = await create("retirementuser");
    app.ok(await app.api("POST", `/api/admin/user/${manager.user.id}/role`, { role: "manager", expected_revision: manager.user.revision, expected_credential_revision: manager.user.credential_revision, approval_ticket: await approve("user_role_change") }, admin.access_token), "manager role");
    const login = async (username, password) => app.ok(await app.api("POST", "/api/auth/login/password", { username, password }), "native login").access_token;
    const identities = [
      { role: "admin", username: "admin", password, token: admin.access_token },
      { role: "manager", username: "retirementmanager", password: manager.password, token: await login("retirementmanager", manager.password) },
      { role: "user", username: "retirementuser", password: user.password, token: await login("retirementuser", user.password) },
    ];
    const before = snapshot();
    page = await app.tab();
    for (const identity of identities) {
      await page.login(identity.username, identity.password);
      for (const [width, height] of [[1440, 1000], [390, 844]]) {
        await page.viewport(width, height);
        await page.navigate(identity.role === "user" ? "/app/account" : "/app/admin/dashboard");
        await page.wait(`Boolean(document.querySelector('${identity.role === "user" ? "[data-self-refresh]" : "[data-statistics-refresh]"}'))`, `${identity.role} retained console`);
        assert.equal(await page.eval("Boolean(document.querySelector('a[href^=\"/app/operations/\"],a[href=\"/app/admin/settings/notifications\"]'))"), false);
        if (identity.role !== "user") {
          await page.navigate("/app/admin/settings");
          await page.wait("Boolean(document.querySelector('#model-diagnostics'))", "retained settings");
          assert.equal(await page.eval("Boolean(document.querySelector('[data-notification-settings-entry]'))"), false);
        }
        for (const path of oldPaths) {
          const start = page.requests.length;
          await page.navigate(path);
          await page.wait(`document.querySelector('h1')?.textContent.includes(${JSON.stringify(messages.common.pageNotFound)})`, "generic 404");
          assert.equal(await page.eval("location.pathname"), path, "retired addresses have no redirect");
          assert.equal(page.requests.slice(start).some(request => new URL(request.url).pathname.startsWith("/api/admin/operations/")), false);
          assert.equal(await page.eval("Boolean(document.querySelector('[data-event-detail],#notification-test,[data-notification-settings-entry]'))"), false);
          assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"), true);
        }
        await page.screenshot(`retired-notifications-${identity.role}-${width}`);
      }
      for (const [method, path] of [
        ["GET", "/operations/settings"], ["PUT", "/operations/settings"], ["POST", "/operations/settings/test"],
        ["GET", "/operations/events"], ["GET", "/operations/events/1"],
        ["POST", "/operations/events/1/silence"], ["POST", "/operations/events/1/unsilence"], ["POST", "/operations/events/1/resend"],
        ["GET", "/operations/deliveries"], ["GET", "/operations/deliveries/1"],
      ]) {
        const response = await fetch(`${app.base}/api/admin${path}`, {
          method,
          headers: { Authorization: `Bearer ${identity.token}`, Origin: app.base, "Sec-Fetch-Site": "same-origin", "X-Cyder-Auth": "1" },
        });
        assert.equal(response.status, 404, `${identity.role} ${method} ${path}`);
        assert.equal(await response.text(), "not found");
      }
      if (identity.role === "user") {
        await page.navigate("/app/admin/settings");
        await page.wait("location.pathname==='/app/forbidden'", "ordinary account still denied management");
      }
      report.checks.push(`${identity.role}: desktop/mobile navigation and settings, three old addresses are generic 404 without API or redirect; ten old API operations return 404`);
      await page.navigate("/app/account");
      await page.wait("Boolean(document.querySelector('[data-self-refresh]'))", "return to personal console for logout");
      await page.logout();
    }
    const metrics = await (await fetch(`${app.base}/metrics`)).text();
    assert.equal(metrics.split("\n").filter(line => line.startsWith("cyder_api_supervised_task_state{")).length, 10);
    assert.doesNotMatch(metrics, /^cyder_api_operations_/m);
    assert.doesNotMatch(metrics, /task_id="ops_(event_evaluation|notification_delivery)"/);
    assert.match(metrics, /task_id="request_evidence_post_commit"/);
    assert.deepEqual(snapshot(), before, "browser navigation and retired API probes preserve financial, operation and surviving credential facts; retired schema stays absent");
    assert.equal(page.errors.length, 0);
    report.result = "passed";
    report.checks.push("native metrics expose ten owners and no M13 families; retired schema absent at Current30/43 tables, retained facts unchanged; no browser errors");
    console.log(JSON.stringify(report));
  } finally {
    writeFileSync(join(app.artifactDir, "notification-retirement-report.json"), JSON.stringify(report, null, 2) + "\n", { mode: 0o600 });
    await app.close();
  }
}
