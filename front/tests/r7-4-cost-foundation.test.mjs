import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { navItems } from "../src/router/nav-items.ts";
import { buildFilteredQueryString } from "../src/services/query.ts";
import {
  discountPercentToMultiplier,
  multiplierToDiscountPercent,
  PromotionPercentError,
} from "../src/utils/promotion.ts";

const FRONT_ROOT = new URL("../", import.meta.url);

const readSource = (path) => readFile(new URL(path, FRONT_ROOT), "utf8");

test("Promotion query builder preserves exact target, phase, UTC, and paging filters", () => {
  assert.equal(
    buildFilteredQueryString({
      scope: "MODEL",
      target_id: 42,
      phase: "CURRENT",
      active_at: 1_777_000_000_123,
      page: 2,
      page_size: 100,
    }),
    "scope=MODEL&target_id=42&phase=CURRENT&active_at=1777000000123&page=2&page_size=100",
  );
});

test("Promotion discount formatter converts exact decimal strings without floating point", () => {
  assert.equal(multiplierToDiscountPercent("1"), "0");
  assert.equal(multiplierToDiscountPercent("0.75"), "25");
  assert.equal(multiplierToDiscountPercent("0.999999"), "0.0001");
  assert.equal(multiplierToDiscountPercent("0"), "100");
  assert.equal(discountPercentToMultiplier("0"), "1");
  assert.equal(discountPercentToMultiplier("25"), "0.75");
  assert.equal(discountPercentToMultiplier("0.0001"), "0.999999");
  assert.equal(discountPercentToMultiplier("100.0000"), "0");
  assert.throws(
    () => discountPercentToMultiplier("1e2"),
    (error) => error instanceof PromotionPercentError && error.code === "INVALID_FORMAT",
  );
  assert.throws(
    () => multiplierToDiscountPercent("0.1234567"),
    (error) => error instanceof PromotionPercentError && error.code === "INVALID_FORMAT",
  );
});

test("typed services own all Promotion, CostFact, and evidence-runtime routes", async () => {
  const [promotions, costFacts, records] = await Promise.all([
    readSource("src/services/promotions.ts"),
    readSource("src/services/costFacts.ts"),
    readSource("src/services/records.ts"),
  ]);

  for (const route of ["/list", "/cancel", "/terminate", "/effective"]) {
    assert.match(promotions, new RegExp(route.replaceAll("/", "\\/")));
  }
  assert.match(promotions, /request\.post\(PROMOTION_BASE, payload\)/);
  assert.match(promotions, /request\.put\(`\$\{PROMOTION_BASE\}\/\$\{id\}`, payload\)/);
  assert.match(promotions, /buildFilteredQueryString\(query\)/);
  assert.match(promotions, /\{ signal \}/);

  assert.match(costFacts, /encodeURIComponent\(requestId\)/);
  assert.match(costFacts, /\/cost-facts`/);
  assert.match(costFacts, /request\.get/);
  assert.doesNotMatch(costFacts, /request\.post|rerate|revision|history/i);
  assert.match(records, /\/ai\/manager\/api\/request-evidence\/runtime/);
  assert.match(records, /Promise<RequestEvidenceRuntime>/);
});

test("R7.4 frontend unions stay closed and all amounts are explicitly picos", async () => {
  const [promotionTypes, costTypes, providerTypes, packageJson] = await Promise.all([
    readSource("src/services/types/promotions.ts"),
    readSource("src/services/types/costFacts.ts"),
    readSource("src/services/types/providers.ts"),
    readSource("package.json"),
  ]);

  for (const value of ["FUTURE", "CURRENT", "HISTORICAL", "CANCELLED"]) {
    assert.match(promotionTypes, new RegExp(`"${value}"`));
  }
  for (const value of [
    "RATED",
    "PARTIALLY_RATED",
    "UNRATED",
    "RATING_FAILED",
    "NOT_BILLABLE",
    "ABSENT",
    "REPORTED",
    "INVALID",
    "COMPARABLE",
    "DIFFERENCE_ONLY",
    "INCOMPARABLE",
  ]) {
    assert.match(costTypes, new RegExp(`"${value}"`));
  }
  assert.match(costTypes, /amount_picos: number/);
  assert.match(costTypes, /difference_picos: number \| null/);
  assert.equal(costTypes.includes("amount: number"), false);
  assert.match(
    providerTypes,
    /export type ReportedCostProfile = "NONE" \| "OPENROUTER_USAGE_COST_USD"/,
  );
  assert.match(
    providerTypes,
    /profile_type: "OPENAI_COMPATIBLE";\s*reported_cost_profile: ReportedCostProfile/,
  );
  assert.equal(/decimal|bigint/i.test(JSON.stringify(JSON.parse(packageJson).dependencies)), false);
});

test("Promotion route and nav remain present alongside the R7.5 Cost Explorer", async () => {
  const router = await readSource("src/router/index.ts");
  const promotion = navItems.find((item) => item.path === "/promotion");

  assert.equal(promotion?.navKey, "promotion");
  assert.equal(promotion?.section, "governance");
  assert.equal(navItems.find((item) => item.path === "/cost")?.section, "operations");
  assert.match(router, /path:\s*"promotion"[\s\S]*name:\s*"Promotion"/);
  assert.match(router, /titleKey:\s*"promotionPage\.title"/);
  assert.match(router, /path:\s*"cost"[\s\S]*name:\s*"Cost"/);
});

test("English and Chinese glossaries freeze R7.4 operator terminology", async () => {
  const [english, chinese] = await Promise.all([
    readSource("src/i18n/locales/en/glossary.json"),
    readSource("src/i18n/locales/zh/glossary.json"),
  ]).then((sources) => sources.map(JSON.parse));

  assert.deepEqual(
    Object.fromEntries(
      ["promotion", "cost_fact", "subtotal", "reported"].map((key) => [
        key,
        english[key],
      ]),
    ),
    {
      promotion: "Promotion",
      cost_fact: "CostFact",
      subtotal: "subtotal",
      reported: "reported",
    },
  );
  assert.deepEqual(Object.keys(english).sort(), Object.keys(chinese).sort());
});
