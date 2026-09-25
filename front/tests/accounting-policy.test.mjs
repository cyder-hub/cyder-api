import test from "node:test";
import assert from "node:assert/strict";
import { accountingMode, includesCost, requiresWallet, withCost, withWallet } from "../src/utils/accounting.ts";
import { buildModelBillingView } from "../src/pages/model/composables/modelBillingPresentation.ts";

test("four-state policy and wallet editing preserve independent cost attribution", () => {
  for (const [mode, wallet, cost] of [
    ["VALUATION_ONLY", false, false],
    ["WALLET_ONLY", true, false],
    ["COST_ONLY", false, true],
    ["WALLET_AND_COST", true, true],
  ]) {
    assert.equal(accountingMode(wallet, cost), mode);
    assert.equal(requiresWallet(mode), wallet);
    assert.equal(includesCost(mode), cost);
    const edited = withWallet(mode, !wallet);
    assert.equal(requiresWallet(edited), !wallet);
    assert.equal(includesCost(edited), cost);
    assert.equal(withWallet(edited, wallet), mode);
    const costEdited = withCost(mode, !cost);
    assert.equal(includesCost(costEdited), !cost);
    assert.equal(requiresWallet(costEdited), wallet);
    assert.equal(withCost(costEdited, cost), mode);
  }
});

test("model wallet readiness ignores cost inclusion and retains non-wallet bindings", () => {
  for (const mode of ["VALUATION_ONLY", "WALLET_ONLY", "COST_ONLY", "WALLET_AND_COST"]) {
    const model = { billing_profiles: [{ scene: "CONVERSATION", accounting_mode: mode, rate_card_id: null }] };
    let view = buildModelBillingView(model, new Map([[10, "Valuation rate"]]));
    assert.equal(view.mode, requiresWallet(mode) ? "METERED" : "FREE");
    assert.deepEqual(view.unboundScenes, requiresWallet(mode) ? ["CONVERSATION"] : []);
    model.billing_profiles[0].rate_card_id = 10;
    view = buildModelBillingView(model, new Map([[10, "Valuation rate"]]));
    assert.deepEqual(view.unboundScenes, []);
    assert.deepEqual(view.rateCardNames, ["Valuation rate"]);
  }
  assert.equal(buildModelBillingView({ billing_profiles: [
    { scene: "CONVERSATION", accounting_mode: "VALUATION_ONLY", rate_card_id: null },
    { scene: "IMAGE_GENERATION", accounting_mode: "WALLET_ONLY", rate_card_id: 10 },
  ] }, new Map([[10, "Valuation rate"]])).costPolicy, "EXCLUDED");
  assert.equal(buildModelBillingView({ billing_profiles: [
    { scene: "CONVERSATION", accounting_mode: "COST_ONLY", rate_card_id: null },
    { scene: "IMAGE_GENERATION", accounting_mode: "WALLET_ONLY", rate_card_id: 10 },
  ] }, new Map([[10, "Valuation rate"]])).costPolicy, "MIXED");
});
