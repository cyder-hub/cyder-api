import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createPinia, setActivePinia } from "pinia";

import {
  ensureSecretGovernanceReauth,
  ManagerReauthCancelledError,
  ManagerReauthUnavailableError,
  registerManagerReauthPresenter,
} from "../src/services/managerReauth.ts";
import { useAuthStore } from "../src/store/authStore.ts";

const ROOT = new URL("../", import.meta.url);

async function source(path) {
  return readFile(new URL(path, ROOT), "utf8");
}

test("R9.7 Settings and legacy deep links stay guarded and cancel route-bound reauthentication", async () => {
  const [router, page, dialog, defaultLayout, settingsLayout] = await Promise.all([
    source("src/router/index.ts"),
    source("src/pages/settings/SettingsPage.vue"),
    source("src/components/manager/ManagerReauthDialog.vue"),
    source("src/layouts/DefaultLayout.vue"),
    source("src/layouts/SettingsLayout.vue"),
  ]);

  assert.match(
    router,
    /path:\s*"\/admin\/settings"[\s\S]*component:\s*SettingsLayout[\s\S]*meta:\s*\{ requiresAuth:\s*true, requiresManagement:\s*true \}/,
  );
  for (const [name, hash] of [
    ["Security", "security"],
    ["PortableConfig", "portable-config"],
    ["FxRate", "fx-rate"],
  ]) {
    if (name === "FxRate") {
      assert.match(
        router,
        /name:\s*RouteName.FxRate[\s\S]*redirect:\s*\(to\)\s*=>[\s\S]*name:\s*RouteName.Settings[\s\S]*query:\s*to\.query[\s\S]*hash:\s*"#fx-rate"/,
      );
      continue;
    }
    assert.match(
      router,
      new RegExp(`name:\\s*RouteName\\.${name}[\\s\\S]*redirect:\\s*\\{ name:\\s*RouteName\\.Settings, hash:\\s*"#${hash}" \\}`),
    );
  }
  assert.match(page, /\["#security", "#model-diagnostics", "#user-key-policy", "#fx-rate", "#portable-config", "#performance-logs"\]\.includes\(route\.hash\)/);
  assert.match(page, /watch\(\(\) => route\.hash, revealSection\)/);
  assert.match(dialog, /\(\) => route\.fullPath,[\s\S]*if \(resolvePrompt\) finish\(false\)/);
  assert.match(dialog, /onBeforeUnmount\([\s\S]*unregisterPresenter\?\.\(\)[\s\S]*finish\(false\)/);
  assert.match(defaultLayout, /<ManagerReauthDialog/);
  assert.match(settingsLayout, /<ManagerReauthDialog/);
});

test("R9.7 layout presenter replacement settles the old prompt and serves the next request", async () => {
  setActivePinia(createPinia());
  const store = useAuthStore();
  store.setAuthenticated("test-only-access", {
    user_id: 1, username: "admin", nickname: "Admin", role: "admin", is_enabled: true,
  });

  let settleOld;
  let oldCalls = 0;
  const unregisterOld = registerManagerReauthPresenter(() => {
    oldCalls += 1;
    return new Promise((resolve) => {
      settleOld = resolve;
    });
  });
  const pendingFromOldLayout = ensureSecretGovernanceReauth();
  assert.equal(oldCalls, 1);

  let newCalls = 0;
  const unregisterNew = registerManagerReauthPresenter(async () => {
    newCalls += 1;
    store.setReauth({
      scope: "secret_governance",
      method: "password",
      approval_ticket: "ticket-for-test",
      verified_until: Math.ceil(Date.now() / 1000) + 60,
    });
    return true;
  });
  unregisterOld();
  settleOld(false);
  await assert.rejects(pendingFromOldLayout, ManagerReauthCancelledError);

  await ensureSecretGovernanceReauth();
  assert.equal(newCalls, 1);
  unregisterNew();
  store.clearReauth();
  await assert.rejects(ensureSecretGovernanceReauth(), ManagerReauthUnavailableError);
});
