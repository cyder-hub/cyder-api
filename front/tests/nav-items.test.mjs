import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { navItems, navSectionOrder } from "../src/router/nav-items.ts";

const ROOT = new URL("../", import.meta.url);

async function readSource(path) {
  return readFile(new URL(path, ROOT), "utf8");
}

test("navigation starts with Dashboard and uses operator workflow groups", () => {
  assert.equal(navItems[0].path, "/admin/dashboard");
  assert.equal(navItems[0].navKey, "dashboard");
  assert.equal(navItems[0].section, "operations");
  assert.deepEqual(navSectionOrder, [
    "operations",
    "traffic",
    "resources",
    "governance",
  ]);

  const byPath = new Map(navItems.map((item) => [item.path, item]));

  assert.equal(byPath.has("/provider/runtime"), false);
  assert.equal(byPath.has("/cost"), false);
  assert.equal(byPath.has("/fx-rate"), false);
  assert.equal(byPath.has("/alerts"), false);
  assert.equal(byPath.has("/notifications"), false);
  assert.equal(byPath.get("/admin/record")?.section, "traffic");
  assert.equal(byPath.get("/admin/usage-statistics")?.section, "traffic");
  assert.equal(byPath.has("/model_route"), false);
  assert.equal(byPath.get("/admin/provider")?.section, "resources");
  assert.equal(byPath.has("/model"), false);
  assert.equal(byPath.has("/logical-model"), false);
  assert.equal(byPath.get("/admin/user")?.section, "resources");
  assert.equal(byPath.has("/api_key"), false);
  assert.equal(byPath.get("/admin/rate-card")?.section, "governance");
  assert.equal(byPath.has("/system/portable"), false);
  assert.equal(byPath.has("/system/config"), false);
  assert.equal(byPath.has("/custom_fields"), false);
  assert.equal(navItems.some((item) => item.section === "start"), false);
  assert.equal(navItems.some((item) => item.section === "overview"), false);
  assert.equal(navItems.some((item) => item.section === "core"), false);
  assert.equal(navItems.some((item) => item.section === "advanced"), false);
});

test("router defaults to Account while administration keeps workflow metadata", async () => {
  const routerSource = await readSource("src/router/index.ts");

  assert.match(routerSource, /path:\s*""[\s\S]*redirect:\s*\{\s*name:\s*"Dashboard"\s*\}/);
  assert.equal(routerSource.includes("@/pages/Index.vue"), false);
  assert.match(routerSource, /path:\s*"cost"[\s\S]*name:\s*"Cost"[\s\S]*redirect:\s*\(to\)\s*=>\s*\(\{ name:\s*"UsageStatistics", query:\s*to\.query \}\)/);
  assert.match(routerSource, /path:\s*"usage-statistics"[\s\S]*name:\s*"UsageStatistics"[\s\S]*navKey:\s*"usageStatistics"/);
  assert.match(routerSource, /path:\s*"provider\/runtime"[\s\S]*redirect:\s*\{ name:\s*"Dashboard", hash:\s*"#runtime" \}/);
  assert.match(routerSource, /path:\s*"fx-rate"[\s\S]*name:\s*"FxRate"/);
  assert.match(routerSource, /name:\s*"FxRate"[\s\S]*redirect:\s*\(to\)\s*=>[\s\S]*name:\s*"Settings"[\s\S]*query:\s*to\.query/);
  assert.doesNotMatch(routerSource, /navKey:\s*"cost"/);
  assert.match(routerSource, /path: "\/"[\s\S]*redirect: \{ name: "Account" \}/);
  assert.match(routerSource, /path: "\/admin"[\s\S]*requiresAdmin: true/);
  assert.match(routerSource, /name: "Forbidden"/);

  for (const navGroup of ["operations", "traffic", "resources", "governance"]) {
    assert.match(routerSource, new RegExp(`navGroup: "${navGroup}"`));
  }

  assert.match(
    routerSource,
    /name:\s*"ProviderEdit"[\s\S]*parentNavKey:\s*"provider"/,
  );
  assert.match(routerSource, /name:\s*"ModelEdit"[\s\S]*redirect:[\s\S]*name:\s*"Model"[\s\S]*edit:/);
  assert.match(routerSource, /name:\s*"RateCard"[\s\S]*navGroup:\s*"governance"/);
  assert.match(routerSource, /name:\s*"RateCardNew"[\s\S]*parentNavKey:\s*"rateCard"/);
  assert.match(routerSource, /name:\s*"RateCardEdit"[\s\S]*parentNavKey:\s*"rateCard"/);
  assert.match(routerSource, /titleKey:\s*"dashboard\.title"/);
  assert.match(routerSource, /navKey:\s*"dashboard"/);
});
