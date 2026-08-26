import test from "node:test";
import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";

import { useCostSettlementContext } from "../src/pages/cost/composables/useCostSettlementContext.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

async function readTree(path) {
  const directory = new URL(path.endsWith("/") ? path : `${path}/`, ROOT);
  const entries = await readdir(directory, { withFileTypes: true });
  const sources = await Promise.all(
    entries.map((entry) =>
      entry.isDirectory()
        ? readTree(`${path}/${entry.name}`)
        : readFile(new URL(`${path}/${entry.name}`, ROOT), "utf8"),
    ),
  );
  return sources.flat().join("\n");
}

const deferred = () => {
  let resolve;
  let reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
};

const view = (requestId, settlement) => ({
  request_id: requestId,
  local: null,
  reported: null,
  comparison: {
    state: "INCOMPARABLE",
    difference_picos: null,
    difference_ratio: null,
    reason: "LOCAL_NOT_RATED",
  },
  settlement,
});

test("Cost settlement detail discards stale request loads and keeps server facts unchanged", async () => {
  const calls = [];
  const state = useCostSettlementContext({
    getRequestCostFacts(requestId, signal) {
      const call = { requestId, signal, ...deferred() };
      calls.push(call);
      return call.promise;
    },
  });
  const first = state.load("request-old");
  const second = state.load("request-current");
  assert.equal(calls[0].signal.aborted, true);

  const settlement = {
    id: 1,
    api_key_id: 2,
    credit_account_id: 3,
    fx_rate_fact_id: 4,
    status: "PARTIALLY_SETTLED",
    source_currency: "USD",
    source_amount_picos: 5,
    account_currency: "CNY",
    converted_amount_picos: 36,
    credit_transaction_id: 6,
    unknown_exposure_delta: 1,
    failure_reason: null,
    created_at: 7,
  };
  calls[1].resolve(view("request-current", settlement));
  calls[0].resolve(view("request-old", null));
  await Promise.all([first, second]);

  assert.deepEqual(state.settlement.value, settlement);
  assert.equal(state.failed.value, false);
  assert.equal(state.loading.value, false);
});

test("Record and Cost details distinguish source cost, account debit, FX, credit, and unknown exposure", async () => {
  const [recordPanel, costDrawer, apiKeyPage, costTypes] = await Promise.all([
    readSource("src/pages/record/components/RecordCostPanel.vue"),
    readSource("src/pages/cost/components/CostRequestDrawer.vue"),
    readSource("src/pages/api-key/ApiKeyPage.vue"),
    readSource("src/services/types/costFacts.ts"),
  ]);

  for (const source of [recordPanel, costDrawer]) {
    assert.match(source, /settlementSourceAmount/);
    assert.match(source, /settlementAccountAmount/);
    assert.match(source, /unknown_exposure_delta/);
    assert.match(source, /name: 'ApiKey'/);
    assert.match(source, /name: 'FxRate'/);
    assert.doesNotMatch(source, /converted_amount_picos\s*[+*]/);
    assert.doesNotMatch(source, /unknown_exposure_delta\s*\?\?\s*0/);
  }
  assert.match(costTypes, /settlement: CreditSettlementView \| null/);
  assert.match(apiKeyPage, /route\.query\.api_key_id/);
});

test("retired rerate, CostFact revision, stale revision, and monetary budget UI surfaces stay absent", async () => {
  const directories = [
    "src/pages/record",
    "src/pages/cost",
    "src/pages/api-key",
    "src/pages/model",
    "src/pages/model-edit",
    "src/pages/fx-rate",
    "src/pages/dashboard",
  ];
  const paths = [
    "src/services/costFacts.ts",
    "src/services/types/costFacts.ts",
  ];
  const files = await Promise.all([
    ...directories.map(readTree),
    ...paths.map(readSource),
  ]);
  const locales = await Promise.all([
    readSource("src/i18n/locales/en/messages.json"),
    readSource("src/i18n/locales/zh/messages.json"),
  ]);

  assert.doesNotMatch(files.join("\n"), /MANUAL_RERATE|manual[_ -]?rerate|cost[_ ]?fact[_ ]?revision|stale[_ ]?revision/i);
  assert.doesNotMatch(locales.join("\n"), /MANUAL_RERATE|manual rerate|CostFact revision|Stale revision|旧 revision|revision-aware/i);
  assert.doesNotMatch(files.join("\n"), /budget_(daily|weekly|monthly)|(?:daily|weekly|monthly)_budget|currency_budget/i);
});
