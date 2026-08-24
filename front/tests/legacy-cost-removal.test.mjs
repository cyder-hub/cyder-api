import test from "node:test";
import assert from "node:assert/strict";
import { readdir, readFile, stat } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);

async function exists(path) {
  try {
    await stat(new URL(path, ROOT));
    return true;
  } catch (error) {
    if (error?.code === "ENOENT") return false;
    throw error;
  }
}

async function sourceFiles(directory) {
  const entries = await readdir(new URL(directory, ROOT), {
    withFileTypes: true,
  });
  const files = [];
  for (const entry of entries) {
    const path = `${directory}/${entry.name}`;
    if (entry.isDirectory()) {
      files.push(...(await sourceFiles(path)));
    } else if (/\.(?:json|ts|vue)$/.test(entry.name)) {
      files.push(path);
    }
  }
  return files;
}

test("legacy cost product contracts are absent from frontend source", async () => {
  for (const path of [
    "src/pages/cost",
    "src/services/cost.ts",
    "src/services/types/cost.ts",
    "src/utils/money.ts",
  ]) {
    assert.equal(await exists(path), false, `${path} stays removed`);
  }

  const forbidden = [
    /cost_catalog_id/i,
    /estimated_cost/i,
    /cost_summary/i,
    /total_cost/i,
    /top_cost_/i,
    /billed_amount/i,
    /budget_(?:daily|monthly)/i,
    /(?:daily|monthly)_budget/i,
    /manager\/api\/cost/i,
    /@\/pages\/cost\//i,
    /(?:services|types)\/cost(?:["'.]|$)/i,
  ];
  for (const path of await sourceFiles("src")) {
    const source = await readFile(new URL(path, ROOT), "utf8");
    for (const pattern of forbidden) {
      assert.equal(pattern.test(source), false, `${path} excludes ${pattern}`);
    }
  }

  for (const locale of ["en", "zh"]) {
    const messages = JSON.parse(
      await readFile(
        new URL(`src/i18n/locales/${locale}/messages.json`, ROOT),
        "utf8",
      ),
    );
    assert.equal(messages.costPage, undefined, `${locale}.costPage stays removed`);
    assert.equal(messages.pricePage, undefined, `${locale}.pricePage stays removed`);

    const serialized = JSON.stringify(messages);
    for (const retiredKey of [
      "costCatalog",
      "costSummary",
      "totalCost",
      "topCost",
      "estimatedCost",
      "budgetDaily",
      "budgetMonthly",
      "billedAmount",
    ]) {
      assert.equal(
        serialized.includes(`\"${retiredKey}\"`),
        false,
        `${locale}.${retiredKey} stays removed`,
      );
    }
  }
});
