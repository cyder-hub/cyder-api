import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createPinia, setActivePinia } from "pinia";
import { useAuthStore } from "../src/store/authStore.ts";
import { acceptAccountSubject, clearAccountSubject, beginAccountVerification, failAccountVerification } from "../src/services/accountScope.ts";
import { createSelfTotpSetup } from "../src/pages/security/selfTotpSetupState.ts";
import { createAuthSessionActions } from "../src/services/authSession.ts";

const actor = (role = "user", user_id = 42) => ({ role, user_id, username: `account_${user_id}`, nickname: "Synthetic", is_enabled: true });
const deferred = () => { let resolve; const promise = new Promise((r) => { resolve = r; }); return { promise, resolve }; };
const setup = { setup_challenge: "synthetic", manual_secret: "SYNTHETICSECRET", otpauth_uri: "otpauth://totp/Cyder:account_42?secret=SYNTHETICSECRET", expires_in: 300 };

function sessionHarness(role = "user") {
  clearAccountSubject(); acceptAccountSubject(actor(role));
  setActivePinia(createPinia()); const store = useAuthStore();
  let token = "synthetic-initial";
  store.setAuthenticated(token, actor(role));
  const pending = deferred();
  const access = (next) => ({ access_token: next, subject: actor(role) });
  const noop = () => {};
  const actions = createAuthSessionActions({
    getAuthStore: () => store, getAccessToken: () => token,
    setAccessToken: (next) => { token = next; }, clearAccessToken: () => { token = null; },
    clearLegacyAuthStorage: noop, requestAccess: async () => access("synthetic-refreshed"),
    getTotpStatusRequest: () => pending.promise,
    confirmTotpEnrollmentRequest: async () => access("synthetic-enrolled"),
    disableTotpRequest: async () => access("synthetic-disabled"),
    announceSessionChanged: noop, announceSessionRevoked: noop, onSessionRevoked: noop,
  });
  return { actions, store, pending, dispose: () => { actions.revokeLocalSession(); } };
}

test("TOTP status enables reauthentication after an ordinary access refresh for every identity", async () => {
  for (const role of ["admin", "manager", "user"]) {
    for (const enabled of [true, false]) {
      const h = sessionHarness(role);
      assert.equal(h.store.totpState, "unavailable");
      const read = h.actions.getTotpStatus();
      await h.actions.recoverAccess();
      assert.equal(h.store.accessToken, "synthetic-refreshed");
      h.pending.resolve({ enabled });
      assert.deepEqual(await read, { enabled });
      assert.equal(h.store.totpState, enabled ? "enabled" : "disabled");
      h.dispose();
    }
  }
});

test("late TOTP status cannot overwrite successful enrollment or disable knowledge", async () => {
  for (const enabled of [true, false]) {
    const h = sessionHarness();
    const read = h.actions.getTotpStatus();
    if (enabled) await h.actions.confirmTotpEnrollment("synthetic", "123456");
    else await h.actions.disableTotp("123456");
    h.pending.resolve({ enabled: !enabled });
    await read;
    assert.equal(h.store.totpState, enabled ? "enabled" : "disabled");
    h.dispose();
  }
});

test("late TOTP status is rejected after a role switch, account switch or logout", async () => {
  for (const next of [actor("manager"), actor("user", 43), null]) {
    const h = sessionHarness();
    const read = h.actions.getTotpStatus();
    if (next) { acceptAccountSubject(next); h.store.setAuthenticated("synthetic-next", next); }
    else h.actions.revokeLocalSession();
    h.pending.resolve({ enabled: true });
    await assert.rejects(read, { name: "AccountScopeSupersededError" });
    assert.equal(h.store.totpState, next ? "unavailable" : null);
    h.dispose();
  }
});

function harness(role = "user", overrides = {}) {
  clearAccountSubject(); acceptAccountSubject(actor(role));
  let now = 1000; let mode = "enroll";
  const calls = { starts: [], confirms: [], completed: 0, closed: 0 };
  const state = createSelfTotpSetup({
    mode: () => mode, now: () => now,
    startEnrollment: async (password) => { calls.starts.push(["enroll", password]); return setup; },
    startReplacement: async (code) => { calls.starts.push(["replace", code]); return setup; },
    confirmEnrollment: async (...args) => { calls.confirms.push(["enroll", ...args]); return { recovery_codes: ["SYNTHETIC-CODE"] }; },
    confirmReplacement: async (...args) => { calls.confirms.push(["replace", ...args]); return { recovery_codes: ["SYNTHETIC-CODE"] }; },
    qr: () => [[true, false]], completed: () => { calls.completed += 1; }, close: () => { calls.closed += 1; },
    ...overrides,
  });
  return { state, calls, time: (value) => { now = value; state.tick(); }, mode: (value) => { mode = value; state.reset(); }, dispose: () => { state.dispose(); clearAccountSubject(); } };
}

test("every identity begins with unknown TOTP status instead of treating ordinary Users as disabled", () => {
  for (const role of ["admin", "manager", "user"]) {
    setActivePinia(createPinia()); const store = useAuthStore();
    store.setAuthenticated("synthetic", actor(role)); assert.equal(store.totpState, "unavailable");
    store.setTotpState("enabled"); store.setAuthenticated("synthetic-refreshed", actor(role)); assert.equal(store.totpState, "enabled");
    store.setAuthenticated("synthetic-next", actor(role, 43)); assert.equal(store.totpState, "unavailable"); store.setAnonymous();
  }
});

test("all three identities use the same enrollment and replacement state and temporary recovery delivery", async () => {
  for (const role of ["admin", "manager", "user"]) {
    const h = harness(role); h.state.currentPassword.value = "synthetic-password"; await h.state.start();
    assert.equal(h.state.stage.value, "setup"); assert.equal(h.state.currentPassword.value, ""); assert.equal(h.state.remainingSeconds.value, 300);
    h.state.newTotpCode.value = "123456"; await h.state.confirm();
    assert.equal(h.state.manualSecret.value, ""); assert.equal(h.state.otpauthUri.value, ""); assert.deepEqual(h.state.qrMatrix.value, []);
    assert.equal(h.state.stage.value, "recovery_codes"); assert.deepEqual(h.state.recoveryCodes.value, ["SYNTHETIC-CODE"]);
    h.state.finish(); assert.equal(h.calls.closed, 0);
    h.state.recoveryCodesSaved.value = true; h.state.finish(); assert.equal(h.calls.closed, 1); assert.deepEqual(h.state.recoveryCodes.value, []);
    h.mode("replace"); h.state.currentTotpCode.value = "234567"; await h.state.start(); h.state.newTotpCode.value = "345678"; await h.state.confirm();
    assert.deepEqual(h.calls.starts, [["enroll", "synthetic-password"], ["replace", "234567"]]);
    assert.deepEqual(h.calls.confirms, [["enroll", "synthetic", "123456"], ["replace", "synthetic", "345678"]]);
    assert.equal(h.calls.completed, 2); h.dispose();
  }
});

test("expired setup steps destroy the URI, QR, code and challenge without sending confirmation", async () => {
  const h = harness(); await h.state.start(); h.state.newTotpCode.value = "123456";
  h.time(301000); await h.state.confirm();
  assert.equal(h.state.stage.value, "credentials"); assert.equal(h.state.error.value, "challengeExpired");
  assert.equal(h.state.manualSecret.value, ""); assert.equal(h.state.otpauthUri.value, ""); assert.equal(h.state.newTotpCode.value, "");
  assert.deepEqual(h.state.qrMatrix.value, []); assert.deepEqual(h.calls.confirms, []); h.dispose();
});

test("five rejected setup codes return to credentials and clear all old provisioning material", async () => {
  const h = harness("user", { confirmEnrollment: async () => { throw { response: { data: { code: 1410 } } }; } });
  await h.state.start();
  for (let i = 0; i < 5; i += 1) { h.state.newTotpCode.value = "000000"; await h.state.confirm(); }
  assert.equal(h.state.error.value, "challengeEnded"); assert.equal(h.state.stage.value, "credentials");
  assert.equal(h.state.otpauthUri.value, ""); assert.equal(h.calls.completed, 0); h.dispose();
});

test("unavailable verification fails closed and clears the submitted password", async () => {
  let requests = 0;
  const h = harness("manager", { startEnrollment: async () => { if (++requests === 1) throw { response: { data: { code: 1414 } } }; return setup; } });
  h.state.currentPassword.value = "synthetic-password"; await h.state.start();
  assert.equal(h.state.error.value, "unavailable"); assert.equal(h.state.currentPassword.value, ""); assert.equal(h.state.stage.value, "credentials");
  assert.equal(h.state.manualSecret.value, "");
  h.state.currentPassword.value = "fresh-synthetic-password"; await h.state.start();
  assert.equal(h.state.stage.value, "setup"); assert.equal(h.state.error.value, null); h.dispose();
});

test("a confirmation admitted before expiry still delivers its codes when the response finishes later", async () => {
  const pending = deferred(); const h = harness("user", { confirmEnrollment: () => pending.promise });
  await h.state.start(); const operation = h.state.confirm(); h.time(301000);
  pending.resolve({ recovery_codes: ["SYNTHETIC-CODE"] }); await operation;
  assert.equal(h.state.stage.value, "recovery_codes"); assert.equal(h.calls.completed, 1); assert.deepEqual(h.state.recoveryCodes.value, ["SYNTHETIC-CODE"]); h.dispose();
});

test("a role or account switch aborts late setup installation and exposes no previous secret", async () => {
  for (const next of [actor("manager"), actor("user", 43)]) {
    const pending = deferred(); const h = harness("user", { startEnrollment: () => pending.promise });
    const operation = h.state.start(); acceptAccountSubject(next); pending.resolve(setup); await operation;
    assert.equal(h.state.manualSecret.value, ""); assert.equal(h.state.otpauthUri.value, ""); assert.deepEqual(h.state.qrMatrix.value, []);
    assert.equal(h.state.stage.value, "credentials"); assert.equal(h.calls.closed, 1); h.dispose();
  }
});

test("cross-tab verification clears displayed provisioning and rejects an in-flight confirmation result", async () => {
  const pending = deferred(); const h = harness("user", { confirmEnrollment: () => pending.promise });
  await h.state.start(); const operation = h.state.confirm(); beginAccountVerification();
  assert.equal(h.state.manualSecret.value, ""); assert.equal(h.state.otpauthUri.value, "");
  acceptAccountSubject(actor()); pending.resolve({ recovery_codes: ["SYNTHETIC-CODE"] }); await operation;
  assert.deepEqual(h.state.recoveryCodes.value, []); assert.equal(h.calls.completed, 0); h.dispose();
});

test("an idle authenticator setup resumes only after the same account is verified", async () => {
  const h = harness();
  await h.state.start();
  h.state.newTotpCode.value = "012345";
  beginAccountVerification();
  assert.equal(h.state.verifying.value, true);
  await h.state.confirm();
  assert.deepEqual(h.calls.confirms, []);
  acceptAccountSubject(actor());
  assert.equal(h.state.verifying.value, false);
  assert.equal(h.state.stage.value, "setup");
  assert.equal(h.state.newTotpCode.value, "012345");
  assert.equal(h.calls.closed, 0);

  beginAccountVerification();
  failAccountVerification();
  assert.equal(h.calls.closed, 1);
  assert.equal(h.state.manualSecret.value, "");
  assert.equal(h.state.newTotpCode.value, "");
  h.dispose();
});

test("closing or unmounting during setup or confirmation prevents late secrets and recovery codes", async () => {
  for (const close of ["reset", "dispose"]) {
    const pending = deferred(); const h = harness("user", { confirmEnrollment: () => pending.promise });
    await h.state.start(); const operation = h.state.confirm(); h.state[close]();
    pending.resolve({ recovery_codes: ["SYNTHETIC-CODE"] }); await operation;
    assert.deepEqual(h.state.recoveryCodes.value, []); assert.equal(h.state.manualSecret.value, ""); assert.equal(h.calls.completed, 0); h.dispose();
  }
});

test("personal and management surfaces mount one shared security component without granting ordinary users management", async () => {
  const read = (path) => readFile(new URL(`../src/${path}`, import.meta.url), "utf8");
  const [account, settings, password, auth, login] = await Promise.all([read("pages/account/AccountPage.vue"), read("pages/settings/SettingsPage.vue"), read("components/account/ChangePasswordDialog.vue"), read("services/auth.ts"), read("pages/login/LoginPage.vue")]);
  assert.match(account, /<SecurityPage embedded \/>/); assert.match(settings, /<SecurityPage v-if="mayPerformUserOperation\(auth.subject, 'SELF_TOTP'\)"/);
  assert.doesNotMatch(account, /\/api\/admin|ManagerReauthDialog/);
  assert.doesNotMatch(password, /role === "admin"|: "disabled"/);
  assert.match(auth, /assertAccountGeneration\(generation\);[\s\S]*return action\(approval_ticket\)/);
  assert.match(login, /onBeforeRouteLeave\(discardPendingRecovery\)/);
});
