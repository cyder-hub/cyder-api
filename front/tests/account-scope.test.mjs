import test from "node:test";
import assert from "node:assert/strict";

import {
  AccountScopeSupersededError,
  acceptAccountSubject,
  accountRequestSignal,
  assertAccountGeneration,
  clearAccountSubject,
  currentAccountGeneration,
  currentAccountSubject,
  onAccountScopeChange,
} from "../src/services/accountScope.ts";

const admin = { user_id: 1, username: "admin", nickname: "Operator", role: "admin", is_enabled: true };
const user = { user_id: 2, username: "alice", nickname: "Alice", role: "user", is_enabled: true };

test("same User Access refresh preserves data, while account switch aborts old reads", () => {
  clearAccountSubject();
  const changes = [];
  const unsubscribe = onAccountScopeChange((next) => changes.push(next));
  const initial = acceptAccountSubject(admin);
  const oldRequest = accountRequestSignal();
  const refreshed = acceptAccountSubject({ ...admin, nickname: "Updated" });
  assert.equal(refreshed, initial);
  assert.equal(oldRequest.aborted, false);
  assert.deepEqual(currentAccountSubject(), { ...admin, nickname: "Updated" });

  const switched = acceptAccountSubject(user);
  assert.equal(switched, initial + 1);
  assert.equal(oldRequest.aborted, true);
  assert.throws(() => assertAccountGeneration(initial), AccountScopeSupersededError);
  assert.equal(currentAccountSubject().user_id, 2);
  assert.equal(changes.at(-1), switched);
  unsubscribe();
  clearAccountSubject();
});

test("logout and caller cancellation cannot leave late responses in the next account", () => {
  acceptAccountSubject(admin);
  const caller = new AbortController();
  const signal = accountRequestSignal(caller.signal);
  const captured = currentAccountGeneration();
  assert.equal(signal.aborted, false);
  clearAccountSubject();
  assert.equal(signal.aborted, true);
  assert.throws(() => assertAccountGeneration(captured), AccountScopeSupersededError);
  assert.equal(currentAccountSubject(), null);
  acceptAccountSubject(user);
  const secondCaller = new AbortController();
  const second = accountRequestSignal(secondCaller.signal);
  secondCaller.abort();
  assert.equal(second.aborted, true);
  clearAccountSubject();
});
