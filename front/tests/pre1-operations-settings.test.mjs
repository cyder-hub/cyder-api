import test from "node:test";
import assert from "node:assert/strict";
import { acceptAccountSubject, clearAccountSubject, currentAccountSubject } from "../src/services/accountScope.ts";
import { createOperationsSettingsState, operationsSettingsDraft, operationsSettingsPayload } from "../src/pages/operations/operationsSettingsState.ts";
import { retiredOperationsRule, defaultOperationsParameters, operationsIdentity, operationsParameterFields, operationsRuleKey, setOperationsParameter, validOperationsRule, validOperationsRules } from "../src/pages/operations/operationsRules.ts";
import { OPERATIONS_COST_GAPS, OPERATIONS_OWNERS, OPERATIONS_RULES, OPERATIONS_SUPPRESSIONS } from "../src/services/types/operations.ts";
import { mayEnterManagementRoute } from "../src/router/management-permissions.ts";
import { RouteName } from "../src/router/route-names.ts";
import { createProtectedManagerRequestGate, ManagerAuthorizationRequiredError } from "../src/services/httpAuthRefresh.ts";
import { readFileSync } from "node:fs";

const subject = (role = "admin", id = 1) => ({ user_id: id, username: "name_is_not_authority", nickname: "", role, is_enabled: true });
const setup = (role = "admin") => { clearAccountSubject(); acceptAccountSubject(subject(role)); };
const settings = (revision = 1) => ({ revision, webhook: { enabled: false, endpoint_configured: false, signing_key_configured: false }, smtp: null, rules: [], updated_at_ms: 1 });
const deps = (overrides = {}) => ({ subject: currentAccountSubject, get: async () => settings(), update: async () => settings(2), test: async input => ({ request_id: input.request_id, settings_revision: input.expected_revision, replayed: false, admissions: [{ notification_id: "9223372036854775000", queued: true, reason: null }] }), requestId: () => "10001", ...overrides });
const deferred = () => { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; };
const failure = (status, code, symbol, data) => ({ response: { status, data: { code, symbol, data } } });

test("manager, user and disabled identities issue no notification setting requests", async () => {
  let calls = 0;
  for (const role of ["manager", "user", "admin"]) {
    setup(role); if (role === "admin") acceptAccountSubject({ ...subject(), is_enabled: false });
    const state = createOperationsSettingsState(deps({ get: async () => { calls++; return settings(); }, update: async () => { calls++; return settings(); }, test: async () => { calls++; throw new Error(); } }));
    await state.load(); await state.save(); await state.sendTest(); assert.equal(state.canWrite.value, false); state.dispose();
  }
  assert.equal(calls, 0);
});
test("saving sends one CAS write, clears replacement drafts and does not send a test", async () => {
  setup(); let writes = 0, tests = 0, sent;
  const state = createOperationsSettingsState(deps({ update: async payload => { writes++; sent = payload; return { ...settings(2), webhook: { enabled: true, endpoint_configured: true, signing_key_configured: true } }; }, test: async () => { tests++; } }));
  await state.load(); state.draft.value.webhook_enabled = true;
  state.draft.value.secrets.webhook_url = { action: "REPLACE", value: "https://example.invalid/private-token" };
  state.draft.value.secrets.webhook_signing_key = { action: "REPLACE", value: "a".repeat(32) };
  await state.save(); await state.save();
  assert.equal(writes, 1); assert.equal(tests, 0); assert.equal(sent.expected_revision, 1); assert.equal(sent.smtp, null);
  assert.equal(state.settings.value.revision, 2); assert.equal(state.dirty.value, false);
  assert.ok(Object.values(state.draft.value.secrets).every(value => value.action === "KEEP" && value.value === "")); state.dispose();
});
test("empty KEEP and CLEAR never send a leftover replacement value", () => {
  const current = settings(), draft = operationsSettingsDraft(current);
  draft.secrets.webhook_url = { action: "KEEP", value: "discard-secret" };
  draft.secrets.smtp_password = { action: "CLEAR", value: "discard-secret" };
  const payload = operationsSettingsPayload(current, draft);
  assert.deepEqual(payload.webhook_url, { action: "KEEP" }); assert.deepEqual(payload.smtp_password, { action: "CLEAR" });
  assert.doesNotMatch(JSON.stringify(payload), /discard-secret/);
});
test("invalid channel inputs and duplicate or excessive mailboxes cause no write", async () => {
  setup(); let writes = 0; const state = createOperationsSettingsState(deps({ update: async () => { writes++; return settings(2); } }));
  await state.load(); state.draft.value.webhook_enabled = true; await state.save(); assert.equal(state.error.value, "invalidInput");
  state.draft.value.webhook_enabled = false; state.draft.value.smtp_present = true;
  state.draft.value.smtp = { enabled: false, host: "localhost", port: 465, security: "SMTPS", sender: "sender@example.invalid", recipients: "a@EXAMPLE.invalid\na@example.invalid" };
  await state.save(); assert.equal(state.error.value, "invalidInput");
  state.draft.value.smtp.recipients = Array.from({ length: 21 }, (_, i) => `a${i}@example.invalid`).join("\n"); await state.save();
  assert.equal(writes, 0); state.dispose();
});
test("HTTPS restrictions, key byte lengths and explicit secret clearing follow the saved contract", () => {
  const current = settings(), draft = operationsSettingsDraft(current);
  for (const value of ["http://example.invalid", "https://name:secret@example.invalid", "https://example.invalid/#fragment", "https://example.invalid/has space"]) {
    draft.secrets.webhook_url = { action: "REPLACE", value }; assert.equal(operationsSettingsPayload(current, draft), null);
  }
  draft.secrets.webhook_url = { action: "CLEAR", value: "" };
  draft.secrets.webhook_signing_key = { action: "REPLACE", value: "short" }; assert.equal(operationsSettingsPayload(current, draft), null);
  draft.secrets.webhook_signing_key = { action: "REPLACE", value: "a".repeat(32) }; assert.ok(operationsSettingsPayload(current, draft));
});
test("a conflict blocks another write until an explicit read and clears pending secrets", async () => {
  setup(); let writes = 0, reads = 0;
  const state = createOperationsSettingsState(deps({ get: async () => { reads++; return settings(reads); }, update: async () => { writes++; throw failure(409, 1750, "OPERATIONS_REVISION_CONFLICT"); } }));
  await state.load(); state.draft.value.secrets.webhook_url = { action: "REPLACE", value: "https://example.invalid/private" };
  await state.save(); await state.save(); assert.equal(writes, 1); assert.equal(state.blocked.value, true); assert.equal(state.error.value, "conflict"); assert.equal(state.draft.value.secrets.webhook_url.value, "");
  await state.load(); assert.equal(reads, 2); assert.equal(writes, 1); assert.equal(state.blocked.value, false); assert.equal(state.settings.value.revision, 2); state.dispose();
});
test("lost writes and explicit unknown writes never replay during save or reload", async () => {
  for (const cause of [new Error("lost response with private details"), failure(503, 1752, "OPERATIONS_WRITE_RESULT_UNKNOWN"), failure(500, 500, "unknown server error")]) {
    setup(); let writes = 0; const state = createOperationsSettingsState(deps({ update: async () => { writes++; throw cause; } }));
    await state.load(); state.draft.value.secrets.webhook_url = { action: "REPLACE", value: "https://example.invalid/private" };
    await state.save(); await state.save(); await state.sendTest(); assert.equal(writes, 1); assert.equal(state.error.value, "writeUnknown"); assert.equal(state.blocked.value, true);
    await state.load(); assert.equal(writes, 1); assert.doesNotMatch(JSON.stringify(state.draft.value), /private/); state.dispose();
  }
});
test("tests use saved revision and a stable request identity and cannot send unsaved changes", async () => {
  setup(); const sent = []; const state = createOperationsSettingsState(deps({ test: async input => { sent.push(input); return { request_id: input.request_id, settings_revision: input.expected_revision, replayed: false, admissions: [] }; } }));
  await state.load(); state.draft.value.secrets.webhook_url = { action: "REPLACE", value: "https://example.invalid/private" }; await state.sendTest(); assert.equal(sent.length, 0);
  state.draft.value = operationsSettingsDraft(state.settings.value); await state.sendTest();
  assert.deepEqual(sent, [{ expected_revision: 1, request_id: "10001" }]); assert.ok(state.testReceipt.value); state.dispose();
});
test("not-admitted results preserve their safe receipt without claiming a queued message", async () => {
  setup(); const receipt = { request_id: "10001", settings_revision: 1, replayed: false, admissions: [{ notification_id: "10002", queued: false, reason: "UNCONFIGURED" }] };
  const state = createOperationsSettingsState(deps({ test: async () => { throw failure(409, 1753, "NOTIFICATION_NOT_ADMITTED", receipt); } }));
  await state.load(); await state.sendTest(); assert.equal(state.error.value, "notAdmitted"); assert.deepEqual(state.testReceipt.value, receipt); state.dispose();
});
test("a lost test response blocks another send and reload performs only GET", async () => {
  setup(); let tests = 0; const state = createOperationsSettingsState(deps({ test: async () => { tests++; throw new Error("lost"); } }));
  await state.load(); await state.sendTest(); await state.sendTest(); assert.equal(tests, 1); assert.equal(state.error.value, "testUnknown");
  await state.load(); assert.equal(tests, 1); assert.equal(state.testReceipt.value, null); state.dispose();
});
test("same identity Access refresh preserves a pending read, real account changes discard it", async () => {
  setup(); const read = deferred(); let signal;
  const state = createOperationsSettingsState(deps({ get: s => { signal = s; return read.promise; } }));
  const pending = state.load(); acceptAccountSubject({ ...subject(), nickname: "refreshed" }); assert.equal(signal.aborted, false);
  read.resolve(settings()); await pending; assert.ok(state.settings.value);
  state.draft.value.secrets.smtp_password = { action: "REPLACE", value: "private-password" };
  acceptAccountSubject(subject("manager")); assert.equal(state.settings.value, null); assert.equal(state.draft.value, null); await state.load(); assert.equal(state.settings.value, null); state.dispose();
});
test("mutations remain mutually exclusive and late account results cannot restore data", async () => {
  setup(); const write = deferred(); let writes = 0, tests = 0, signal;
  const state = createOperationsSettingsState(deps({ update: (_payload, s) => { signal = s; writes++; return write.promise; }, test: async () => { tests++; } }));
  await state.load(); state.draft.value.secrets.webhook_url = { action: "REPLACE", value: "https://example.invalid/private" };
  const pending = state.save(); await state.save(); await state.sendTest(); await state.load(); assert.equal(writes, 1); assert.equal(tests, 0);
  acceptAccountSubject(subject("admin", 2)); assert.equal(signal.aborted, true); write.resolve(settings(2)); await pending;
  assert.equal(state.settings.value, null); assert.equal(state.draft.value, null); assert.equal(state.saving.value, false); state.dispose();
});
test("rule identities remain exact strings and reactive reads can copy rule drafts", async () => {
  setup(); const rule = { kind: "CREDENTIAL_AUTHENTICATION", scope: { type: "CREDENTIAL", credential_id: "9223372036854775700" }, enabled: false, parameters: { type: "AUTHENTICATION", window_ms: 300000, min_failures: 3 }, repeat_interval_ms: 1800000 };
  const state = createOperationsSettingsState(deps({ get: async () => ({ ...settings(), rules: [rule] }) }));
  await state.load(); assert.equal(state.dirty.value, false); state.draft.value.rules[0].enabled = true; assert.equal(state.dirty.value, true);
  const payload = operationsSettingsPayload(state.settings.value, state.draft.value); assert.equal(payload.rules[0].scope.credential_id, "9223372036854775700"); assert.equal(state.settings.value.rules[0].enabled, false); state.dispose();
});

test("only the enabled administrator can enter the registered notification settings page", () => {
  for (const role of ["admin", "manager", "user"]) {
    assert.equal(mayEnterManagementRoute(subject(role), true, RouteName.OperationsSettings), role === "admin");
    assert.equal(mayEnterManagementRoute({ ...subject(role), is_enabled: false }, true, RouteName.OperationsSettings), false);
  }
});
test("the real protected request gate denies manager settings get, HEAD, update and test dispatch", async () => {
  setup("manager"); const gate = createProtectedManagerRequestGate({ getAccessToken: () => "synthetic", getLifecycle: () => "authenticated", getRole: () => "manager", getEnabled: () => true, restoreSession: async () => true });
  for (const [url, method] of [["/api/admin/operations/settings", "get"], ["/api/admin/operations/settings", "head"], ["/api/admin/operations/settings?ignored=1", "put"], ["/api/admin/operations/settings/test", "post"]]) await assert.rejects(gate({ url, method }), ManagerAuthorizationRequiredError);
  const read = await gate({ url: "/api/admin/operations/events", method: "get" }); assert.equal(read.headers.Authorization, "Bearer synthetic"); clearAccountSubject();
});
const rule = kind => ({ kind, scope: ["UPSTREAM_AVAILABILITY", "UPSTREAM_RATE_LIMIT", "SLOW_RESPONSE"].includes(kind) ? { type: "SERVICE", provider_id: "9223372036854775700", channel_api: "chat_completions", operation: "CONVERSATION", response_mode: "NON_STREAMING" } : kind === "CREDENTIAL_AUTHENTICATION" ? { type: "CREDENTIAL", credential_id: "9223372036854775700" } : kind === "COST_COMPLETENESS" ? { type: "COST_GAP", category: "MISSING_PRICE" } : { type: "OWNER", owner: "REQUEST_EVIDENCE_PERSISTENCE" }, enabled: kind !== "SLOW_RESPONSE", parameters: defaultOperationsParameters(kind), repeat_interval_ms: 1800000 });
test("all seven default overrides are valid and scope and parameter families stay closed", () => {
  for (const kind of OPERATIONS_RULES) {
    const input = rule(kind); assert.equal(validOperationsRule(input), true, kind);
    assert.equal(validOperationsRule({ ...input, scope: { type: "OWNER", owner: "INVENTED" } }), false);
    assert.equal(validOperationsRule({ ...input, parameters: { type: "SCRIPT", expression: "arbitrary" } }), false);
  }
  assert.equal(validOperationsRules(OPERATIONS_RULES.map(rule)), true);
});
test("positive sample floors, hysteresis and bounded time values reject invalid rule drafts", () => {
  const rate = rule("UPSTREAM_AVAILABILITY");
  for (const patch of [{ min_samples: 0 }, { min_samples: 10001 }, { window_ms: 0 }, { hold_ms: -1 }, { trigger_bps: 0 }, { recovery_bps: 2000 }, { trigger_bps: 10001 }]) assert.equal(validOperationsRule({ ...rate, parameters: { ...rate.parameters, ...patch } }), false);
  assert.equal(validOperationsRule({ ...rate, parameters: { ...rate.parameters, recovery_bps: 0, hold_ms: 0 } }), false);
  assert.equal(validOperationsRule({ ...rate, repeat_interval_ms: 59999 }), false); assert.equal(validOperationsRule({ ...rate, repeat_interval_ms: 86400001 }), false);
  for (const [kind, field] of [["CREDENTIAL_AUTHENTICATION", "min_failures"], ["COST_COMPLETENESS", "min_requests"]]) { const input = rule(kind); assert.equal(validOperationsRule({ ...input, parameters: { ...input.parameters, [field]: 0 } }), false); }
});
test("optional latency thresholds preserve missing versus zero and cannot enable without a threshold", () => {
  const input = rule("SLOW_RESPONSE"); assert.equal(validOperationsRule(input), true);
  input.enabled = true; assert.equal(validOperationsRule(input), false);
  input.parameters = setOperationsParameter(input.parameters, "p95_threshold_ms", "1200"); assert.equal(validOperationsRule(input), true);
  input.parameters = setOperationsParameter(input.parameters, "p95_threshold_ms", "0"); assert.equal(input.parameters.p95_threshold_ms, 0); assert.equal(validOperationsRule(input), false);
  input.parameters = setOperationsParameter(input.parameters, "p95_threshold_ms", ""); assert.equal(input.parameters.p95_threshold_ms, null);
  const unchanged = setOperationsParameter(input.parameters, "expression", "injected"); assert.equal(unchanged, input.parameters);
  assert.equal(operationsParameterFields(input.parameters).find(field => field.key === "p95_threshold_ms").optional, true);
});
test("rule identity and duplicate checks reject float, noncanonical or over-i64 identities", () => {
  for (const value of ["0", "01", "-1", "9223372036854775808", 9007199254740992, "1.5"]) assert.equal(operationsIdentity(value), false);
  assert.equal(operationsIdentity("9223372036854775807"), true);
  const a = rule("UPSTREAM_AVAILABILITY"), b = { ...a, scope: { response_mode: "NON_STREAMING", operation: "CONVERSATION", channel_api: "chat_completions", provider_id: "9223372036854775700", type: "SERVICE" } };
  assert.equal(operationsRuleKey(a), operationsRuleKey(b)); assert.equal(validOperationsRules([a, b]), false);
  b.scope.response_mode = "STREAMING"; assert.equal(validOperationsRules([a, b]), true);
});
test("all editable rule, owner, gap, API and suppression codes have labels in both languages", () => {
  for (const locale of ["en", "zh"]) {
    const messages = JSON.parse(readFileSync(new URL(`../src/i18n/locales/${locale}/messages.json`, import.meta.url), "utf8")).operationsSettings;
    for (const [category, values] of [["ruleKinds", OPERATIONS_RULES], ["owners", OPERATIONS_OWNERS], ["costGaps", OPERATIONS_COST_GAPS], ["suppressions", OPERATIONS_SUPPRESSIONS]]) for (const value of values) assert.equal(typeof messages[category][value], "string", `${locale}/${category}/${value}`);
    assert.ok(messages.errors.writeUnknown); assert.ok(messages.errors.testUnknown); assert.ok(messages.smtpRecipients);
  }
});


test("retired owner and projection keys remain readable and survive edits to live settings", () => {
  const legacy = [];
  for (const owner of ["METRICS_RECONCILIATION", "COST_ANALYSIS_RECONCILIATION"]) for (const kind of ["OWNER_FAILURE", "PERSISTENT_BACKLOG"]) legacy.push({ ...rule(kind), scope: { type: "OWNER", owner } });
  legacy.push({ ...rule("COST_COMPLETENESS"), scope: { type: "COST_GAP", category: "PENDING_PROJECTION" } });
  legacy.push({ ...rule("COST_COMPLETENESS"), scope: { type: "COST_GAP", category: "MISSING_FX" } });
  assert.equal(validOperationsRules(legacy), true);
  assert.ok(legacy.every(retiredOperationsRule));
  assert.equal(retiredOperationsRule(rule("OWNER_FAILURE")), false);
  assert.equal(retiredOperationsRule(rule("COST_COMPLETENESS")), false);
  const saved = { ...settings(), rules: legacy };
  const draft = operationsSettingsDraft(saved);
  draft.rules.push(rule("UPSTREAM_AVAILABILITY"));
  assert.deepEqual(operationsSettingsPayload(saved, draft).rules.slice(0,6), legacy);
});
