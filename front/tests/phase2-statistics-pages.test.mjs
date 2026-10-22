import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import * as operations from "../src/utils/operationsStatisticsPresentation.ts";
import * as presentation from "../src/utils/statisticsPresentation.ts";
import * as exact from "../src/utils/exactAmounts.ts";
import { buildHomeMetrics } from "../src/pages/dashboard/composables/homePresentation.ts";
import { statisticsTokenTotal, statisticsTokenText, statisticsWalletText, statisticsCacheRatio } from "../src/pages/account-statistics/statisticsPresentation.ts";
import { createStatisticsQueryState, decodeStatisticsSelection, encodeStatisticsSelection } from "../src/composables/statisticsQueryState.ts";
const read = path => readFile(new URL(`../${path}`, import.meta.url), "utf8");
const plain = value => JSON.parse(JSON.stringify(value));
const golden = JSON.parse(await read("tests/fixtures/phase2-statistics-quality.json"));
const quantity = (sum, known = "1", unknown = "0") => ({known_sum:sum,known_samples:known,unknown_samples:unknown});
const money = (known = "1", complete = true, amount = "9007199254740993") => ({source_picos:{},known_usd_picos:amount,usd_value_picos:complete?amount:null,known_source_components:"0",known_usd_components:known,unknown_amount_components:complete?"0":"1",excluded_components:"0",affected_requests:complete?"0":"1",affected_components:complete?"0":"1",request_gaps:{unpriced:"0",unknown_usage:"0",uncertain_settlement:"1"},component_gaps:{unpriced:"0",unknown_usage:"0",uncertain_settlement:"1"},complete});
function totals() { return {requests:{total:"9007199254740993",success:"1",error:"9007199254740991",cancelled:"1"},owner_count:"2",usage:{known_token_lower_bound:quantity("18446744073709551614"),input_tokens:quantity("9007199254740993"),cache_read_input_tokens:quantity("0"),output_tokens:quantity("7"),input_images:quantity("0","0"),output_images:quantity("0","0"),cache_ratio:{read_tokens:"0",total_input_tokens:"9007199254740993",valid_samples:"1"}},tokens:{uncached_input:quantity("0","0"),cache_write_input:quantity("0","0"),cache_read_input:quantity("0","0"),output:quantity("0","0")},valuation:money(),cost:money(),wallet_usd:money(),wallet:null,quality:{generation_output_rate:golden.generation_output_rate,end_to_end_output_rate:golden.end_to_end_output_rate}}; }
function page() { const value=totals();return {view:"REQUEST",metric:"VALUATION",grouping:"PHYSICAL",include_usage_details:false,filters:{},lifetime:{request_count:"9007199254740993",input_sum:"9007199254740993",output_sum:"7",cache_ratio_read_sum:"0",cache_ratio_input_sum:"100",cache_ratio_valid_count:"1"},current:{range:{start_ms:0,end_ms:100},totals:value,trend:[{totals:value}]},models:{total:75,limit:50,offset:50,order:"REQUESTS",items:[]}}; }

test("paired database quality oracle supplies two aggregate ratios and one paired cache denominator", () => {
  assert.equal(operations.outputRateText(golden.generation_output_rate,"en-US"),"57.14");
  assert.equal(operations.outputRateText(golden.end_to_end_output_rate,"en-US"),"60.00");
  assert.equal(exact.formatRatioPercent(golden.cache_ratio.read_tokens,golden.cache_ratio.total_input_tokens,2),"13.33%");
  assert.equal(golden.generation_output_rate.valid_samples,"1");assert.equal(golden.end_to_end_output_rate.valid_samples,"3");
  assert.equal(golden.generation_output_rate.not_applicable_samples,"2");assert.equal(golden.end_to_end_output_rate.not_applicable_samples,"0");
  assert.equal(operations.outputRateText({...golden.generation_output_rate,valid_samples:"0"}),null);
  assert.equal(operations.outputRateText({...golden.generation_output_rate,tokens_per_second:{numerator:"1",denominator:"9007199254740993"}},"en-US"),"<0.01");
});

test("native zero sample strings remain unknown while known zero actual money remains visible", () => {
  assert.equal(presentation.moneyDisplayState(money("0",false,"0")),"UNKNOWN");
  assert.equal(presentation.moneyDisplayState(money("1",false,"0")),"PARTIAL");
  assert.equal(presentation.moneyDisplayState(money("1",true,"0")),"COMPLETE");
  assert.deepEqual(presentation.tokenValueState("0",[quantity("0","0")]),{known:null,partial:false});
  assert.deepEqual(presentation.tokenValueState("0",[quantity("0")]),{known:"0",partial:false});
});

test("whole-request cards use saved reconciled quantities even when detail categories were not read", () => {
  const value=page(),view=buildHomeMetrics(value);
  assert.equal(view.todayKnownTotal,"18446744073709551614");assert.equal(view.todayKnownInput,"9007199254740993");
  assert.equal(view.todayKnownOutput,"7");assert.equal(view.todayCacheHit,"0.0%");assert.equal(view.lifetimeInput,"9007199254740993");
  assert.equal(exact.formatIntegerString(view.todayRequests,"en-US"),"9,007,199,254,740,993");
  assert.equal(value.models.total,75);assert.equal(value.models.items.length,0);
  value.view="COMPONENT";assert.equal(buildHomeMetrics(value).todayKnownInput,null);assert.equal(buildHomeMetrics(value).todayCacheHit,null);
  value.include_usage_details=true;value.current.totals.usage.input_tokens=quantity("12");assert.equal(buildHomeMetrics(value).todayKnownInput,"12");
});

test("component wallet shares and explicit detail requests preserve filters, paging and URL scope", async () => {
  const calls=[];
  const state=createStatisticsQueryState("USAGE",{now:()=>100,isVisible:()=>true,subscribeVisibility:()=>()=>{},fetchContext:async()=>({timezone:"UTC"}),queryUsage:async input=>{calls.push(input);return {...page(),current:{...page().current,trend:[]}}},queryHome:async()=>{throw Error("not home")},resolveRange:async()=>{throw Error("not custom")}});
  await state.start();assert.equal(calls[0].include_usage_details,false);
  state.setView("COMPONENT");state.setMetric("WALLET_DEBIT");state.setFilters({provider_id:"9223372036854775807"});state.setModelPage({limit:50,offset:50});
  state.setUsageDetails(true);await new Promise(resolve=>setImmediate(resolve));
  const selected=state.snapshot().applied;assert.equal(selected.metric,"WALLET_DEBIT");assert.equal(selected.view,"COMPONENT");assert.equal(selected.modelPage.offset,0);
  assert.equal(calls.at(-1).include_usage_details,true);assert.equal(calls.at(-1).filters.provider_id,"9223372036854775807");
  assert.deepEqual(decodeStatisticsSelection(encodeStatisticsSelection(selected,"USAGE").toString(),"USAGE"),selected);
  state.stop();
  const value=page();value.view="COMPONENT";assert.equal(presentation.selectedMoney(value.current.totals,"WALLET_DEBIT"),value.current.totals.wallet_usd);
});

test("record drilldown carries selected amount metric and explicit detail return scope", () => {
  const value=page();value.metric="WALLET_DEBIT";value.include_usage_details=true;
  const query=operations.recordDrilldownQuery(value,{kind:"PHYSICAL",id:"9223372036854775807"});
  assert.equal(query.get("money_metric"),"WALLET_DEBIT");
  assert.equal(new URLSearchParams(query.get("statistics_scope")).get("st_usage_details"),"true");
});

test("real statistics evidence setup exposes both rates and only three native gap reasons", async () => {
  const path="src/components/OperationsStatisticsEvidence.vue",source=await read(path),parsed=parse(source,{filename:path});
  const script=compileScript(parsed.descriptor,{id:"phase2-statistics"}).content;
  const exports={},modules={vue,"vue-i18n":{useI18n:()=>({t:key=>key,locale:vue.ref("en")})},"@/utils/statisticsPresentation":presentation,"@/utils/exactAmounts":exact,"@/utils/operationsStatisticsPresentation":operations};
  runInContext(ts.transpileModule(script,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,createContext({exports,require:name=>modules[name]??{}}));
  const value=page(),view=exports.default.setup({page:value},{expose(){}});
  assert.deepEqual(plain(view.outputRates.value.map(rate=>[rate.key,rate.text])),[["generation_output_rate","57.14"],["end_to_end_output_rate","60.00"]]);
  assert.deepEqual(plain(view.gapKeys),["unpriced","unknown_usage","uncertain_settlement"]);
  assert.equal(view.cache.value,"0.00%");
  assert.doesNotMatch(source,/missing_fx|pending_settlement|pending_projection|unclassified_policy|quality\.output_rate/);
});

test("personal totals retain saved lower bounds and exact partial zero debits with valid zero cache", () => {
  const value={requests:{total:"1"},tokens:{known_token_lower_bound:quantity("18446744073709551614"),input:quantity("3"),output:quantity("4"),cache_ratio:{read_tokens:"0",total_input_tokens:"100",valid_samples:"1"}},wallet:{currency:"CNY",known_debit_picos:"0",complete_debit_picos:null,known_requests:"1",unknown_requests:"0",partial_requests:"1"}};
  assert.equal(statisticsTokenTotal(value).known_sum,"18446744073709551614");assert.equal(statisticsTokenText(statisticsTokenTotal(value),"1",true,"unknown","en-US"),"18,446,744,073,709,551,614");
  assert.equal(statisticsWalletText(value,true,"unknown"),"CNY 0.00");assert.equal(statisticsCacheRatio(value),"0.0%");
  value.wallet.known_requests="0";assert.equal(statisticsWalletText(value,true,"unknown"),"CNY unknown");
});
