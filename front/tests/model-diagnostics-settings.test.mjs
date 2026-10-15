import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const read = (path) => readFile(new URL(path, ROOT), "utf8");

test("model diagnostic settings use the shared authenticated API with cancellation and revision", async () => {
  const [service, types, users, section] = await Promise.all([
    read("src/services/modelDiagnostics.ts"),
    read("src/services/types/modelDiagnostics.ts"),
    read("src/services/users.ts"),
    read("src/pages/settings/components/SettingsModelDiagnosticsSection.vue"),
  ]);
  assert.match(service, /request\.get\(SETTINGS_URL, \{ signal \}\)/);
  assert.match(service, /request\.put\(SETTINGS_URL, payload, \{ signal \}\)/);
  assert.match(types, /expected_revision: number/);
  assert.match(types, /default_api_key_id: number \| null/);
  assert.doesNotMatch(types, /api_key_hash|api_key:\s*string|secret/);
  assert.match(users, /collectUserKeyOptions\(/);
  assert.match(section, /keys: listUserKeyOptions/);
  const state = await read("src/pages/settings/diagnosticSettingsState.ts");
  assert.match(state, /canWrite\.value \? deps\.keys\(request\.signal\) : Promise\.resolve\(\[\]\)/);
});

test("Settings exposes one masked API Key selector and an explicit conflict rebase", async () => {
  const [page, section] = await Promise.all([
    read("src/pages/settings/SettingsPage.vue"),
    read("src/pages/settings/components/SettingsModelDiagnosticsSection.vue"),
  ]);
  assert.match(page, /SettingsModelDiagnosticsSection/);
  assert.match(section, /<Select v-if="canWrite" v-model="selected"/);
  assert.match(section, /key\.name/);
  assert.match(section, /key\.key_mask/);
  assert.doesNotMatch(section, /key\.(?:key_prefix|key_last4)/);
  const state = await read("src/pages/settings/diagnosticSettingsState.ts");
  assert.match(state, /expected_revision: settings\.value\.revision/);
  assert.match(state, /MODEL_DIAGNOSTIC_SETTINGS_REVISION_CONFLICT/);
  assert.match(state, /await load\(intended\)/);
  assert.match(section, /onBeforeUnmount\(dispose\)/);
  assert.match(state, /controller\?\.abort\(\)/);
  assert.doesNotMatch(section, /<input|<select|localStorage|sessionStorage/);
  assert.doesNotMatch(section, /concurrency|timeout|consumer_api_key/);
});

test("model diagnostic settings copy is complete in both locales", async () => {
  const [en, zh] = await Promise.all([
    read("src/i18n/locales/en/messages.json"),
    read("src/i18n/locales/zh/messages.json"),
  ]);
  for (const source of [en, zh]) {
    const messages = JSON.parse(source);
    const section = messages.settingsPage.modelDiagnostics;
    assert.ok(section.title);
    assert.ok(section.consumerKey);
    assert.ok(section.conflict);
    assert.deepEqual(Object.keys(section.availability).sort(), [
      "AVAILABLE", "DISABLED", "EXPIRED", "MISSING", "UNCONFIGURED",
    ]);
  }
});
