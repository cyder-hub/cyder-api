import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const read = (path) => readFile(new URL(path, ROOT), "utf8");

test("formal diagnostics have no consumer settings route, panel or DTO", async () => {
  const [service, types, page, advanced, quick] = await Promise.all([
    read("src/services/modelDiagnostics.ts"),
    read("src/services/types/modelDiagnostics.ts"),
    read("src/pages/settings/SettingsPage.vue"),
    read("src/pages/provider-edit/components/ProviderDiagnosticDialog.vue"),
    read("src/pages/provider-edit/components/ProviderQuickDiagnosticDialog.vue"),
  ]);
  for (const source of [service, types, page, advanced, quick]) {
    assert.doesNotMatch(source, /diagnosticSettings|model-diagnostics\/settings|diagnostic-consumer-key|consumer_api_key|\.consumer\b/);
  }
});
