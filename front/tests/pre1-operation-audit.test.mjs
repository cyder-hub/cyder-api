import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { acceptAccountSubject, clearAccountSubject } from "../src/services/accountScope.ts";
import { createOperationAuditState } from "../src/pages/operation-audit/operationAuditState.ts";
import { auditRouteQuery, auditTimeRange, operationLabel, operationSummaryFields, operationTargetLocation, parseAuditRoute, phaseMeaning, targetLabel } from "../src/pages/operation-audit/operationAuditPresentation.ts";
import { OPERATION_KINDS, OPERATION_PHASES, OPERATION_RESULTS, TARGET_KINDS } from "../src/services/types/operationAudit.ts";
import { mayEnterManagementRoute, permittedManagementItems } from "../src/router/management-permissions.ts";
import { RouteName } from "../src/router/route-names.ts";

const en = JSON.parse(readFileSync(new URL("../src/i18n/locales/en/messages.json", import.meta.url), "utf8"));
const zh = JSON.parse(readFileSync(new URL("../src/i18n/locales/zh/messages.json", import.meta.url), "utf8"));
const t = key => key.split(".").reduce((node, part) => node?.[part], en) ?? key;
const subject = (role = "admin", id = 1) => ({ user_id: id, username: "user_named_admin", nickname: "", role, is_enabled: true });
const setup = (role = "admin", id = 1) => { clearAccountSubject(); acceptAccountSubject(subject(role, id)); };
const deferred = () => { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; };
const choices = { actors: [{ user_id: 1, username: "frozen" }], actors_truncated: false, targets: [], targets_truncated: false, kinds: ["PROVIDER_CREATE"], phases: ["COMMITTED"], results: ["COMMITTED"] };
const record = (id = 1) => ({ id, actor: { identity: { user_id: 1, username: "frozen" }, role: "admin" }, kind: "PROVIDER_CREATE", permission: "PROVIDER_MANAGEMENT", boundary: "DATABASE_MUTATION", target: { kind: "PROVIDER", id: 42 }, summary: { kind: "PROVIDER", is_enabled: true, channel: "OPENAI", credential_changed: false, balance_config_changed: false }, occurred_at: 100, revision: 1, links: { parent_operation_id: null, request_id: null }, schema_version: 1, denied: false, stages: [{ operation_id: id, sequence: 0, phase: "COMMITTED", result: "COMMITTED", occurred_at: 100, request_id: null }] });
const page = (id = 1, cursor = null) => ({ items: [record(id)], total: 101, next_cursor: cursor });
const dependencies = (overrides = {}) => ({ list: async () => page(), options: async () => choices, detail: async id => ({ record: record(id), children_count: 0 }), ...overrides });

test("operation audit entry uses fixed enabled roles even when a username says admin", () => {
  for (const role of ["admin", "manager", "user"]) {
    const identity = subject(role);
    assert.equal(mayEnterManagementRoute(identity, true, RouteName.OperationAudit), role !== "user");
    assert.equal(permittedManagementItems([{ name: RouteName.OperationAudit }], identity).length, role === "user" ? 0 : 1);
  }
  assert.equal(mayEnterManagementRoute({ ...subject(), is_enabled: false }, true, RouteName.OperationAudit), false);
});

test("ordinary and disabled accounts issue no operation requests", async () => {
  let count = 0;
  for (const enabled of [true, false]) {
    setup("user"); acceptAccountSubject({ ...subject("user"), is_enabled: enabled });
    const state = createOperationAuditState(dependencies({ list: async () => { count++; return page(); }, options: async () => { count++; return choices; }, detail: async () => { count++; return { record: record(), children_count: 0 }; } }));
    await state.refresh(); await state.openDetail(1); await state.applyFilters({ kind: "USER_CREATE" }); state.dispose();
  }
  assert.equal(count, 0);
});

test("account conversion clears records, choices, detail, filters and cursor state synchronously", async () => {
  setup(); const state = createOperationAuditState(dependencies({ list: async () => page(1, "opaque-next") }), { actor_user_id: 1, kind: "USER_CREATE" });
  await state.refresh(); await state.openDetail(1); await state.nextPage();
  assert.equal(state.pageIndex.value, 1);
  acceptAccountSubject(subject("manager", 1));
  assert.deepEqual(state.filters.value, {}); assert.deepEqual(state.page.value, { items: [], total: 0, next_cursor: null });
  assert.equal(state.options.value.actors.length, 0); assert.equal(state.detail.value, null); assert.equal(state.selectedId.value, null); assert.equal(state.pageIndex.value, 0);
  await state.refresh(); assert.equal(state.page.value.items.length, 0); state.dispose();
});

test("late successes and failures after account switching cannot refill any old page state", async () => {
  setup(); const list = deferred(), options = deferred(), detail = deferred(); const signals = [];
  const state = createOperationAuditState(dependencies({ list: (_q, s) => { signals.push(s); return list.promise; }, options: (_q, s) => { signals.push(s); return options.promise; }, detail: (_id, s) => { signals.push(s); return detail.promise; } }));
  const pending = state.refresh(), pendingDetail = state.openDetail(1);
  acceptAccountSubject(subject("manager", 2)); assert.ok(signals.every(signal => signal.aborted));
  list.resolve(page()); options.resolve(choices); detail.reject(new Error("late detail transport failure"));
  await Promise.all([pending, pendingDetail]);
  assert.equal(state.page.value.items.length, 0); assert.equal(state.options.value.actors.length, 0); assert.equal(state.detail.value, null);
  assert.equal(state.error.value, false); assert.equal(state.detailError.value, false); assert.equal(state.loading.value, false); state.dispose();
});

test("same account token refresh preserves filters and in-flight reads", async () => {
  setup("manager", 2); const response = deferred(); let signal;
  const state = createOperationAuditState(dependencies({ list: (_q, s) => { signal = s; return response.promise; } }), { phase: "COMMITTED" });
  const pending = state.loadList(); acceptAccountSubject({ ...subject("manager", 2), nickname: "new display name" });
  assert.equal(signal.aborted, false); response.resolve(page()); await pending;
  assert.equal(state.page.value.items.length, 1); assert.equal(state.filters.value.phase, "COMMITTED"); state.dispose();
});

test("superseded filter and detail reads do not replace newer results or their loading state", async () => {
  setup(); const first = deferred(), second = deferred(), oldDetail = deferred(), newDetail = deferred(); let lists = 0, details = 0;
  const state = createOperationAuditState(dependencies({ list: () => (++lists === 1 ? first : second).promise, detail: () => (++details === 1 ? oldDetail : newDetail).promise }));
  const a = state.loadList(), b = state.applyFilters({ kind: "MODEL_CREATE" });
  const c = state.openDetail(1), d = state.openDetail(2);
  first.reject(new Error("old failure")); oldDetail.resolve({ record: record(1), children_count: 2 }); await Promise.all([a, c]);
  assert.equal(state.loading.value, true); assert.equal(state.error.value, false); assert.equal(state.detailLoading.value, true); assert.equal(state.detail.value, null);
  second.resolve(page(2)); newDetail.resolve({ record: record(2), children_count: 0 }); await Promise.all([b, d]);
  assert.equal(state.page.value.items[0].id, 2); assert.equal(state.detail.value.record.id, 2); state.dispose();
});

test("cursor navigation uses returned opaque cursors and filters restart at the first page", async () => {
  setup(); const queries = [], scopes = [];
  const state = createOperationAuditState(dependencies({ list: async q => { queries.push(q); return page(queries.length, queries.length < 3 ? `cursor-${queries.length}` : null); }, options: async q => { scopes.push(q); return choices; } }), { from_ms: 100, to_ms: 200, kind: "PROVIDER_CREATE" });
  await state.refresh(); await state.nextPage(); await state.nextPage(); assert.equal(state.canNext.value, false);
  await state.previousPage(); assert.equal(queries.at(-1).cursor, "cursor-1");
  await state.applyFilters({ from_ms: 300, kind: "MODEL_CREATE" });
  assert.equal(queries.at(-1).cursor, undefined); assert.equal(queries.at(-1).limit, 50); assert.equal(state.pageIndex.value, 0);
  assert.deepEqual(scopes.at(-1), { from_ms: 300, to_ms: undefined, parent_operation_id: undefined, request_id: undefined }); state.dispose();
});

test("empty and failed reads clear old records and can be retried without changing business state", async () => {
  setup(); let mode = "success";
  const state = createOperationAuditState(dependencies({ list: async () => { if (mode === "fail") throw new Error("private internal text"); return mode === "empty" ? { items: [], total: 0, next_cursor: null } : page(); }, options: async () => { if (mode === "fail") throw new Error("private"); return choices; } }));
  await state.refresh(); mode = "fail"; await state.refresh();
  assert.equal(state.page.value.items.length, 0); assert.equal(state.error.value, true); assert.equal(state.options.value.actors.length, 0); assert.equal(state.optionsError.value, true);
  mode = "empty"; await state.refresh(); assert.equal(state.error.value, false); assert.equal(state.page.value.total, 0); assert.equal(state.canNext.value, false); state.dispose();
});

test("closing or disposing the page prevents late detail and list callbacks", async () => {
  setup(); const detail = deferred(), list = deferred();
  const state = createOperationAuditState(dependencies({ detail: () => detail.promise, list: () => list.promise }));
  const a = state.openDetail(1), b = state.loadList(); state.closeDetail(); state.dispose();
  detail.resolve({ record: record(), children_count: 0 }); list.resolve(page()); await Promise.all([a, b]);
  assert.equal(state.detail.value, null); assert.equal(state.page.value.items.length, 0); assert.equal(state.loading.value, false);
});

test("closed operation enums and stage meanings have labels in both locales", () => {
  for (const locale of [en, zh]) {
    for (const [category, values] of [["kinds", OPERATION_KINDS], ["targets", [...TARGET_KINDS, "UNRESOLVED"]], ["phases", OPERATION_PHASES], ["results", OPERATION_RESULTS], ["meanings", OPERATION_PHASES]]) {
      for (const value of values) assert.equal(typeof locale.operationAudit[category][value], "string", `${category}.${value}`);
    }
  }
  assert.equal(operationLabel("kinds", "SECRET_CUSTOM_TEXT", t), en.operationAudit.unavailable);
  assert.equal(phaseMeaning("future_phase", t), en.operationAudit.unavailable);
  assert.match(phaseMeaning("COMMITTED", t), /Runtime publication is recorded separately/);
  assert.match(phaseMeaning("COMMITTED_SYNC_FAILED", t), /database change is saved/i);
  assert.match(phaseMeaning("READ_STARTED", t), /Completion has not been recorded/);
  assert.match(phaseMeaning("READ_COMPLETED", t), /does not prove client delivery/);
  assert.match(phaseMeaning("UNKNOWN", t), /does not replay/);
});

test("safe summaries retain exact large monetary and FX values and omit injected secret fields", () => {
  const wallet = operationSummaryFields({ kind: "WALLET", operation_id: "ignored", operation: "DEDUCT", requested_amount_picos: "9223372036854775807", amount_picos: "-9223372036854775807", currency: "USD", api_key: "never-render", reason: "never-render" }, t, "en-US");
  assert.equal(wallet.find(field => field.label === "Applied change").value, "USD -9223372.036854775807");
  assert.ok(!JSON.stringify(wallet).includes("never-render"));
  const provider = operationSummaryFields({ ...record().summary, channel: "UNKNOWN_FUTURE_CHANNEL" }, t, "en-US");
  assert.equal(provider.find(field => field.label === "Channel").value, en.operationAudit.unavailable);
  const fx = operationSummaryFields({ kind: "FX", base_currency: "USD", quote_currency: "CNY", rate_numerator: "9223372036854775807", rate_denominator: "9223372036854775806", automatic_enabled: null }, t, "en-US");
  assert.equal(fx.find(field => field.label === "Exact rate").value, "9223372036854775807 / 9223372036854775806");
  assert.deepEqual(operationSummaryFields({ kind: "EXECUTION", body: "never-render" }, t, "en-US"), []);
});

test("resource links follow current route permissions and SELF ownership", () => {
  const user = { ...record(), permission: "USER_MANAGEMENT", target: { kind: "USER", id: 2 } };
  assert.equal(operationTargetLocation(user, subject("manager", 2)), null);
  assert.deepEqual(operationTargetLocation(user, subject()), { name: RouteName.UserDetail, params: { id: 2 } });
  const self = { ...user, permission: "SELF_PASSWORD" };
  assert.deepEqual(operationTargetLocation(self, subject("manager", 2)), { name: RouteName.AccountProfile });
  assert.equal(operationTargetLocation(self, { ...subject("manager", 2), is_enabled: false }), null);
  assert.equal(operationTargetLocation(self, subject("manager", 3)), null);
  assert.deepEqual(operationTargetLocation(record(), subject("manager", 2)), { name: RouteName.ProviderEdit, params: { id: 42 } });
  assert.equal(operationTargetLocation(record(), subject("user")), null);
  assert.equal(operationTargetLocation({ ...record(), target: { kind: "UNRESOLVED", target_kind: "PROVIDER", requested_id: 42 } }, subject()), null);
  assert.deepEqual(operationTargetLocation({ ...user, kind: "USER_GROUP_MEMBERS_REPLACE", permission: "GROUP_MANAGEMENT" }, subject("manager", 2)), { name: RouteName.UserGroups });
});

test("shared route filters use absolute ranges and reject malformed identities and unclosed enums", () => {
  const input = { from_ms: 100, to_ms: 200, actor_user_id: 2, kind: "MODEL_CREATE", parent_operation_id: 123, request_id: "df166ad4-d43d-4ae5-a0f9-a88edb7d494e" };
  assert.deepEqual(parseAuditRoute(auditRouteQuery(input, 42)), { filters: input, selectedId: 42 });
  assert.deepEqual(parseAuditRoute({ kind: "secret", actor_user_id: "9007199254740993", target: "https://secret", operation_id: "-1", request_id: "not-uuid", from_ms: "200", to_ms: "100" }), { filters: {}, selectedId: undefined });
  assert.equal(auditTimeRange("bad-date", ""), null); assert.equal(auditTimeRange("2026-10-03T12:00", "2026-10-03T11:00"), null);
  assert.deepEqual(auditTimeRange("", ""), { from_ms: undefined, to_ms: undefined });
  assert.equal(auditTimeRange("2026-10-03T11:00", "2026-10-03T12:00").to_ms - auditTimeRange("2026-10-03T11:00", "2026-10-03T12:00").from_ms, 3_600_000);
});


test("wallet and plan histories keep old identities while current targets link by User", () => {
  for (const kind of ["USER_WALLET", "USER_PLAN"]) {
    for (const id of [undefined, 902]) {
      const target = { kind, user_id: 42, ...(id === undefined ? {} : { id }) };
      const label = targetLabel(target, t);
      assert.ok(label.includes("#42"));
      assert.equal(label.includes("#902"), id !== undefined);
      assert.ok(!label.includes("undefined"));
      const item = { ...record(), permission: "WALLET_MANAGEMENT", target };
      assert.deepEqual(operationTargetLocation(item, subject()), { name: RouteName.UserDetail, params: { id: 42 } });
      assert.equal(operationTargetLocation(item, subject("manager")), null);
    }
  }
  const oldFx = operationSummaryFields({ kind: "FX", base_currency: "EUR", quote_currency: "JPY", rate_numerator: "161", rate_denominator: "1", automatic_enabled: null }, t, "en-US");
  assert.ok(oldFx.some(field => field.value === "EUR"));
  assert.ok(oldFx.some(field => field.value === "JPY"));
  const cleared = { ...record(), target: { kind: "REQUEST_ARTIFACT", request_id: "df166ad4-d43d-4ae5-a0f9-a88edb7d494e", artifact_kind: "UPSTREAM_RESPONSE" } };
  assert.deepEqual(operationTargetLocation(cleared, subject("manager")), { name: RouteName.Record, query: { request_id: cleared.target.request_id, record_tab: "overview" } });
});
