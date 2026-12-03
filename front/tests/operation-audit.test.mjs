import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { acceptAccountSubject, clearAccountSubject } from "../src/services/accountScope.ts";
import { createOperationAuditState } from "../src/pages/operation-audit/operationAuditState.ts";
import { associationLabel, auditRouteQuery, auditTimeRange, batchCountLabel, FIELD_KEYS, SET_KEYS, financialRows, appliedChanges, operationChangeRows, operationLabel, operationSetRows, operationTargetLocation, parseAuditRoute, resultMeaning, targetFilterLabel, targetLabel, versionRows } from "../src/pages/operation-audit/operationAuditPresentation.ts";
import { OPERATION_KINDS, OPERATION_RESULTS, TARGET_KINDS, ITEM_OUTCOMES, FAILURE_REASONS, UNKNOWN_REASONS, POST_COMMIT_FAILURES, LIFECYCLE_CHANGES, SECRET_FIELDS, SECRET_ACTIONS, isAuditEntityId } from "../src/services/types/operationAudit.ts";
import { mayEnterManagementRoute, permittedManagementItems } from "../src/router/management-permissions.ts";
import { RouteName } from "../src/router/route-names.ts";
const en = JSON.parse(readFileSync(new URL("../src/i18n/locales/en/messages.json", import.meta.url), "utf8"));
const zh = JSON.parse(readFileSync(new URL("../src/i18n/locales/zh/messages.json", import.meta.url), "utf8"));
const t = (key, values = {}) => { let text = key.split(".").reduce((node, part) => node?.[part], en) ?? key; for (const [key, value] of Object.entries(values)) text = text.replaceAll(`{${key}}`, String(value)); return text; };
const subject = (role = "admin", id = 1) => ({ user_id: id, username: "user_named_admin", nickname: "", role, is_enabled: true });
const setup = (role = "admin", id = 1) => { clearAccountSubject(); acceptAccountSubject(subject(role, id)); };
const deferred = () => { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; };
const association = (kind = "PROVIDER", id = "42", overrides = {}) => ({ target: { kind, id }, reference: { kind: "ROOT" }, name: "Current name", available: true, href: `/app/admin/provider/${id}`, ...overrides });
const choices = { actors: [{ user_id: "1", username: "Current operator" }], actors_truncated: false, targets: [], targets_truncated: false, kinds: ["PROVIDER_CREATE"], results: ["SUCCESS"] };
const record = (id = "1") => ({ id: String(id), occurred_at: 100, actor_user_id: "1", actor_username: "Current operator", operation_kind: "PROVIDER_CREATE", result: "SUCCESS", target_kind: "PROVIDER", target_id: "42", target: association(), batch_counts: null, post_commit_failure_count: 0 });
const detailPage = (id = "1") => ({ record: { ...record(id), detail_json: { content: { kind: "APPLIED", changes: { fields: [{ field: "NAME", change: { before: "before", after: "after" } }] } } } }, associations: [] });
const page = (id = "1", cursor = null) => ({ items: [record(id)], total: 101, next_cursor: cursor });
const dependencies = (overrides = {}) => ({ list: async () => page(), options: async () => choices, detail: async id => detailPage(id), ...overrides });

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
    const state = createOperationAuditState(dependencies({ list: async () => { count++; return page(); }, options: async () => { count++; return choices; }, detail: async () => { count++; return detailPage(); } }));
    await state.refresh(); await state.openDetail("1"); await state.applyFilters({ kind: "USER_CREATE" }); state.dispose();
  }
  assert.equal(count, 0);
});

test("account conversion clears records, choices, detail, filters and cursor state synchronously", async () => {
  setup(); const state = createOperationAuditState(dependencies({ list: async () => page(1, "opaque-next") }), { actor_user_id: "1", kind: "USER_CREATE" });
  await state.refresh(); await state.openDetail("1"); await state.nextPage();
  assert.equal(state.pageIndex.value, 1);
  acceptAccountSubject(subject("manager", 1));
  assert.deepEqual(state.filters.value, {}); assert.deepEqual(state.page.value, { items: [], total: 0, next_cursor: null });
  assert.equal(state.options.value.actors.length, 0); assert.equal(state.detail.value, null); assert.equal(state.selectedId.value, null); assert.equal(state.pageIndex.value, 0);
  await state.refresh(); assert.equal(state.page.value.items.length, 0); state.dispose();
});

test("late successes and failures after account switching cannot refill any old page state", async () => {
  setup(); const list = deferred(), options = deferred(), detail = deferred(); const signals = [];
  const state = createOperationAuditState(dependencies({ list: (_q, s) => { signals.push(s); return list.promise; }, options: (_q, s) => { signals.push(s); return options.promise; }, detail: (_id, s) => { signals.push(s); return detail.promise; } }));
  const pending = state.refresh(), pendingDetail = state.openDetail("1");
  acceptAccountSubject(subject("manager", 2)); assert.ok(signals.every(signal => signal.aborted));
  list.resolve(page()); options.resolve(choices); detail.reject(new Error("late detail transport failure"));
  await Promise.all([pending, pendingDetail]);
  assert.equal(state.page.value.items.length, 0); assert.equal(state.options.value.actors.length, 0); assert.equal(state.detail.value, null);
  assert.equal(state.error.value, false); assert.equal(state.detailError.value, false); assert.equal(state.loading.value, false); state.dispose();
});

test("same account token refresh preserves filters and in-flight reads", async () => {
  setup("manager", 2); const response = deferred(); let signal;
  const state = createOperationAuditState(dependencies({ list: (_q, s) => { signal = s; return response.promise; } }), { result: "SUCCESS" });
  const pending = state.loadList(); acceptAccountSubject({ ...subject("manager", 2), nickname: "new display name" });
  assert.equal(signal.aborted, false); response.resolve(page()); await pending;
  assert.equal(state.page.value.items.length, 1); assert.equal(state.filters.value.result, "SUCCESS"); state.dispose();
});

test("superseded filter and detail reads do not replace newer results or their loading state", async () => {
  setup(); const first = deferred(), second = deferred(), oldDetail = deferred(), newDetail = deferred(); let lists = 0, details = 0;
  const state = createOperationAuditState(dependencies({ list: () => (++lists === 1 ? first : second).promise, detail: () => (++details === 1 ? oldDetail : newDetail).promise }));
  const a = state.loadList(), b = state.applyFilters({ kind: "MODEL_CREATE" });
  const c = state.openDetail("1"), d = state.openDetail("2");
  first.reject(new Error("old failure")); oldDetail.resolve(detailPage("1")); await Promise.all([a, c]);
  assert.equal(state.loading.value, true); assert.equal(state.error.value, false); assert.equal(state.detailLoading.value, true); assert.equal(state.detail.value, null);
  second.resolve(page(2)); newDetail.resolve(detailPage("2")); await Promise.all([b, d]);
  assert.equal(state.page.value.items[0].id, "2"); assert.equal(state.detail.value.record.id, "2"); state.dispose();
});

test("cursor navigation uses returned opaque cursors and filters restart at the first page", async () => {
  setup(); const queries = [], scopes = [];
  const state = createOperationAuditState(dependencies({ list: async q => { queries.push(q); return page(queries.length, queries.length < 3 ? `cursor-${queries.length}` : null); }, options: async q => { scopes.push(q); return choices; } }), { from_ms: 100, to_ms: 200, kind: "PROVIDER_CREATE" });
  await state.refresh(); await state.nextPage(); await state.nextPage(); assert.equal(state.canNext.value, false);
  await state.previousPage(); assert.equal(queries.at(-1).cursor, "cursor-1");
  await state.applyFilters({ from_ms: 300, kind: "MODEL_CREATE" });
  assert.equal(queries.at(-1).cursor, undefined); assert.equal(queries.at(-1).limit, 50); assert.equal(state.pageIndex.value, 0);
  assert.deepEqual(scopes.at(-1), { from_ms: 300, kind: "MODEL_CREATE" }); state.dispose();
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
  const a = state.openDetail("1"), b = state.loadList(); state.closeDetail(); state.dispose();
  detail.resolve(detailPage()); list.resolve(page()); await Promise.all([a, b]);
  assert.equal(state.detail.value, null); assert.equal(state.page.value.items.length, 0); assert.equal(state.loading.value, false);
});


test("closed result categories and selected changes have labels in both locales", () => {
  const groups = { kinds: OPERATION_KINDS, targets: TARGET_KINDS, results: OPERATION_RESULTS, meanings: OPERATION_RESULTS, outcomes: ITEM_OUTCOMES, failures: FAILURE_REASONS, unknown: UNKNOWN_REASONS, postCommit: POST_COMMIT_FAILURES, lifecycle: LIFECYCLE_CHANGES, secretFields: SECRET_FIELDS, secretActions: SECRET_ACTIONS, fields: FIELD_KEYS, sets: SET_KEYS };
  for (const locale of [en, zh]) for (const [category, values] of Object.entries(groups)) for (const value of values) assert.equal(typeof locale.operationAudit[category][value], "string", `${category}.${value}`);
  assert.equal(operationLabel("kinds", "SECRET_CUSTOM_TEXT", t), en.operationAudit.unavailable);
  assert.equal(resultMeaning("future-result", t), en.operationAudit.unavailable);
  for (const obsolete of ["phases", "stages", "parent", "children", "artifacts"]) assert.equal(en.operationAudit[obsolete], undefined);
  assert.ok(OPERATION_KINDS.includes("USER_PLAN_ENABLE"));
  for (const excluded of ["PROVIDER_CHECK", "ARTIFACT_READ", "SELF_PASSWORD_CHANGE", "MODEL_BATCH_COMMAND", "FX_REFRESH"]) assert.ok(!OPERATION_KINDS.includes(excluded));
});

test("result labels distinguish all Noop, partial, unknown and applied post-commit failures", () => {
  assert.match(batchCountLabel({ modified: 0, noop: 7, failed: 0, unknown: 0 }, t), /Confirmed changes 0.*Unchanged 7/);
  assert.match(batchCountLabel({ modified: 1, noop: 1, failed: 1, unknown: 1 }, t), /Confirmed changes 1.*Unchanged 1.*Failed 1.*Unknown 1/);
  assert.doesNotMatch(batchCountLabel({ modified: 0, noop: 7, failed: 0, unknown: 0 }, t), /Failed|Unknown/);
  assert.match(resultMeaning("PARTIAL", t), /including unchanged/);
  assert.match(resultMeaning("UNKNOWN", t), /not counted as confirmed changes/);
  assert.match(operationLabel("postCommit", "CACHE_SYNCHRONIZATION_FAILED", t), /Changes saved/);
  assert.equal(appliedChanges({ kind: "APPLIED", changes: { fields: [] } }).fields.length, 0);
  assert.equal(appliedChanges({ kind: "SECRET_RELEASED" }), null);
  assert.equal(appliedChanges({ kind: "UNKNOWN", reason: "COMMIT_UNCONFIRMED" }), null);
});

test("selected old/new fields, lifecycle and secret actions omit injected secret or DTO properties", () => {
  const changes = { fields: [
    { field: "NAME", change: { before: "Old name", after: "New name" }, api_key: "never-render" },
    { field: "ENABLED", change: { before: true, after: false } },
    { field: "KEY_EXPIRES_AT", change: { before: 0, after: null } },
    { field: "DESCRIPTION_EDITED", description: "never-render" },
    { field: "PASSWORD_RAW", change: { before: "never-render", after: "never-render" } },
  ], lifecycle: ["SESSIONS_INVALIDATED"], secrets: [{ field: "USER_PASSWORD", action: "REPLACED", password: "never-render" }], password: "never-render" };
  const rows = operationChangeRows(changes, [], t, "en-US");
  assert.deepEqual(rows[0], { label: "Name", before: "Old name", after: "New name" });
  assert.deepEqual(rows[1], { label: "Enabled", before: "Yes", after: "No" });
  assert.equal(rows[2].after, "None"); assert.ok(rows[2].before.includes("1970"));
  assert.ok(rows.some(row => row.value === "Browser sessions invalidated"));
  assert.ok(rows.some(row => row.label === "Password" && row.value === "Replaced"));
  assert.ok(!JSON.stringify(rows).includes("never-render"));
});

test("set changes select only capabilities, Group IDs and explicit rule targets", () => {
  const values = [association("USER_GROUP", "7", { name: "Current Group", href: "/app/admin/user-groups" })];
  const rows = operationSetRows({ sets: [
    { field: "MODEL_CAPABILITIES", change: { added: ["CONVERSATION"], removed: ["future-capability"] } },
    { field: "USER_GROUPS", change: { added: ["7"], removed: ["8"] } },
    { field: "GROUP_RULES", change: { added: [{ effect: "DENY", target: { kind: "PHYSICAL_MODEL", id: "10" } }], removed: [] } },
    { field: "RAW_HEADERS", change: { added: ["never-render"], removed: [] } },
  ] }, values, t);
  assert.equal(rows.length, 3); assert.deepEqual(rows[0].added, ["Conversation"]); assert.deepEqual(rows[0].removed, ["Unavailable"]);
  assert.ok(rows[1].added[0].includes("Current Group")); assert.ok(rows[1].removed[0].includes("#8") && rows[1].removed[0].includes("Unavailable"));
  assert.ok(rows[2].added[0].includes("Deny") && rows[2].added[0].includes("#10")); assert.ok(!JSON.stringify(rows).includes("never-render"));
});

test("versions resolve exact ID, owner and billing scene without current-name fallback", () => {
  const target = { kind: "PHYSICAL_MODEL", id: "10" }, kind = { kind: "PHYSICAL_MODEL" };
  const values = [association("PHYSICAL_MODEL", "10", { name: "Current renamed model" }), association("PHYSICAL_MODEL", "10", { reference: { kind: "VERSION", version_kind: kind, id: "11" }, name: "Exact historical name", href: null }), association("PHYSICAL_MODEL", "99", { reference: { kind: "VERSION", version_kind: kind, id: "12" }, name: "Wrong owner", href: null }), association("PHYSICAL_MODEL", "10", { reference: { kind: "VERSION", version_kind: { kind: "MODEL_BILLING_PROFILE", scene: "EMBEDDING" }, id: "31" }, name: null, href: null })];
  const rows = versionRows(target, [{ change: "ADVANCED", version_kind: kind, before: "12", after: "11" }, { change: "RETAINED", version_kind: { kind: "MODEL_BILLING_PROFILE", scene: "CONVERSATION" }, id: "31" }], values, t);
  assert.equal(rows[0].before, "#12 · Unavailable"); assert.equal(rows[0].after, "#11 · Exact historical name"); assert.equal(rows[1].value, "#31 · Unavailable");
  assert.ok(!JSON.stringify(rows).includes("Current renamed") && !JSON.stringify(rows).includes("Wrong owner"));
});

test("financial references retain exact IDs and unavailable markers without copied amounts or notes", () => {
  const id = "9223372036854775807", target = { kind: "USER_WALLET", id: "7" };
  const ref = { kind: "WALLET_ADJUSTMENT", adjustment_receipt_id: "00000000-0000-4000-8000-000000000111", transaction_id: id, amount_picos: "never-render", reason: "never-render" };
  const rows = financialRows([ref], t, target, []);
  assert.equal(rows[1].value, `#${id} · Unavailable`); assert.ok(rows[0].value.includes(ref.adjustment_receipt_id)); assert.ok(!JSON.stringify(rows).includes("never-render"));
  assert.equal(financialRows([{ kind: "MANUAL_FX", fact_id: id }], t)[0].value, `#${id}`);
  assert.deepEqual(financialRows([{ kind: "PLAN_GRANT", cycle_id: id, transaction_id: id }], t).map(row => row.value), [`#${id}`, `#${id}`]);
});

test("resource links require current permission, resolved availability and an exact fixed root route", () => {
  const user = association("USER", "2", { href: "/app/admin/user/2" });
  assert.equal(operationTargetLocation(user, subject("manager", 2)), null);
  assert.equal(operationTargetLocation(user, subject()), "/admin/user/2");
  assert.equal(operationTargetLocation(association(), subject("manager")), "/admin/provider/42");
  for (const identity of [subject("user"), { ...subject(), is_enabled: false }, null]) assert.equal(operationTargetLocation(association(), identity), null);
  for (const href of ["https://attacker.invalid/", "/app/admin/user/2", "//attacker.invalid/app/admin/provider/42", "javascript:alert(1)", "/app/admin/provider/43", "/app/admin/provider/42?secret=x", "/app/admin/provider/42#credentials", "/app/admin/provider/edit/42"]) assert.equal(operationTargetLocation(association("PROVIDER", "42", { href }), subject()), null);
  for (const [kind, anchor] of [["PROVIDER_CREDENTIAL", "credentials"], ["REQUEST_PATCH", "request-patch"]]) {
    for (const role of ["admin", "manager"]) {
      assert.equal(operationTargetLocation(association(kind, "42", { href: `/app/admin/provider/7#${anchor}` }), subject(role)), `/admin/provider/7#${anchor}`);
      for (const href of [`https://evil.invalid/app/admin/provider/7#${anchor}`, `//evil.invalid/app/admin/provider/7#${anchor}`, "javascript:alert(1)", `/app/admin/provider/0#${anchor}`, `/app/admin/provider/01#${anchor}`, `/app/admin/provider/9223372036854775808#${anchor}`, `/app/admin/provider/7?x=1#${anchor}`, `/app/admin/provider/7#${anchor}-evil`, "/app/admin/provider/7#models", "/app/admin/provider/7", "/app/admin/provider/edit/7", `/app/admin/provider/7#${anchor}\n`]) {
        assert.equal(operationTargetLocation(association(kind, "42", { href }), subject(role)), null, href);
      }
      assert.equal(operationTargetLocation(association(kind, "42", { href: `/app/admin/provider/7#${anchor}`, available: false }), subject(role)), null);
    }
    assert.equal(operationTargetLocation(association(kind, "42", { href: `/app/admin/provider/7#${anchor}` }), subject("user")), null);
  }
  assert.equal(operationTargetLocation(association("PROVIDER", "42", { available: false }), subject()), null);
  assert.equal(operationTargetLocation(association("PROVIDER", "42", { reference: { kind: "VERSION", version_kind: { kind: "PROVIDER" }, id: "11" } }), subject()), null);
  assert.equal(operationTargetLocation(association("USER_KEY", "50", { href: "/app/admin/user/7" }), subject("manager")), null);
  assert.equal(operationTargetLocation(association("USER_KEY", "50", { href: "/app/admin/user/7" }), subject()), "/admin/user/7");
  assert.ok(associationLabel(association("USER", "7", { available: false, name: "must-not-be-used", href: null }), t).includes("#7 · Unavailable"));
});

test("route and request identities preserve signed-i64 decimal strings above JavaScript precision", async () => {
  const max = "9223372036854775807", unsafeNumber = "9007199254740993";
  assert.ok(isAuditEntityId(max) && isAuditEntityId(unsafeNumber));
  for (const invalid of [1, "0", "-1", "01", "1e3", "9223372036854775808", "never-render"]) assert.equal(isAuditEntityId(invalid), false);
  const filters = { from_ms: 100, to_ms: 200, actor_user_id: unsafeNumber, kind: "MODEL_CREATE", result: "UNKNOWN" };
  assert.deepEqual(parseAuditRoute(auditRouteQuery(filters, max)), { filters, selectedId: max });
  assert.deepEqual(parseAuditRoute({ phase: "COMMITTED", parent_operation_id: "1", request_id: "ignored", actor_role: "admin", kind: "PROVIDER_CHECK", target: "https://secret", operation_id: "01" }), { filters: {}, selectedId: undefined });
  setup(); let requested; const state = createOperationAuditState(dependencies({ detail: async id => { requested = id; return detailPage(id); } })); await state.openDetail(max); assert.equal(requested, max); assert.equal(state.detail.value.record.id, max); state.dispose();
  assert.equal(auditTimeRange("bad-date", ""), null); assert.equal(auditTimeRange("2026-10-03T12:00", "2026-10-03T11:00"), null); assert.deepEqual(auditTimeRange("", ""), { from_ms: undefined, to_ms: undefined });
  assert.equal(auditTimeRange("2026-10-03T11:00", "2026-10-03T12:00").to_ms - auditTimeRange("2026-10-03T11:00", "2026-10-03T12:00").from_ms, 3_600_000);
});

test("an active target filter stays identifiable with empty options and never displays encoded or retired payloads", () => {
  const encoded = Buffer.from(JSON.stringify({ kind: "PHYSICAL_MODEL", id: "9223372036854775807" })).toString("base64url");
  assert.equal(targetFilterLabel(encoded, [], t), "Physical model #9223372036854775807");
  const value = association("PHYSICAL_MODEL", "9223372036854775807", { name: "Current model", href: null });
  assert.ok(targetFilterLabel(encoded, [{ value: encoded, association: value }], t).includes("Current model"));
  for (const bad of [{ kind: "PHYSICAL_MODEL", id: 42 }, { kind: "USER_WALLET", user_id: "7", id: "8" }, { kind: "FX", id: "8" }, { kind: "OPERATIONS_EVENT", id: "1" }]) {
    assert.equal(targetFilterLabel(Buffer.from(JSON.stringify(bad)).toString("base64url"), [], t), "Unavailable");
  }
});


test("native audit batch kinds expose only confirmed applied changes and keep UNKNOWN separate", () => {
  const changes = { lifecycle: ["CREATED"] };
  assert.equal(appliedChanges({ kind: "APPLIED", changes }), changes);
  for (const kind of ["NOOP", "FAILED", "UNKNOWN", "SECRET_RELEASED"]) {
    assert.equal(appliedChanges({ kind, reason: "RESULT_UNAVAILABLE", known_changes: { secrets: [{ field: "USER_KEY", action: "SET" }] } }), null);
  }
  assert.equal(appliedChanges({ outcome: "APPLIED", changes }), null);
  const content = { kind: "BATCH", items: [
    { target: { kind: "PHYSICAL_MODEL", id: "9223372036854775807" }, outcome: { kind: "APPLIED", changes } },
    { target: { kind: "PHYSICAL_MODEL", id: null }, unresolved_public_name: "planned-name", outcome: { kind: "UNKNOWN", reason: "COMMIT_UNCONFIRMED" } },
  ] };
  assert.equal(appliedChanges(content.items[0].outcome), changes);
  assert.equal(appliedChanges(content.items[1].outcome), null);
  assert.equal(content.items[1].unresolved_public_name, "planned-name");
});

test("audit adjustment factors use exact three-place permille over the full native range", () => {
  for (const [factor, expected] of [[0,"0×"],[1,"0.001×"],[875,"0.875×"],[1000,"1×"],[1001,"1.001×"],[1000000,"1,000×"]]) {
    const [row] = operationChangeRows({ fields: [{ field: "ADJUSTMENT_FACTOR_PERMILLE", change: { before: null, after: factor } }] }, [], t, "en-US");
    assert.equal(row.before, "None"); assert.equal(row.after, expected);
  }
  for (const factor of [-1,0.5,1000001,Infinity,NaN]) {
    const [row] = operationChangeRows({ fields: [{ field: "ADJUSTMENT_FACTOR_PERMILLE", change: { before: 1000, after: factor } }] }, [], t, "en-US");
    assert.equal(row.after,"Unavailable");
  }
});

test("plan grants require both exact cycle and transaction IDs while adjustment receipts may have no transaction", () => {
  const id = "9223372036854775807";
  const rows = financialRows([{kind:"PLAN_GRANT",cycle_id:"9007199254740993",transaction_id:id}],t);
  assert.deepEqual(rows.map(row=>row.value),["#9007199254740993",`#${id}`]);
  for (const transaction_id of [null,undefined,"0","01",id+"0"]) {
    assert.deepEqual(financialRows([{kind:"PLAN_GRANT",cycle_id:"1",transaction_id}],t).map(row=>row.value),["Unavailable"]);
  }
  assert.equal(financialRows([{kind:"WALLET_ADJUSTMENT",adjustment_receipt_id:"00000000-0000-4000-8000-000000000111",transaction_id:null}],t).length,1);
});

test("historical diagnostic settings keep their audit label and have no settings link", () => {
  const historical = association("DIAGNOSTIC_SETTINGS", null, { href: "/app/admin/settings#model-diagnostics" });
  assert.equal(operationTargetLocation(historical, subject()), null);
  assert.match(associationLabel(historical, key => key), /DIAGNOSTIC_SETTINGS/);
});
