import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { navItems } from "../src/router/nav-items.ts";
import { RouteName } from "../src/router/route-names.ts";

const ROOT = new URL("../", import.meta.url);
const source = (path) => readFile(new URL(path, ROOT), "utf8");

test("Portable Config deep links reach authenticated Settings without an old CRUD page", async () => {
  const router = await source("src/router/index.ts");
  const settings = await source("src/pages/settings/SettingsPage.vue");
  assert.equal(navItems.some((item) => item.name === RouteName.PortableConfig), false);
  assert.match(router, /name:\s*RouteName.PortableConfig[\s\S]*redirect:\s*\{ name:\s*RouteName.Settings, hash:\s*"#portable-config" \}/);
  assert.match(settings, /<PortableConfigSettingsSection v-if="mayPerformUserOperation\(auth.subject, \'SYSTEM_GOVERNANCE\'\)" \/>/);
  await assert.rejects(source("src/pages/portable-config/PortableConfigPage.vue"), /ENOENT/);
});

test("R10.2 unavailable Portable UI is passive, responsive, and has two disabled shared buttons", async () => {
  const page = await source("src/pages/settings/components/PortableConfigSettingsSection.vue");
  assert.match(page, /id="portable-config"/);
  assert.match(page, /data-testid="portable-config-settings"/);
  assert.match(page, /id="portable-config-unavailable"/);
  assert.match(page, /flex-col[\s\S]*sm:flex-row/);
  assert.equal([...page.matchAll(/<Button[^>]*disabled[^>]*aria-describedby="portable-config-unavailable"/g)].length, 2);
  assert.match(page, /portableConfigPage\.unavailable/);
  assert.doesNotMatch(page, /usePortableConfigStore|portableConfigDownload|portableConfig\.ts/);
  assert.doesNotMatch(page, /<(?:Input|Dialog|form|input)\b|type="(?:file|password)"|@click|@submit/);
  assert.doesNotMatch(page, /onMounted|fetch\(|\.post\(|\.get\(|localStorage|sessionStorage|indexedDB|v-html/);
});

test("R10.2 frontend has no Portable V2 reader, service, DTO, store, or package workflow", async () => {
  for (const path of [
    "src/services/portableConfig.ts",
    "src/services/portableConfigDownload.ts",
    "src/services/types/portableConfig.ts",
    "src/store/portableConfigStore.ts",
    "tests/browser/r9-4-r9-5-portable-config-smoke.mjs",
  ]) {
    await assert.rejects(source(path), /ENOENT/, path);
  }
  assert.doesNotMatch(await source("src/services/types/index.ts"), /portableConfig/);
  const openapi = await source("../docs/openapi/manager-portable-config.openapi.yaml");
  assert.match(openapi, /PORTABLE_CONFIG_UNAVAILABLE/);
  assert.doesNotMatch(openapi, /requestBody:|passphrase|KDF|PortableConfigInspect|PortableConfigApply|Source/);
});

test("both locales explain temporary channel-development unavailability without old package controls", async () => {
  for (const locale of ["en", "zh"]) {
    const copy = JSON.parse(await source(`src/i18n/locales/${locale}/messages.json`)).portableConfigPage;
    assert.deepEqual(Object.keys(copy), ["title", "unavailable", "export", "import"]);
    for (const value of Object.values(copy)) {
      assert.equal(typeof value, "string");
      assert.notEqual(value.trim(), "");
    }
    assert.match(copy.unavailable, /R10\.10/);
  }
});
