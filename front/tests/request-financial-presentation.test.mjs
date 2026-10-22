import test from "node:test";
import assert from "node:assert/strict";
import { requestFinancialPresentation, requestMoney, requestUsdShares } from "../src/pages/record/composables/costPresentation.ts";
const record = (extra = {}) => ({ pricing_currency_code: "CNY", pricing_amount_picos: "9007199254740993", pricing_usd_amount_picos: "1286742750677285", cost_amount_picos: "10", cost_usd_amount_picos: "1", wallet_currency_code: "USD", wallet_amount_picos: "7", wallet_usd_amount_picos: "7", pricing_status: "RATED", cost_status: "RATED", wallet_settlement_status: "SETTLED", tool_model_version_id: null, ...extra });

test("valuation, cost and actual ledger debit use three independent saved raw and USD amounts", () => {
  const view = requestFinancialPresentation(record());
  assert.equal(view.valuation.amount, "CNY 9007.199254740993");
  assert.equal(view.valuation.usd, "USD 1286.742750677285");
  assert.equal(view.cost.amount, "CNY 0.00000000001");
  assert.equal(view.cost.usd, "USD 0.000000000001");
  assert.equal(view.wallet.amount, "USD 0.000000000007");
  assert.equal(view.wallet.complete, true);
  assert.equal(requestMoney(record(), "COST").picos, "10");
});

test("prices and legacy settlement projections cannot invent an actual debit", () => {
  const view = requestFinancialPresentation(record({ wallet_amount_picos: null, wallet_usd_amount_picos: null, wallet_settlement_status: "UNSETTLED", credit_settlement: { converted_amount_picos: 100 } }));
  assert.equal(view.wallet.amount, null);
  assert.equal(view.wallet.usd, null);
  assert.equal(view.wallet.complete, false);
  assert.equal(view.valuation.amount, "CNY 9007.199254740993");
});

test("known zero actual debit survives every settlement completeness state independently", () => {
  for (const status of ["SETTLED", "PARTIALLY_SETTLED", "UNSETTLED", "NOT_REQUIRED"]) {
    const wallet = requestFinancialPresentation(record({ wallet_currency_code: "USD", wallet_amount_picos: "0", wallet_usd_amount_picos: "0", wallet_settlement_status: status })).wallet;
    assert.equal(wallet.amount, "USD 0.00");
    assert.equal(wallet.usd, "USD 0.00");
    assert.equal(wallet.complete, status === "SETTLED" || status === "NOT_REQUIRED");
  }
});

test("native USD owner shares conserve each saved metric with a mixed-currency actual tool", () => {
  const input = record({ tool_model_version_id: "9", primary_pricing_status: "RATED", primary_cost_status: "NOT_BILLABLE", pricing_usd_amount_picos: "50", cost_usd_amount_picos: "4", wallet_usd_amount_picos: "5", tool_pricing_usd_amount_picos: "40", tool_cost_usd_amount_picos: "4", tool_wallet_usd_amount_picos: "2" });
  assert.deepEqual(requestUsdShares(input, "VALUATION"), { primary: "10", tool: "40" });
  assert.deepEqual(requestUsdShares(input, "COST"), { primary: "0", tool: "4" });
  assert.deepEqual(requestUsdShares(input, "WALLET_DEBIT"), { primary: "3", tool: "2" });
  assert.deepEqual(requestUsdShares(record(), "VALUATION"), { primary: "1286742750677285", tool: null });
});

test("unknown primary share is not a false zero when the tool supplies the known request subtotal", () => {
  const input = record({ tool_model_version_id: "9", primary_pricing_status: "UNRATED", primary_cost_status: "RATING_FAILED", pricing_usd_amount_picos: "50", cost_usd_amount_picos: "4", tool_pricing_usd_amount_picos: "50", tool_cost_usd_amount_picos: "4", wallet_usd_amount_picos: "0", tool_wallet_usd_amount_picos: "0", wallet_settlement_status: "UNSETTLED" });
  assert.deepEqual(requestUsdShares(input, "VALUATION"), { primary: null, tool: "50" });
  assert.deepEqual(requestUsdShares(input, "COST"), { primary: null, tool: "4" });
  assert.deepEqual(requestUsdShares(input, "WALLET_DEBIT"), { primary: "0", tool: "0" });
});

test("old FREE component and V2 USD zero do not fill missing native facts", () => {
  const view = requestFinancialPresentation(record({ pricing_amount_picos: null, pricing_usd_amount_picos: null, cost_amount_picos: null, cost_usd_amount_picos: null, pricing_status: "UNRATED", cost_status: "UNRATED", cost_components: [{ rating_status: "FREE", valuation_amount_picos: "0" }], valuation_usd: { schema_version: 2, usd_amount_picos: "0" } }));
  assert.equal(view.valuation.amount, null);
  assert.equal(view.valuation.usd, null);
  assert.equal(view.cost.amount, null);
  assert.equal(view.cost.usd, null);
});
