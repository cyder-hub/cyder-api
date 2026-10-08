import test from "node:test";
import assert from "node:assert/strict";
import { absoluteStatisticsQuery, comparisonText, exactRatio, quantileRange, recordDrilldownQuery, statisticsBacklinkQuery, providerRuntimeStatisticsQuery } from "../src/utils/operationsStatisticsPresentation.ts";
import { parseRecordRouteState, buildRecordListParams, buildOperationsHistoryScope } from "../src/pages/record/composables/useRecordQuery.ts";
import { createStatisticsQueryState, decodeStatisticsSelection, encodeStatisticsSelection } from "../src/composables/statisticsQueryState.ts";

const page = {
  current:{range:{start_ms:1790985600123,end_ms:1791000000456}},
  view:"COMPONENT",grouping:"LOGICAL",metric:"COST",models:{order:"MONEY",limit:50,offset:100},
  filters:{provider_id:"9007199254740993",physical_model_id:"9007199254740994",primary_model_id:"9007199254740995",logical_model_id:"9007199254740996",user_id:"9007199254740997",api_key_id:"9223372036854775807",channel_api:"responses",protocol:"RESPONSES",operation:"CONVERSATION",status:"ERROR",response_mode:"STREAMING",source:"FORMAL_DIAGNOSTIC",failure_category:"NETWORK"},
};

test("record drilldown carries absolute milliseconds and every independent component/parent condition", () => {
  const before=JSON.stringify(page);
  const url=recordDrilldownQuery(page,{kind:"LOGICAL",id:"9007199254740996"});
  const route=Object.fromEntries(url);
  const params=buildRecordListParams(parseRecordRouteState(route).filters);
  for(const [name,value] of Object.entries({view:"COMPONENT",grouping:"LOGICAL",group_kind:"LOGICAL",group_id:"9007199254740996",model_id:page.filters.physical_model_id,provider_id:page.filters.provider_id,primary_model_id:page.filters.primary_model_id,user_id:page.filters.user_id,api_key_id:page.filters.api_key_id,logical_model_id:page.filters.logical_model_id,api_id:"responses",downstream_protocol:"RESPONSES",operation:"CONVERSATION",status:"ERROR",response_mode:"STREAMING",source:"FORMAL_DIAGNOSTIC",failure_category:"NETWORK",received_at_from:1790985600123,received_at_to:1791000000456})) assert.equal(params[name],value,name);
  assert.equal(JSON.stringify(page),before);
  const back=new URLSearchParams(url.get("statistics_scope"));
  assert.equal(back.get("st_from_ms"),"1790985600123");
  assert.equal(back.get("st_to_ms"),"1791000000456");
  assert.equal(back.get("st_api_key"),"9223372036854775807");
  assert.equal(back.get("st_metric"),"COST");
});

test("physical-direct and unknown drilldowns preserve null group IDs without fabricating an identity", () => {
  for (const kind of ["PHYSICAL_DIRECT","UNKNOWN"]) {
    const url=recordDrilldownQuery(page,{kind,id:null});
    assert.equal(url.get("group_kind"),kind);
    assert.equal(url.has("group_id"),false);
    assert.equal(url.get("model_id"),page.filters.physical_model_id);
  }
});

test("record history selectors retain every common predicate and narrow Key without credential DTOs",()=>{
  const parsed=parseRecordRouteState(Object.fromEntries(recordDrilldownQuery(page))).filters;
  const scope=buildOperationsHistoryScope(parsed);
  assert.deepEqual(scope.range,page.current.range);assert.equal(scope.view,'COMPONENT');assert.equal(scope.grouping,'LOGICAL');
  assert.deepEqual(scope.filters,page.filters);
  const unbounded=buildOperationsHistoryScope(parseRecordRouteState({api_key_id:page.filters.api_key_id}).filters);
  assert.equal(unbounded.preset,'LAST_THIRTY_DAYS');assert.equal(unbounded.filters.api_key_id,page.filters.api_key_id);
});

test("backlinks preserve the shared database model page and all six exact identities", () => {
  const url=absoluteStatisticsQuery(page);
  for(const [key,value] of Object.entries({st_time:"ABSOLUTE",st_view:"COMPONENT",st_grouping:"LOGICAL",st_order:"MONEY",st_offset:"100",st_limit:"50",st_user:page.filters.user_id,st_provider:page.filters.provider_id,st_model:page.filters.physical_model_id,st_primary:page.filters.primary_model_id,st_logical:page.filters.logical_model_id,st_api_key:page.filters.api_key_id})) assert.equal(url.get(key),value,key);
  assert.equal(url.has("st_preset"),false);
  const decoded=decodeStatisticsSelection(url.toString(),"USAGE");
  assert.deepEqual(decoded.time,{kind:"ABSOLUTE",range:page.current.range});
  assert.deepEqual(decoded.filters,page.filters);
  assert.deepEqual(Object.fromEntries(encodeStatisticsSelection(decoded,"USAGE")),Object.fromEntries(url));
});

test("absolute scope bypasses local resolution and keeps millisecond boundaries across view/group/filter changes",async()=>{
  const selection=decodeStatisticsSelection(absoluteStatisticsQuery(page).toString(),"USAGE");
  const calls=[];
  const controller=createStatisticsQueryState("USAGE",{
    now:()=>1791001000000,isVisible:()=>true,subscribeVisibility:()=>()=>{},setInterval:()=>1,clearInterval:()=>{},
    fetchContext:async()=>({timezone:"Asia/Shanghai",operations_definition:{statistics_epoch:3,quality_version:1,histogram_version:1}}),
    resolveRange:async()=>{throw new Error("absolute milliseconds must not be re-resolved")},
    queryUsage:async input=>{calls.push(input);return {...page,current:{range:input.range,trend:[]},definition:{statistics_epoch:3,quality_version:1,histogram_version:1},timezone:"Asia/Shanghai",snapshot_ms:1791001000000,granularity:"HOUR"}},
    queryHome:async()=>{throw new Error("not home")},
  },selection);
  await controller.start();
  assert.deepEqual(calls[0].range,page.current.range);
  assert.equal(controller.snapshot().customDraft.start_local,"2026-10-03T08:00:00");
  assert.equal(controller.snapshot().customDraft.start_offset_seconds,28800);
  const external=controller.snapshot(); external.applied.time.range.start_ms=0;
  controller.setView("REQUEST"); await new Promise(yes=>setImmediate(yes));
  controller.setGrouping("PHYSICAL"); await new Promise(yes=>setImmediate(yes));
  controller.setFilters({status:"SUCCESS"}); await new Promise(yes=>setImmediate(yes));
  assert.ok(calls.every(input=>JSON.stringify(input.range)===JSON.stringify(page.current.range)));
  assert.equal(calls.at(-1).filters.api_key_id,"9223372036854775807");
  controller.stop();
});

test("quality ratios retain wide integer accuracy and never invent a zero-denominator rate", () => {
  assert.equal(exactRatio("9007199254740993001","1000",2,"en-US"),"9,007,199,254,740,993.00");
  assert.equal(exactRatio("1","3",3,"en-US"),"0.333");
  assert.equal(exactRatio("2","3",2,"de-DE"),"0,67");
  assert.equal(exactRatio("0","1",2,"en-US"),"0.00");
  assert.equal(exactRatio("1","0"),null);
});

test("comparison preserves signed exact money and refuses business changes with incomplete coverage", () => {
  const money=comparisonText({absolute:{negative:true,magnitude:"9007199254740993001"},relative:{change:{negative:true,magnitude:"1"},baseline:"3"},unavailable:null},"money","en-US");
  assert.equal(money.absolute,"−USD 9007199.254740993001");
  assert.equal(money.percent,"−33.33%");
  assert.deepEqual(comparisonText({absolute:{negative:false,magnitude:'10'},relative:null,unavailable:'ZERO_BASELINE'},'count','en-US'),{absolute:'+10',percent:null,unavailable:'ZERO_BASELINE'});
  for(const reason of ["INCOMPLETE_COVERAGE","MISSING_METRIC","ZERO_BASELINE"]) {
    const value=comparisonText({absolute:null,relative:null,unavailable:reason},"count");
    assert.deepEqual(value,{absolute:null,percent:null,unavailable:reason});
  }
});

test("approximate quality exposes bucket bounds, overflow and low-sample evidence", () => {
  assert.deepEqual(quantileRange({lower_ms:900,upper_ms:945,overflow:false,unstable:true,sample_count:1,rank:1},"en-US"),{text:"≈ 900–945 ms",overflow:false,unstable:true});
  assert.deepEqual(quantileRange({lower_ms:86400001,upper_ms:null,overflow:true,unstable:false,sample_count:1000,rank:990},"en-US"),{text:"≥ 86,400,001 ms",overflow:true,unstable:false});
  assert.equal(quantileRange(null),null);
});

test("record return scopes close unknown parameters and reject malformed absolute ranges",()=>{
  const query=absoluteStatisticsQuery(page);query.set('redirect','https://example.invalid');
  const result=statisticsBacklinkQuery(query.toString());
  assert.equal(result.redirect,undefined);assert.equal(result.st_api_key,page.filters.api_key_id);
  for(const value of [undefined,['st_time=ABSOLUTE'],'st_time=ABSOLUTE','st_time=ABSOLUTE&st_from_ms=10&st_to_ms=1','st_time=ABSOLUTE&st_from_ms=NaN&st_to_ms=100','st_time=ABSOLUTE&st_from_ms=0&st_to_ms=9007199254740993']) assert.equal(statisticsBacklinkQuery(value),null);
});

test("runtime drilldown freezes the actual snapshot window and executed provider",()=>{
  for(const [window,duration] of Object.entries({'15m':900000,'1h':3600000,'6h':21600000,'24h':86400000})) {
    const query=providerRuntimeStatisticsQuery({window,generated_at:1791000000456},'9007199254740993');
    const selection=decodeStatisticsSelection(query.toString(),'USAGE');
    assert.deepEqual(selection.time,{kind:'ABSOLUTE',range:{start_ms:1791000000456-duration,end_ms:1791000000456}});
    assert.deepEqual(selection.filters,{provider_id:'9007199254740993'});assert.equal(selection.view,'COMPONENT');
  }
});

test("account invalidation clears old scope and refuses an uncancellable late response",async()=>{
  let resolveRead;let signal;
  const controller=createStatisticsQueryState('USAGE',{
    now:()=>1,isVisible:()=>true,subscribeVisibility:()=>()=>{},setInterval:()=>1,clearInterval:()=>{},
    fetchContext:async()=>({timezone:'UTC',operations_definition:{statistics_epoch:3,quality_version:1,histogram_version:1}}),
    resolveRange:async()=>{throw Error('not used')},queryHome:async()=>{throw Error('not used')},
    queryUsage:(_input,nextSignal)=>{signal=nextSignal;return new Promise(yes=>resolveRead=yes)},
  },decodeStatisticsSelection(absoluteStatisticsQuery(page).toString(),'USAGE'));
  controller.start();await new Promise(yes=>setImmediate(yes));
  controller.invalidateAccount();assert.equal(signal.aborted,true);
  resolveRead({...page,current:{...page.current,trend:[]},timezone:'UTC'});await new Promise(yes=>setImmediate(yes));
  const state=controller.snapshot();assert.equal(state.data,null);assert.equal(state.context,null);assert.equal(state.phase,'IDLE');
  assert.deepEqual(state.applied.filters,{});assert.equal(state.applied.time.kind,'PRESET');controller.stop();
});
