import test from "node:test";
import assert from "node:assert/strict";

import {
  MANAGER_AUTH_CHANNEL_NAME,
  createAuthCoordination,
} from "../src/services/authCoordination.ts";
import {
  acceptAccountSubject,
  accountRequestSignal,
  accountScopeSignal,
  accountVerificationState,
  clearAccountSubject,
  onAccountScopeChange,
} from "../src/services/accountScope.ts";
import { createProtectedManagerRequestGate } from "../src/services/httpAuthRefresh.ts";

const admin = { user_id: 1, username: "admin", nickname: "Admin", role: "admin", is_enabled: true };

function channelHarness() {
  let listener = null;
  const sent = [];
  let closed = false;
  return {
    channel: {
      addEventListener(type, callback) {
        assert.equal(type, "message");
        listener = callback;
      },
      removeEventListener(type, callback) {
        assert.equal(type, "message");
        if (listener === callback) listener = null;
      },
      postMessage(event) {
        sent.push(event);
      },
      close() {
        closed = true;
      },
    },
    emit(data) {
      listener?.({ data });
    },
    get closed() {
      return closed;
    },
    sent,
  };
}

function lifecycleHarness() {
  let focus = null;
  let visibility = null;
  const documentTarget = {
    visibilityState: "visible",
    addEventListener(type, listener) {
      assert.equal(type, "visibilitychange");
      visibility = listener;
    },
    removeEventListener(type, listener) {
      assert.equal(type, "visibilitychange");
      if (visibility === listener) visibility = null;
    },
  };
  const windowTarget = {
    addEventListener(type, listener) {
      assert.equal(type, "focus");
      focus = listener;
    },
    removeEventListener(type, listener) {
      assert.equal(type, "focus");
      if (focus === listener) focus = null;
    },
  };
  return {
    documentTarget,
    windowTarget,
    focus: () => focus?.(),
    visibility: () => visibility?.(),
    hasListeners: () => focus !== null && visibility !== null,
  };
}

test("coordination emits exact versioned events without credentials", () => {
  acceptAccountSubject(admin);
  const broadcast = channelHarness();
  const lifecycle = lifecycleHarness();
  const coordination = createAuthCoordination(
    {
      recoverAccess: async () => "access-not-broadcast",
      invalidateAccessRecovery: () => {},
      revokeLocalSession: () => {},
    },
    {
      createChannel: () => broadcast.channel,
      windowTarget: lifecycle.windowTarget,
      documentTarget: lifecycle.documentTarget,
    },
  );

  coordination.announceSessionChanged();
  coordination.announceSessionRevoked();
  coordination.announceAuthorizationChanged();

  assert.deepEqual(broadcast.sent, [
    { schema_version: 2, type: "session_changed", user_id: 1 },
    { schema_version: 2, type: "session_revoked" },
    { schema_version: 2, type: "authorization_changed" },
  ]);
  assert.equal(JSON.stringify(broadcast.sent).includes("access-not-broadcast"), false);
  assert.equal(MANAGER_AUTH_CHANNEL_NAME, "cyder-web-auth-v2");
  coordination.dispose();
  clearAccountSubject();
});

test("received changed event recovers independently and revoked event only clears local state", async () => {
  acceptAccountSubject(admin);
  const broadcast = channelHarness();
  const lifecycle = lifecycleHarness();
  let recoverCalls = 0;
  let invalidationCalls = 0;
  let revokeCalls = 0;
  const coordination = createAuthCoordination(
    {
      recoverAccess: async () => {
        recoverCalls += 1;
        return "access-local";
      },
      invalidateAccessRecovery: () => {
        invalidationCalls += 1;
      },
      revokeLocalSession: () => {
        revokeCalls += 1;
      },
    },
    {
      createChannel: () => broadcast.channel,
      windowTarget: lifecycle.windowTarget,
      documentTarget: lifecycle.documentTarget,
    },
  );

  broadcast.emit({ schema_version: 2, type: "session_changed", user_id: 1 });
  await Promise.resolve();
  assert.equal(recoverCalls, 1);
  assert.equal(invalidationCalls, 1);
  assert.equal(revokeCalls, 0);

  broadcast.emit({ schema_version: 2, type: "authorization_changed" });
  await Promise.resolve();
  assert.equal(recoverCalls, 2);
  assert.equal(invalidationCalls, 2);
  assert.equal(revokeCalls, 0);

  broadcast.emit({ schema_version: 2, type: "session_revoked" });
  assert.equal(revokeCalls, 1);

  lifecycle.documentTarget.visibilityState = "hidden";
  broadcast.emit({ schema_version: 2, type: "session_changed", user_id: 2 });
  await Promise.resolve();
  assert.equal(invalidationCalls, 3);
  assert.equal(recoverCalls, 2);
  assert.equal(revokeCalls, 2);

  for (const invalid of [
    { schema_version: 1, type: "session_revoked" },
    { schema_version: 2, type: "session_revoked", access_token: "forbidden" },
    { schema_version: 2, type: "session_changed", user_id: "2" },
    { type: "session_changed" },
  ]) {
    broadcast.emit(invalid);
  }
  assert.equal(recoverCalls, 2);
  assert.equal(invalidationCalls, 3);
  assert.equal(revokeCalls, 2);

  coordination.dispose();
  assert.equal(broadcast.closed, true);
  assert.equal(lifecycle.hasListeners(), false);
  clearAccountSubject();
});

test("focus and visible lifecycle events converge even without BroadcastChannel", async () => {
  const lifecycle = lifecycleHarness();
  let recoverCalls = 0;
  const coordination = createAuthCoordination(
    {
      recoverAccess: async () => {
        recoverCalls += 1;
        return "access-local";
      },
      invalidateAccessRecovery: () => {},
      revokeLocalSession: () => {},
    },
    {
      createChannel: () => null,
      windowTarget: lifecycle.windowTarget,
      documentTarget: lifecycle.documentTarget,
    },
  );

  lifecycle.focus();
  lifecycle.visibility();
  await Promise.resolve();
  assert.equal(recoverCalls, 2);

  lifecycle.documentTarget.visibilityState = "hidden";
  lifecycle.focus();
  lifecycle.visibility();
  await Promise.resolve();
  assert.equal(recoverCalls, 2);

  lifecycle.documentTarget.visibilityState = "visible";
  lifecycle.visibility();
  await Promise.resolve();
  assert.equal(recoverCalls, 3);

  coordination.dispose();
});

test("focus verification masks the old subject, pauses protected reads, and retains same-User data", async () => {
  acceptAccountSubject(admin);
  const oldSignal = accountScopeSignal();
  const changes = [];
  const stop = onAccountScopeChange((generation) => changes.push(generation));
  const lifecycle = lifecycleHarness();
  const outcomes = [];
  const coordination = createAuthCoordination({
    recoverAccess: () => new Promise((resolve, reject) => outcomes.push({ resolve, reject }))
      .then((subject) => { acceptAccountSubject(subject); return "access-current"; }),
    invalidateAccessRecovery: () => {},
    revokeLocalSession: () => clearAccountSubject(),
  }, {
    createChannel: () => null,
    windowTarget: lifecycle.windowTarget,
    documentTarget: lifecycle.documentTarget,
  });

  lifecycle.focus();
  assert.deepEqual(accountVerificationState(), { pending: true, failed: false });
  assert.equal(oldSignal.aborted, false);
  assert.deepEqual(changes, []);
  const gate = createProtectedManagerRequestGate({
    getAccessToken: () => "access-current",
    getLifecycle: () => "authenticated",
    restoreSession: async () => true,
  });
  const waiting = gate({ url: "/api/admin/system/dashboard", headers: {}, signal: accountRequestSignal() });
  let passed = false;
  waiting.then(() => { passed = true; });
  await Promise.resolve();
  assert.equal(passed, false);

  outcomes[0].reject(new Error("temporary outage"));
  await new Promise(setImmediate);
  assert.deepEqual(accountVerificationState(), { pending: true, failed: true });
  assert.equal(passed, false);
  coordination.recheck();
  assert.deepEqual(accountVerificationState(), { pending: true, failed: false });
  outcomes[1].resolve(admin);
  await waiting;
  assert.deepEqual(accountVerificationState(), { pending: false, failed: false });
  assert.deepEqual(changes, []);

  lifecycle.focus();
  outcomes[2].resolve({ ...admin, user_id: 2, username: "other", role: "user" });
  await new Promise(setImmediate);
  assert.deepEqual(accountVerificationState(), { pending: false, failed: false });
  assert.equal(changes.length, 1);
  assert.equal(oldSignal.aborted, true);
  coordination.dispose();
  stop();
  clearAccountSubject();
});
