import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { navItems } from "../src/router/nav-items.ts";
import { RouteName } from "../src/router/route-names.ts";

const ROOT = new URL("../", import.meta.url);
const source = (path) => readFile(new URL(path, ROOT), "utf8");

test("configuration transfer deep links reach authenticated Settings", async () => {
  const router = await source("src/router/index.ts");
  const settings = await source("src/pages/settings/SettingsPage.vue");
  assert.equal(navItems.some((item) => item.name === RouteName.PortableConfig), false);
  assert.match(router, /name:\s*RouteName.PortableConfig[\s\S]*redirect:\s*\{ name:\s*RouteName.Settings, hash:\s*"#portable-config" \}/);
  assert.match(settings, /<PortableConfigSettingsSection v-if="mayPerformUserOperation\(auth.subject, \'SYSTEM_GOVERNANCE\'\)" \/>/);
});

test("unavailable configuration transfer is passive, responsive, and uses disabled shared buttons", async () => {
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

test("both locales describe current configuration transfer availability", async () => {
  for (const locale of ["en", "zh"]) {
    const copy = JSON.parse(await source(`src/i18n/locales/${locale}/messages.json`)).portableConfigPage;
    assert.deepEqual(Object.keys(copy), ["title", "unavailable", "export", "import"]);
    for (const value of Object.values(copy)) {
      assert.equal(typeof value, "string");
      assert.notEqual(value.trim(), "");
    }
  }
});
