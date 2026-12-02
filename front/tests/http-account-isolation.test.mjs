import test from "node:test";
import assert from "node:assert/strict";
import { createPinia, setActivePinia } from "pinia";

import { request } from "../src/services/http.ts";
import { registerAuthRecovery } from "../src/services/authRuntime.ts";
import { clearAccessToken, setAccessToken } from "../src/services/authTokens.ts";
import {
  AccountScopeSupersededError,
  acceptAccountSubject,
  clearAccountSubject,
} from "../src/services/accountScope.ts";
import { useAuthStore } from "../src/store/authStore.ts";

const admin = { user_id: 1, username: "admin", nickname: "Admin", role: "admin", is_enabled: true };
const other = { user_id: 2, username: "other", nickname: "Other", role: "user", is_enabled: true };

function install(subject, token) {
  acceptAccountSubject(subject);
  setAccessToken(token);
  useAuthStore().setAuthenticated(token, subject);
}

function cleanup(adapter) {
  request.defaults.adapter = adapter;
  clearAccountSubject();
  clearAccessToken();
  useAuthStore().setAnonymous();
}

test("Axios discards a late successful management response from the previous User", async () => {
  setActivePinia(createPinia());
  const originalAdapter = request.defaults.adapter;
  install(admin, "access-admin");
  let finish;
  request.defaults.adapter = (config) => new Promise((resolve) => {
    finish = () => resolve({
      config,
      data: { data: { owner: "admin-only" } },
      status: 200,
      statusText: "OK",
      headers: {},
    });
  });
  try {
    const stale = request.get("/api/admin/system/dashboard");
    for (let tries = 0; !finish && tries < 10; tries += 1) await new Promise(setImmediate);
    assert.equal(typeof finish, "function");
    install(other, "access-other");
    finish();
    await assert.rejects(stale, AccountScopeSupersededError);
  } finally {
    cleanup(originalAdapter);
  }
});

test("a 401 recovery started by the old User cannot replay after an account switch", async () => {
  setActivePinia(createPinia());
  const originalAdapter = request.defaults.adapter;
  install(admin, "access-admin");
  let recover;
  let recoverCalls = 0;
  const pendingRecovery = new Promise((resolve) => { recover = resolve; });
  registerAuthRecovery(async () => true, () => {
    recoverCalls += 1;
    return pendingRecovery;
  }, () => {});
  request.defaults.adapter = async (config) => Promise.reject({
    config,
    response: { status: 401, data: { code: 1410, msg: "expired" }, headers: {} },
  });
  try {
    const stale = request.get("/api/admin/system/dashboard");
    stale.catch(() => {});
    for (let tries = 0; recoverCalls === 0 && tries < 10; tries += 1) await new Promise(setImmediate);
    assert.equal(recoverCalls, 1);
    install(other, "access-other");
    recover("access-admin-refreshed");
    await assert.rejects(stale, AccountScopeSupersededError);
  } finally {
    recover("access-admin-refreshed");
    cleanup(originalAdapter);
  }
});
