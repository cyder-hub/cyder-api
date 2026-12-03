import test from "node:test";
import assert from "node:assert/strict";
import {requestFinancialPresentation,requestMoney,ownerFinancialPresentation} from "../src/pages/record/composables/costPresentation.ts";
const amount=(currency,p,u)=>({currency,amount_picos:p,usd_amount_picos:u});
const record=(walletStatus="SETTLED")=>({totals:{money:{pricing:[amount("CNY","9007199254740993","1286742750677285")],cost:[amount("CNY","10","1")],wallet:[amount("USD","7","7")]},pricing_status:"RATED",cost_status:"RATED",wallet_settlement_status:walletStatus}});
test("all three totals retain independently saved original and USD amounts across currencies",()=>{
  const r=record(),view=requestFinancialPresentation(r);
  assert.equal(view.valuation.amount,"CNY 9007.199254740993");assert.equal(view.valuation.usd,"USD 1286.742750677285");assert.equal(view.cost.amount,"CNY 0.00000000001");assert.equal(view.cost.usd,"USD 0.000000000001");assert.equal(view.wallet.amount,"USD 0.000000000007");
  r.totals.money.pricing.push(amount("USD","3","3"));assert.equal(requestMoney(r,"VALUATION").usdPicos,"1286742750677288");assert.match(requestMoney(r,"VALUATION").amount,/CNY.*USD/);
});
test("zero actual debit stays visible independently of settlement completeness",()=>{
  for(const status of ["SETTLED","PARTIALLY_SETTLED","UNSETTLED","NOT_REQUIRED"]){const r=record(status);r.totals.money.wallet=[];const wallet=requestFinancialPresentation(r).wallet;assert.equal(wallet.amount,"USD 0");assert.equal(wallet.usdPicos,"0");assert.equal(wallet.complete,status==="SETTLED"||status==="NOT_REQUIRED");}
});
test("owner amounts read saved P W U and flags directly without total-minus-tool or rerating",()=>{
  const owner={amount_picos:"50",wallet_amount_picos:"3",usd_amount_picos:"10",pricing_currency_code:"CNY",wallet_currency_code:"USD",accounting_flags:6};
  const primary=ownerFinancialPresentation(owner);assert.equal(primary.valuation.amount,"CNY 0.00000000005");assert.equal(primary.cost.amount,"USD 0");assert.equal(primary.wallet.amount,"USD 0.000000000003");assert.equal(primary.wallet.usd,"USD 0.00000000001");
  const tool=ownerFinancialPresentation({...owner,amount_picos:"28",wallet_amount_picos:"2",usd_amount_picos:"4",accounting_flags:7});
  assert.equal(tool.cost.amount,"CNY 0.000000000028");assert.equal(tool.cost.usd,"USD 0.000000000004");
  const freeWallet=ownerFinancialPresentation({...owner,wallet_amount_picos:"0",accounting_flags:2});assert.equal(freeWallet.wallet.amount,"USD 0");assert.equal(freeWallet.wallet.usd,null);
  const roundedUsdZero=ownerFinancialPresentation({...owner,wallet_amount_picos:"1",usd_amount_picos:"0",accounting_flags:6});assert.equal(roundedUsdZero.wallet.amount,"USD 0.000000000001");assert.equal(roundedUsdZero.wallet.usd,"USD 0");
});
test("status flags do not replace preserved amounts with guessed prices or erase saved zeros",()=>{
  const r=record();r.totals.pricing_status="UNRATED";assert.equal(requestMoney(r,"VALUATION").amount,"CNY 9007.199254740993");assert.equal(requestMoney(r,"VALUATION").complete,false);
});

test("keyless diagnostics omit wallet amounts and distinguish priced zero from waived or unknown cost", () => {
  const r = { ...record("NOT_REQUIRED"), request_source: "ADMIN_DIAGNOSTIC", api_key_id: null };
  r.totals.money.wallet = [];
  r.totals.money.cost = [];
  assert.equal(requestMoney(r, "WALLET_DEBIT").amount, null);
  assert.equal(requestMoney(r, "COST").amount, null);
  r.totals.money.cost = [amount("CNY", "0", "0")];
  assert.equal(requestMoney(r, "COST").amount, "CNY 0");
  const historical = { ...r, api_key_id: "50" };
  historical.totals.money.wallet = [amount("USD", "11", "11")];
  assert.equal(requestMoney(historical, "WALLET_DEBIT").amount, "USD 0.000000000011");
});
