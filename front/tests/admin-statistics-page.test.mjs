import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import * as date from "@internationalized/date";
import * as blocks from "../src/composables/adminStatisticsBlocks.ts";
import * as types from "../src/services/types/adminStatistics.ts";
import * as operations from "../src/services/types/operationsStatistics.ts";
import * as presentation from "../src/utils/adminStatisticsPresentation.ts";
import * as amounts from "../src/utils/exactAmounts.ts";
import * as calendar from "../src/pages/account-statistics/statisticsPresentation.ts";
import { defaultAdminQuery } from "../src/composables/adminStatisticsQuery.ts";
const tick=()=>new Promise(resolve=>setImmediate(resolve));
function pending(){let resolve;const promise=new Promise(yes=>{resolve=yes;});return {promise,resolve};}
async function setup(path,props={},extra={}){
  const source=await readFile(new URL("../src/"+path,import.meta.url),"utf8"),mounts=[],cleanup=[],events=[];
  const modules={vue:{...vue,onMounted:fn=>mounts.push(fn),onBeforeUnmount:fn=>cleanup.push(fn)},"vue-i18n":{useI18n:()=>({t:key=>key,locale:vue.ref("en-US")})},"@internationalized/date":date,
    "@/services/types/adminStatistics":types,"@/services/types/operationsStatistics":operations,"@/composables/adminStatisticsBlocks":blocks,
    "@/utils/adminStatisticsPresentation":presentation,"@/utils/exactAmounts":amounts,"@/pages/account-statistics/statisticsPresentation":calendar,...extra};
  const exports={},script=compileScript(parse(source,{filename:path}).descriptor,{id:"native-statistics"}).content;
  runInContext(ts.transpileModule(script,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,createContext({exports,require:name=>modules[name]??{},document:{visibilityState:"visible",addEventListener(){},removeEventListener(){}}}));
  const view=exports.default.setup(props,{expose(){},emit:(...args)=>events.push(args)});
  return {view,source,mounts,cleanup,events};
}
function summary(){const q={known_sum:"1000",known_samples:"1",unknown_samples:"0"};return {requests:{total:"1",success:"0",error:"1",cancelled:"0"},success_rate:{numerator:"0",denominator:"1"},usage:{...Object.fromEntries(["total","input","output","uncached_input","cache_read_input","cache_write_input","input_images","output_images"].map(k=>[k,{...q}])),cache_ratio:{read_tokens:"20",total_input_tokens:"100",valid_samples:"1"}},money:{pricing:[],cost:[],wallet:[]}};}
const rate={output_tokens:"0",interval_ms:"0",valid_samples:"0",missing_samples:"0",not_applicable_samples:"0"};
test("actual statistics page keeps current, previous and table independent; table controls do not reread the summary",async()=>{
  const calls=[],fetch=kind=>(...args)=>{const work=pending();calls.push({kind,args,work});return work.promise;};
  const route=vue.reactive({query:{}}),router={push(){},replace(){}};
  const page=await setup("pages/usage-statistics/UsageStatisticsPage.vue",{}, {
    "vue-router":{useRoute:()=>route,useRouter:()=>router},
    "@/services/accountScope":{accountVerificationState:()=>({pending:false,failed:false}),currentAccountGeneration:()=>1,onAccountScopeChange:()=>()=>{},onAccountVerificationChange:()=>()=>{}},
    "@/services/statistics":Object.fromEntries([["getStatisticsContext","context"],["resolveStatisticsRange","resolve"],["getStatisticsCurrent","current"],["getStatisticsPrevious","previous"],["getStatisticsModels","models"],["getStatisticsAnalysis","analysis"],["getOperationsStatisticsOptions","options"]].map(([name,kind])=>[name,fetch(kind)])),
    "@/services/performance":{beginPageMeasurement:()=>null},
  });
  const of=kind=>calls.filter(c=>c.kind===kind);page.mounts.forEach(fn=>fn());
  of("context")[0].work.resolve({definition:types.ADMIN_STATISTICS_DEFINITION,timezone:"UTC",server_time_ms:10000});await tick();
  of("resolve")[0].work.resolve({as_of_ms:10000,timezone:"UTC",current:{start_ms:2000,end_ms:10000},previous:{start_ms:0,end_ms:2000},adjustments:{}});await tick();
  assert.deepEqual(calls.map(c=>c.kind),["context","resolve","current","models"]);
  of("current")[0].work.resolve({summary:summary(),performance:{total_duration_mean_ms:null,ttft_mean_ms:null,generation_output_rate:rate,end_to_end_output_rate:rate},trend:[]});await tick();
  assert.equal(page.view.data.value.summary.requests.error,"1");assert.equal(page.view.state.value.models.status,"loading");
  assert.equal(page.view.changes.value,null);assert.equal(page.view.performanceRows.value.length,4);assert.ok(page.view.performanceRows.value.every(row=>row.text===null));
  const loadingModels=page.view.state.value.models;
  of("previous")[0].work.resolve({summary:summary()});of("models")[0].work.resolve({total:"1",items:[]});await tick();
  assert.notEqual(page.view.state.value.models,loadingModels,"async table completion publishes a new child prop");
  assert.equal(loadingModels.status,"loading");assert.equal(page.view.state.value.models.status,"success");
  page.view.controller.table({grouping:"LOGICAL",order:"COST",direction:"ASC",page:{limit:20,offset:0}});
  assert.equal(of("current").length,1);assert.equal(of("resolve").length,1);assert.equal(of("models")[1].args[0].as_of_ms,10000);
  assert.equal(of("analysis").length,0);page.view.controller.expand(true);assert.equal(of("analysis").length,1);
  page.view.controller.business({view:"COMPONENT"});assert.equal(page.view.data.value,null);assert.equal(page.view.expanded.value,false);
  assert.doesNotMatch(page.source,/getCurrentFxRates|RouterLink|PageHeader|include_usage_details|StatisticsMetricCard|OperationsStatisticsEvidence/);
  page.cleanup.forEach(fn=>fn());
});
test("grouped table displays current names, duplicate IDs and deletion priority while emitting only table changes",async()=>{
  const current=summary(),row=(id)=>({group:{kind:"PHYSICAL",id},name:"same",provider_name:"provider",enabled:false,deleted:id==="1",current,previous:current});
  const props=vue.reactive({block:{status:"success",issue:null,data:{total:"9007199254740993",items:[row("1"),row("2")]}},query:{...defaultAdminQuery(),grouping:"PHYSICAL"},view:"REQUEST"});
  const table=await setup("components/OperationsModelTable.vue",props);
  assert.equal(table.view.rows.value[0].label,"provider / same #1");assert.equal(table.view.rows.value[0].status,"deleted");assert.equal(table.view.rows.value[1].status,"disabled");assert.equal(table.view.hasNext.value,true);
  table.view.sort("COST");assert.equal(table.events[0][1].order,"COST");assert.equal(table.events[0][1].direction,"DESC");
  props.query.order="COST";props.query.direction="DESC";table.view.sort("COST");assert.equal(table.events[1][1].direction,"ASC");
  table.view.size("20");assert.equal(table.events[2][1].page.limit,20);table.view.page(3);assert.equal(table.events[3][1].page.offset,100);
  assert.doesNotMatch(table.source,/RouterLink|router\.|getStatistics|operationsStatisticsRoute/);
});
test("range picker retains the dialog until server validation succeeds and exposes all eleven presets",async()=>{
  let work=pending();const props=vue.reactive({applied:{kind:"PRESET",preset:"LAST_SEVEN_DAYS"},draft:{kind:"CUSTOM",start_local:"",end_local:""},timezone:"UTC",anchor:10000,applyCustom:()=>work.promise});
  const picker=await setup("components/StatisticsRangePicker.vue",props);
  assert.equal(picker.view.presets.length,11);assert.ok(!picker.view.presets.includes("THIS_WEEK"));picker.view.openCustom();
  assert.equal(picker.events[0][1].end_local,"1970-01-01T00:00:10");
  const rejected=picker.view.apply();assert.equal(picker.view.customOpen.value,true);assert.equal(picker.view.applying.value,true);work.resolve(false);await rejected;assert.equal(picker.view.customOpen.value,true);assert.equal(picker.view.rejected.value,true);
  work=pending();const accepted=picker.view.apply();work.resolve(true);await accepted;assert.equal(picker.view.customOpen.value,false);
  assert.match(picker.source,/data-admin-custom-label/);assert.match(picker.source,/start_offset_seconds/);assert.match(picker.source,/end_offset_seconds/);
});
test("provider preview requests children without selecting a business filter",async()=>{
  const props=vue.reactive({filters:{provider_id:"1"},provider:{status:"success",issue:null,data:{items:[]}},physical:{status:"success",issue:null,data:{items:[]}},names:{}});
  const hierarchy=await setup("components/OperationsProviderModelFilter.vue",props);hierarchy.view.previewProvider("3","third");
  assert.equal(hierarchy.events[0][0],"options");assert.equal(hierarchy.events[0][1],"PHYSICAL");assert.equal(hierarchy.events[0][4],"3");assert.equal(props.filters.provider_id,"1");
  hierarchy.view.selectPhysical("4","model");const selected=hierarchy.events.find(e=>e[0]==="select");assert.equal(selected[1].provider_id,"3");assert.equal(selected[1].physical_model_id,"4");
});
