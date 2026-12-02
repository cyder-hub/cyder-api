import test from "node:test";
import assert from "node:assert/strict";
import { ref } from "vue";
import { createPinia, setActivePinia } from "pinia";
import { acceptAccountSubject, clearAccountSubject, AccountScopeSupersededError } from "../src/services/accountScope.ts";
import { createUserSecurityActions } from "../src/pages/user/userSecurityState.ts";
import { createDiagnosticSettingsState, committedDiagnosticSettingsRevision } from "../src/pages/settings/diagnosticSettingsState.ts";
import { createProtectedManagerRequestGate, ManagerAuthorizationRequiredError } from "../src/services/httpAuthRefresh.ts";
import { registerManagerReauthPresenter, runWithManagerReauth } from "../src/services/managerReauth.ts";
import { useAuthStore } from "../src/store/authStore.ts";

const actor = (role = "admin", user_id = 1) => ({ role, user_id, username: `actor_${user_id}`, nickname: "Synthetic", is_enabled: true });
const target = (role = "user") => ({ id: 42, role, revision: 7, credential_revision: 13 });
const response = (changed = true) => ({ user_id: 42, role: "manager", revision: 8, credential_revision: 14, revoked_sessions: changed ? 2 : 0, changed });
const error = (code, data = {}) => ({ response: { data: { code, ...data } } });
const deferred = () => { let resolve; const promise = new Promise((r) => { resolve = r; }); return { promise, resolve }; };

function securityHarness(overrides = {}) {
  clearAccountSubject(); acceptAccountSubject(actor());
  const value = target(); const writes = []; const confirmations = []; const refreshes = []; let cleared = 0;
  const state = createUserSecurityActions({
    actor: () => actor(), target: () => value,
    confirm: async (...args) => { confirmations.push(args); return true; },
    changeRole: async (...args) => { writes.push(["role", ...args]); return response(); },
    clearTotp: async (...args) => { writes.push(["totp", ...args]); return response(); },
    refresh: async (id) => { refreshes.push(id); },
    clearApproval: () => { cleared += 1; }, cancelled: (x) => x?.cancelled === true,
    ...overrides,
  });
  return { state, value, writes, confirmations, refreshes, cleared: () => cleared, dispose: () => { state.dispose(); clearAccountSubject(); } };
}

test("admin security actions freeze both independent versions and use two separate commands", async () => {
  const h = securityHarness();
  await h.state.execute("role", "manager");
  await h.state.execute("totp");
  assert.deepEqual(h.writes, [["role", 42, "manager", { expected_revision: 7, expected_credential_revision: 13 }], ["totp", 42, { expected_revision: 7, expected_credential_revision: 13 }]]);
  assert.deepEqual(h.confirmations, [["role", "manager"], ["totp", undefined]]);
  assert.deepEqual(h.refreshes, [42, 42]); assert.equal(h.state.notice.value, "changed");
  h.dispose();
});

test("manager, ordinary User, disabled admin and admin targets cannot begin either security action", async () => {
  for (const current of [actor("manager", 2), actor("user", 3), { ...actor(), is_enabled: false }, null]) {
    const h = securityHarness({ actor: () => current });
    await h.state.execute("role", "manager"); await h.state.execute("totp");
    assert.deepEqual(h.confirmations, []); assert.deepEqual(h.writes, []); h.dispose();
  }
  const h = securityHarness({ target: () => target("admin") });
  await h.state.execute("role", "user"); await h.state.execute("totp");
  assert.deepEqual(h.confirmations, []); assert.deepEqual(h.writes, []); h.dispose();
});

test("both version conflicts refresh state once and never replay the security command", async () => {
  for (const conflict_kind of ["BUSINESS_REVISION", "CREDENTIAL_REVISION"]) {
    let writes = 0;
    const h = securityHarness({ changeRole: async () => { writes += 1; throw error(1541, { conflict_kind }); } });
    await h.state.execute("role", "manager");
    assert.equal(writes, 1); assert.deepEqual(h.refreshes, [42]);
    assert.equal(h.state.notice.value, "conflict"); assert.equal(h.cleared(), 1); h.dispose();
  }
});

test("native users can become managers without a password-presence projection", async () => {
  const h = securityHarness();
  assert.equal(Object.hasOwn(h.value, "has_password"), false);
  await h.state.execute("role", "manager");
  assert.equal(h.writes.length, 1);
  assert.equal(h.confirmations.length, 1);
  assert.equal(h.state.notice.value, "changed");
  h.dispose();
});

test("unchanged TOTP reports a no-op and expired verification requires a new explicit action", async () => {
  const noop = securityHarness({ clearTotp: async () => response(false) });
  await noop.state.execute("totp"); assert.equal(noop.state.notice.value, "noop"); noop.dispose();
  let calls = 0;
  const proof = securityHarness({ clearTotp: async () => { calls += 1; throw error(1411); } });
  await proof.state.execute("totp");
  assert.equal(calls, 1); assert.equal(proof.state.notice.value, "verification");
  assert.equal(proof.cleared(), 1); assert.deepEqual(proof.refreshes, []); proof.dispose();
});

test("committed, unknown and unavailable outcomes block a new command until state is inspected", async () => {
  for (const [code, notice] of [[1544, "committed"], [1545, "unknown"], [1546, "unavailable"], [null, "unknown"]]) {
    let calls = 0;
    const h = securityHarness({ clearTotp: async () => { calls += 1; throw code === null ? new Error("synthetic transport loss") : error(code); } });
    await h.state.execute("totp");
    assert.equal(h.state.notice.value, notice); assert.equal(h.state.inspectionRequired.value, true);
    await h.state.execute("totp"); assert.equal(calls, 1); assert.deepEqual(h.refreshes, []);
    await h.state.inspect(); assert.deepEqual(h.refreshes, [42]); assert.equal(h.state.inspectionRequired.value, false);
    assert.equal(calls, 1); h.dispose();
  }
});

test("a target or account switch during confirmation destroys approvals and sends no old security command", async () => {
  for (const switchTo of ["target", "account"]) {
    const confirmation = deferred(); const h = securityHarness({ confirm: () => confirmation.promise });
    const operation = h.state.execute("role", "manager");
    if (switchTo === "target") { h.value.id = 43; h.state.reset(); }
    else acceptAccountSubject(actor("manager", 77));
    confirmation.resolve(true); await operation;
    assert.deepEqual(h.writes, []); assert.equal(h.state.notice.value, null); assert.ok(h.cleared() > 0); h.dispose();
  }
});

test("late security results cannot update the next account or refresh its target", async () => {
  const result = deferred(); const h = securityHarness({ clearTotp: () => result.promise });
  const operation = h.state.execute("totp"); await Promise.resolve();
  acceptAccountSubject(actor("manager", 77)); result.resolve(response()); await operation;
  assert.equal(h.state.notice.value, null); assert.deepEqual(h.refreshes, []); h.dispose();
});

const settings = (revision = 3, id = 5) => ({ revision, default_api_key_id: id, default_api_key: { id, current_version_id: 1, name: "Diagnostic", key_prefix: "cyder_", key_last4: "1234" }, availability: "AVAILABLE", updated_at: 100 });
function diagnosticHarness(role = "admin", overrides = {}) {
  clearAccountSubject(); const subject = ref(actor(role)); acceptAccountSubject(subject.value);
  const calls = { get: 0, keys: 0, writes: [], saved: 0 };
  const state = createDiagnosticSettingsState({
    subject: () => subject.value,
    get: async () => { calls.get += 1; return settings(); },
    keys: async () => { calls.keys += 1; return []; },
    update: async (payload) => { calls.writes.push(payload); return settings(4, payload.default_api_key_id); },
    saved: () => { calls.saved += 1; }, ...overrides,
  });
  return { state, subject, calls, dispose: () => { state.dispose(); clearAccountSubject(); } };
}

test("manager diagnostics read only the masked selected identity; no User or Key selector reads or writes", async () => {
  const h = diagnosticHarness("manager"); await h.state.load();
  assert.equal(h.calls.get, 1); assert.equal(h.calls.keys, 0); assert.equal(h.state.canWrite.value, false);
  assert.deepEqual(h.state.apiKeys.value, []); assert.equal(h.state.settings.value.default_api_key.key_last4, "1234");
  h.state.selected.value = "6"; await h.state.save(); assert.deepEqual(h.calls.writes, []); h.dispose();
  const ordinary = diagnosticHarness("user"); await ordinary.state.load();
  assert.equal(ordinary.calls.get, 0); assert.equal(ordinary.calls.keys, 0); ordinary.dispose();
});

test("administrator diagnostic revisions rebase after conflict without automatic replay", async () => {
  let reads = 0; const writes = [];
  const h = diagnosticHarness("admin", {
    get: async () => settings(++reads === 1 ? 3 : 4),
    update: async (payload) => { writes.push(payload); if (writes.length === 1) throw { response: { status: 409, data: { code: 1223, symbol: "MODEL_DIAGNOSTIC_SETTINGS_REVISION_CONFLICT" } } }; return settings(5, payload.default_api_key_id); },
  });
  await h.state.load(); assert.equal(h.calls.keys, 1); h.state.selected.value = "6"; await h.state.save();
  assert.deepEqual(writes, [{ expected_revision: 3, default_api_key_id: 6 }]);
  assert.equal(h.state.conflict.value, true); assert.equal(h.state.settings.value.revision, 4); assert.equal(h.state.selected.value, "6");
  await h.state.save(); assert.deepEqual(writes[1], { expected_revision: 4, default_api_key_id: 6 }); assert.equal(h.calls.saved, 1); h.dispose();
});

test("saved diagnostic settings require an exact receipt and read back without repeating the write", async () => {
  const data = { code:1236, symbol:"MODEL_DIAGNOSTIC_SETTINGS_COMMITTED_RESULT_UNAVAILABLE", committed:true, resource:{type:"DIAGNOSTIC_SETTINGS",revision:4} };
  const saved = {response:{status:503,data}};
  assert.equal(committedDiagnosticSettingsRevision(saved),4);
  for (const bad of [{...data,code:1232},{...data,symbol:"USER_MODEL_ACCESS_UNAVAILABLE"},{...data,committed:false},{...data,resource:{type:"USER",revision:4}},...[-1,1.5,"4",Number.MAX_SAFE_INTEGER+1].map(revision=>({...data,resource:{type:"DIAGNOSTIC_SETTINGS",revision}}))]) assert.equal(committedDiagnosticSettingsRevision({response:{status:503,data:bad}}),null);
  assert.equal(committedDiagnosticSettingsRevision({response:{status:500,data}}),null);
  for (const failRead of [false,true]) {
    let reads=0; let writes=0;
    const h=diagnosticHarness("admin", {
      get:async()=>{ if (++reads>1 && failRead) throw Error("controlled read failure"); return settings(reads===1?3:4,reads===1?5:6); },
      update:async()=>{writes++;throw saved;},
    });
    await h.state.load();h.state.selected.value="6";await h.state.save();
    assert.equal(writes,1);assert.equal(reads,2);
    assert.equal(h.state.error.value,failRead?"savedReadbackFailed":null);
    assert.equal(h.state.settings.value?.revision,failRead?undefined:4);
    assert.equal(h.calls.saved,failRead?0:1);
    await h.state.save();assert.equal(writes,1);h.dispose();
  }
});

test("late diagnostic reads and role changes cannot install the previous identity or Key options", async () => {
  const first = deferred(); const second = deferred(); const signals = []; let reads = 0;
  const h = diagnosticHarness("admin", { get: (signal) => { signals.push(signal); return ++reads === 1 ? first.promise : second.promise; } });
  const old = h.state.load(); const latest = h.state.load();
  second.resolve(settings(4)); await latest; first.resolve(settings(1)); await old;
  assert.equal(signals[0].aborted, true); assert.equal(h.state.settings.value.revision, 4);
  h.subject.value = actor("manager"); acceptAccountSubject(h.subject.value);
  assert.equal(h.state.settings.value, null); assert.deepEqual(h.state.apiKeys.value, []); assert.equal(h.state.selected.value, "NONE"); h.dispose();
});

test("manager request dispatch allows diagnostic GET and rejects PUT before the network", async () => {
  clearAccountSubject(); acceptAccountSubject(actor("manager"));
  const gate = createProtectedManagerRequestGate({ getAccessToken: () => "synthetic", getLifecycle: () => "authenticated", getRole: () => "manager", getEnabled: () => true, restoreSession: async () => true });
  await gate({ url: "/api/admin/model-diagnostics/settings", method: "get" });
  await assert.rejects(gate({ url: "/api/admin/model-diagnostics/settings", method: "put" }), ManagerAuthorizationRequiredError);
  clearAccountSubject();
});

test("a scoped approval obtained after an account switch cannot dispatch the old command", async () => {
  clearAccountSubject(); acceptAccountSubject(actor()); setActivePinia(createPinia());
  const store = useAuthStore(); store.setAuthenticated("synthetic", actor());
  const prompt = deferred(); let writes = 0;
  const stop = registerManagerReauthPresenter(() => prompt.promise);
  try {
    const command = runWithManagerReauth("user_role_change", async () => { writes += 1; });
    acceptAccountSubject(actor("manager", 77)); store.setAuthenticated("synthetic-next", actor("manager", 77));
    store.setReauth({ scope: "user_role_change", method: "password", approval_ticket: "synthetic", verified_until: Math.floor(Date.now() / 1000) + 300 });
    prompt.resolve(true); await assert.rejects(command, AccountScopeSupersededError); assert.equal(writes, 0);
  } finally { stop(); store.setAnonymous(); clearAccountSubject(); }
});
