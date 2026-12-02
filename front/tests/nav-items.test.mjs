import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { navItems, navSectionOrder, selfNavItems } from "../src/router/nav-items.ts";
import { RouteName } from "../src/router/route-names.ts";

const ROOT = new URL("../", import.meta.url);

async function readSource(path) {
  return readFile(new URL(path, ROOT), "utf8");
}

test("navigation starts with Dashboard and uses operator workflow groups", () => {
  assert.equal(navItems[0].name, RouteName.Dashboard);
  assert.equal(navItems[0].navKey, "dashboard");
  assert.equal(navItems[0].section, "operations");
  assert.deepEqual(navSectionOrder, [
    "operations",
    "traffic",
    "resources",
    "governance",
  ]);

  const byName = new Map(navItems.map((item) => [item.name, item]));

  assert.equal(byName.get(RouteName.ProviderRuntime)?.section, "operations");
  assert.equal(byName.get(RouteName.ProviderRuntime)?.navKey, "providerRuntime");
  assert.equal(byName.get(RouteName.ProviderRuntime)?.i18nKey, "sidebar.providerRuntime");
  assert.equal(byName.has("Cost"), false);
  assert.equal(byName.has(RouteName.FxRate), false);
  assert.equal(byName.get(RouteName.Record)?.section, "traffic");
  assert.equal(byName.get(RouteName.UsageStatistics)?.section, "traffic");
  assert.equal(byName.get(RouteName.Provider)?.section, "resources");
  assert.equal(byName.has(RouteName.Model), false);
  assert.equal(byName.has(RouteName.LogicalModel), false);
  assert.equal(byName.get(RouteName.User)?.section, "resources");
  assert.equal(byName.get(RouteName.RateCard)?.section, "governance");
  assert.equal(byName.has(RouteName.UserGroups), false);
  assert.equal(byName.has(RouteName.PortableConfig), false);
  assert.equal(navItems.some((item) => item.section === "start"), false);
  assert.equal(navItems.some((item) => item.section === "overview"), false);
  assert.equal(navItems.some((item) => item.section === "core"), false);
  assert.equal(navItems.some((item) => item.section === "advanced"), false);
});

test("personal navigation includes sensitive content and no administrator links", () => {
  assert.deepEqual(selfNavItems.map((item) => item.name), [
    RouteName.Account, RouteName.SelfStatistics, RouteName.SelfRecords, RouteName.SelfModels, RouteName.SelfKeys,
    RouteName.SelfSensitiveContent,
  ]);
  assert.equal(new Set(selfNavItems.map((item) => item.navKey)).size, 6);
  assert.ok(selfNavItems.every((item) => item.i18nKey.startsWith("selfConsole.") || item.i18nKey === "sensitiveContent.title"));
  assert.ok(selfNavItems.every((item) => !navItems.some((adminItem) => adminItem.name === item.name)));
});

test("router defaults to Account while administration keeps workflow metadata", async () => {
  const routerSource = await readSource("src/router/index.ts");

  assert.match(routerSource, /path:\s*""[\s\S]*redirect:\s*\{\s*name:\s*RouteName.Dashboard\s*\}/);
  assert.equal(routerSource.includes("@/pages/Index.vue"), false);
  assert.doesNotMatch(routerSource, /RouteName\.Cost|path:\s*"cost"/);
  assert.match(routerSource, /path:\s*"usage-statistics"[\s\S]*name:\s*RouteName.UsageStatistics[\s\S]*navKey:\s*"usageStatistics"/);
  assert.match(routerSource, /path:\s*"provider\/runtime"[\s\S]*component:\s*\(\) => import\("@\/pages\/provider-runtime\/ProviderRuntimePage.vue"\)/);
  assert.match(routerSource, /name: RouteName.ProviderRuntime,[\s\S]*?navKey: "providerRuntime", navGroup: "operations"/);
  assert.match(routerSource, /path:\s*"fx-rate"[\s\S]*name:\s*RouteName.FxRate/);
  assert.match(routerSource, /name:\s*RouteName.FxRate[\s\S]*redirect:\s*\(to\)\s*=>[\s\S]*name:\s*RouteName.Settings[\s\S]*query:\s*to\.query/);
  assert.doesNotMatch(routerSource, /navKey:\s*"cost"/);
  assert.match(routerSource, /path: "\/"[\s\S]*redirect: \{ name: RouteName.Account \}/);
  assert.match(routerSource, /path: "\/admin"[\s\S]*requiresManagement: true/);
  assert.match(routerSource, /name: RouteName.Forbidden/);
  assert.match(routerSource, /path: "user-groups"[\s\S]*name: RouteName.UserGroups[\s\S]*redirect:/);
  assert.match(routerSource, /path: "user-groups"[\s\S]*?titleKey: "userGroups.title"[\s\S]*?navKey: "user"/);

  for (const navGroup of ["operations", "traffic", "resources", "governance"]) {
    assert.match(routerSource, new RegExp(`navGroup: "${navGroup}"`));
  }

  assert.match(
    routerSource,
    /name:\s*RouteName.ProviderEdit[\s\S]*parentNavKey:\s*"provider"/,
  );
  assert.match(routerSource, /name:\s*RouteName.ProviderDetail[\s\S]*?parentNavKey:\s*"provider"/);
  assert.match(routerSource, /name:\s*RouteName.ModelEdit[\s\S]*redirect:[\s\S]*name:\s*RouteName.Model[\s\S]*edit:/);
  assert.match(routerSource, /name:\s*RouteName.RateCard[\s\S]*navGroup:\s*"governance"/);
  assert.match(routerSource, /name:\s*RouteName.RateCardNew[\s\S]*parentNavKey:\s*"rateCard"/);
  assert.match(routerSource, /name:\s*RouteName.RateCardEdit[\s\S]*parentNavKey:\s*"rateCard"/);
  assert.match(routerSource, /titleKey:\s*"dashboard\.title"/);
  assert.match(routerSource, /navKey:\s*"dashboard"/);
});
