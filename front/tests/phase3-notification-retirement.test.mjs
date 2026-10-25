import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { RouteName } from "../src/router/route-names.ts";
import { mayEnterManagementRoute, mayPerformUserOperation } from "../src/router/management-permissions.ts";
import { OPERATION_KINDS, TARGET_KINDS } from "../src/services/types/operationAudit.ts";
import { operationLabel, operationChangeRows, knownChanges, operationTargetLocation, parseAuditRoute } from "../src/pages/operation-audit/operationAuditPresentation.ts";

const read = path => readFileSync(new URL(path, import.meta.url), "utf8");
const subject = role => ({ user_id: 1, username: "synthetic", nickname: "", is_enabled: true, role });

test("retired destinations and permission are closed for all identities while shared reads remain", () => {
  const routes = read("../src/router/index.ts");
  assert.doesNotMatch(routes, /pages\/operations|path: "notifications"|\/operations\/events/);
  assert.match(routes, /name: RouteName\.NotFound/);
  for (const name of ["OperationsSettings", "OperationsEvents", "OperationsEventDetail"]) {
    assert.equal(Object.hasOwn(RouteName, name), false);
    for (const role of ["admin", "manager", "user"]) assert.equal(mayEnterManagementRoute(subject(role), true, name), false);
  }
  for (const role of ["admin", "manager", "user"]) {
    assert.equal(mayPerformUserOperation(subject(role), "OPERATIONS_EVENT_MANAGE"), false);
    for (const destination of [RouteName.Dashboard, RouteName.UsageStatistics, RouteName.Record, RouteName.OperationAudit]) {
      assert.equal(mayEnterManagementRoute(subject(role), true, destination), role !== "user");
    }
  }
  for (const path of ["../src/pages/operations", "../src/services/operations.ts", "../src/services/types/operations.ts"]) assert.equal(existsSync(new URL(path, import.meta.url)), false);
});

test("audit payloads cannot restore retired labels, links, filters or rendered details", () => {
  const retired = ["NOTIFICATION_SETTINGS_UPDATE", "NOTIFICATION_TEST", "OPERATIONS_EVENT_SILENCE", "OPERATIONS_EVENT_UNSILENCE", "OPERATIONS_EVENT_RESEND"];
  for (const kind of retired) {
    assert.equal(OPERATION_KINDS.includes(kind), false);
    assert.equal(parseAuditRoute({ kind }).filters.kind, undefined);
  }
  for (const kind of ["NOTIFICATION_SETTINGS", "OPERATIONS_EVENT"]) {
    assert.equal(TARGET_KINDS.includes(kind), false);
    assert.equal(operationTargetLocation({ target: { kind, id: "1" }, reference: { kind: "ROOT" }, available: true, name: null, href: "/app/admin/operations/events/1" }, subject("admin")), null);
    assert.equal(operationLabel("targets", kind, key => key), "operationAudit.unavailable");
    assert.equal(knownChanges({ kind, webhook_enabled: true, secret_changed: true }), null);
    assert.deepEqual(operationChangeRows({ fields: [{ field: kind, change: { before: null, after: "secret-canary" } }] }, [], key => key, "en"), []);
  }
  for (const locale of ["en", "zh"]) {
    const messages = JSON.parse(read(`../src/i18n/locales/${locale}/messages.json`));
    assert.equal(Object.hasOwn(messages, "operationsSettings"), false);
    assert.equal(Object.hasOwn(messages, "operationsEvents"), false);
    assert.ok(Object.keys(messages.operationsStatistics).length > 0);
  }
});

test("frontend supervision IDs exactly match the retained backend task catalog", () => {
  const dto = read("../src/services/types/dashboard.ts").split("export type SupervisedTaskPolicy")[0];
  const front = [...dto.matchAll(/\| "([a-z_]+)"/g)].map(match => match[1]);
  const rust = read("../../server/src/service/lifecycle/supervision.rs").split("define_task_catalog! {")[1].split("\n}")[0];
  const backend = [...rust.matchAll(/=> \("([a-z_]+)"/g)].map(match => match[1]);
  assert.deepEqual(front, backend);
  assert.equal(front.length, 10);
  assert.ok(front.includes("request_evidence_post_commit"));
  assert.ok(front.includes("performance_log_writer"));
});
