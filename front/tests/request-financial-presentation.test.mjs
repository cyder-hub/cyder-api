import test from "node:test";
import assert from "node:assert/strict";
import { requestFinancialPresentation } from "../src/pages/record/composables/costPresentation.ts";

const component = (ordinal, valuation, currency, attribution, wallet) => ({
  component_ordinal: ordinal,
  valuation_amount_picos: valuation,
  source_currency_code: currency,
  rating_status: "RATED",
  cost_attribution: attribution,
  wallet_debit_enabled: wallet,
});

test("valuation, cost and actual ledger debit remain separate across mixed and retained components", () => {
  const view = requestFinancialPresentation({
    cost_components: [
      component(0, "9007199254740993", "USD", "EXCLUDED", false),
      component(1, "20", "EUR", "EXCLUDED", true),
      component(2, null, "EUR", "INCLUDED", false),
      component(3, "7", "USD", "INCLUDED", true),
      component(4, null, null, "UNCLASSIFIED", false),
      component(5, "5", "USD", "UNCLASSIFIED", true),
    ],
    wallet_debit: {
      account_currency_code: "USD",
      amount_picos: "12",
      breakdown_complete: true,
      components: [
        { component_ordinal: 1, amount_picos: "5" },
        { component_ordinal: 3, amount_picos: "7" },
      ],
    },
  });
  assert.deepEqual(view.valuation.amounts, [
    { currency: "EUR", amount: "EUR 0.00000000002" },
    { currency: "USD", amount: "USD 9007.199254741005" },
  ]);
  assert.equal(view.valuation.unknownComponents, 2);
  assert.deepEqual(view.cost.amounts, [
    { currency: "USD", amount: "USD 0.000000000007" },
  ]);
  assert.equal(view.cost.unknownComponents, 1);
  assert.equal(view.unclassifiedComponents, 2);
  assert.equal(view.walletDebit, "USD 0.000000000012");
  assert.equal(view.components[3].walletDebit, "USD 0.000000000007");
  assert.equal(view.components[4].valuation, null);
});

test("settlement without a persisted debit never appears as wallet consumption", () => {
  const view = requestFinancialPresentation({
    cost_components: [component(0, "100", "USD", "INCLUDED", true)],
    credit_settlement: { converted_amount_picos: 100 },
    wallet_debit: null,
  });
  assert.equal(view.walletDebit, null);
  assert.equal(view.components[0].walletDebit, null);
  assert.equal(view.components[0].valuation, "USD 0.0000000001");
});

test("a fully settled explicit zero is distinct from a missing or partial settlement", () => {
  const base = {
    cost_components: [component(0, "0", "USD", "INCLUDED", true)],
    wallet_debit: null,
  };
  const settled = requestFinancialPresentation({
    ...base,
    credit_settlement: {
      status: "SETTLED",
      account_currency_code: "USD",
      converted_amount_picos: 0,
      components: [{ component_ordinal: 0, converted_amount_picos: 0 }],
    },
  });
  assert.equal(settled.walletDebit, "USD 0.00");
  assert.equal(settled.components[0].walletDebit, "USD 0.00");
  const partial = requestFinancialPresentation({
    ...base,
    credit_settlement: { status: "PARTIALLY_SETTLED", account_currency_code: "USD", converted_amount_picos: 0, components: [] },
  });
  assert.equal(partial.walletDebit, null);
});

test("USD views use their own immutable kind and cost filters valuation components", () => {
  const view = requestFinancialPresentation({
    cost_components: [
      component(0, "10", "USD", "INCLUDED", true),
      component(1, "20", "EUR", "EXCLUDED", false),
    ],
    wallet_debit: { account_currency_code: "USD", amount_picos: "5", breakdown_complete: true, components: [{ component_ordinal: 0, amount_picos: "5" }] },
    valuation_usd: {
      amount_kind: "VALUATION", schema_version: 3, source_coverage: "COMPLETE", usd_amount_picos: "50",
      components: [
        { component_ordinal: 0, usd_amount_picos: "10", source_currency_code: "USD", source_amount_picos: "10", missing_reason: null },
        { component_ordinal: 1, usd_amount_picos: "40", source_currency_code: "EUR", source_amount_picos: "20", missing_reason: null },
      ],
    },
    wallet_usd: {
      amount_kind: "WALLET_DEBIT", schema_version: 3, source_coverage: "COMPLETE", usd_amount_picos: "5",
      components: [{ component_ordinal: 0, usd_amount_picos: "5", source_currency_code: "USD", source_amount_picos: "5", missing_reason: null }],
    },
  });
  assert.equal(view.valuationUsd.amount, "USD 0.00000000005");
  assert.equal(view.costUsd.amount, "USD 0.00000000001");
  assert.equal(view.walletUsd.amount, "USD 0.000000000005");
  assert.equal(view.walletUsd.unknownComponents, 0);
});

test("retained FREE zero in a V2 USD row is not shown as known valuation", () => {
  const view = requestFinancialPresentation({
    cost_components: [{ ...component(0, null, "USD", "UNCLASSIFIED", false), valuation_applicable: false }],
    wallet_debit: null,
    valuation_usd: {
      amount_kind: "VALUATION", schema_version: 2, source_coverage: "COMPLETE", usd_amount_picos: "0",
      components: [{ component_ordinal: 0, source_currency_code: "USD", source_amount_picos: "0", usd_amount_picos: "0", missing_reason: null }],
    },
  });
  assert.equal(view.valuationUsd.amount, null);
  assert.equal(view.costUsd.amount, null);
});
