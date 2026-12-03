import test from "node:test";
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {createContext,runInContext} from "node:vm";
import {parse,compileScript} from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import * as money from "../src/pages/record/composables/costPresentation.ts";
import * as amounts from "../src/utils/exactAmounts.ts";
import * as numbers from "../src/pages/rate-card/composables/rateCardNumbers.ts";
async function panel(record){
  const source=await readFile(new URL("../src/pages/record/components/RecordUsageCostPanel.vue",import.meta.url),"utf8");
  const exports={},modules={vue,"vue-i18n":{useI18n:()=>({t:key=>key})},"../composables/costPresentation":money,"@/utils/exactAmounts":amounts,"@/pages/rate-card/composables/rateCardNumbers":numbers};
  const script=compileScript(parse(source,{filename:"RecordUsageCostPanel.vue"}).descriptor,{id:"native24-record"}).content;
  runInContext(ts.transpileModule(script,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,createContext({exports,require:name=>modules[name]??{}}));
  return {view:exports.default.setup({record},{expose(){}}),source};
}
test("HTTP native golden keeps valuation and cost while a zero wallet contributes no USD",async()=>{
  const record=JSON.parse(await readFile(new URL("./fixtures/record-detail.json",import.meta.url),"utf8"));
  const {view}=await panel({...record,diagnostic_cost_exemptions:[]});
  assert.equal(view.owners.value.length,1);
  assert.equal(view.money.value.valuation.amount,"USD 0.00000000001");
  assert.equal(view.money.value.cost.amount,"USD 0.00000000001");
  assert.equal(view.money.value.wallet.amount,"USD 0");
  assert.equal(view.money.value.wallet.usdPicos,"0");
  assert.equal(view.owners.value[0].money.wallet.amount,"USD 0");
  assert.equal(view.owners.value[0].money.wallet.usd,null);
});
test("real record panel keeps multiple saved owner amounts authoritative even when saved lines have different totals",async()=>{
  const billing={request_charge:{unit_amount_picos:"99",amount_picos:"99"},adjustment_factor_permille:500};
  const record={diagnostic_cost_exemptions:[],physical_model_name:"main",primary_pricing_currency_code:"USD",wallet_currency_code:"USD",primary_amount_picos:"5",primary_wallet_amount_picos:"5",primary_usd_amount_picos:"1",primary_pricing_status:"RATED",accounting_flags:6,billing,
    totals:{money:{pricing:[{currency:"USD",amount_picos:"10",usd_amount_picos:"3"}],cost:[{currency:"USD",amount_picos:"5",usd_amount_picos:"2"}],wallet:[{currency:"USD",amount_picos:"6",usd_amount_picos:"1"}]},pricing_status:"RATED",cost_status:"RATED",wallet_settlement_status:"SETTLED"},
    tools:[{tool_ordinal:0,tool_kind:"IMAGE_MODEL",model_name:"image",pricing_currency_code:"USD",amount_picos:"2",wallet_amount_picos:"0",usd_amount_picos:"2",accounting_flags:1,pricing_status:"RATED",billing:{}},{tool_ordinal:3,tool_kind:"ADVISOR_MODEL",model_name:"advisor",pricing_currency_code:"CNY",amount_picos:"3",wallet_amount_picos:"1",usd_amount_picos:"0",accounting_flags:7,pricing_status:"RATED",billing:{}}]};
  const {view,source}=await panel(record);
  assert.equal(view.owners.value.length,3);assert.deepEqual(Array.from(view.owners.value,o=>o.key),["primary","tool-0","tool-3"]);
  assert.equal(view.owners.value[0].money.valuation.amount,"USD 0.000000000005");assert.equal(view.owners.value[0].money.cost.amount,"USD 0");
  assert.equal(view.owners.value[1].money.wallet.amount,"USD 0");assert.equal(view.owners.value[2].money.wallet.amount,"USD 0.000000000001");assert.equal(view.owners.value[2].money.wallet.usd,"USD 0");
  assert.equal(view.money.value.wallet.amount,"USD 0.000000000006");assert.doesNotMatch(source,/savedOwnerSubtotals|requestUsdShares|\.billing\.tool\b|tool_pricing/);
});
