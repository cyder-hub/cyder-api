import test from "node:test";
import assert from "node:assert/strict";
import {adminTimeForRange,exactRatio,statisticsBacklinkQuery,providerRuntimeStatisticsQuery,providerRuntimeRecordsQuery,providerRuntimeRange} from "../src/utils/operationsStatisticsPresentation.ts";
import {parseRecordRouteState,buildRecordListParams,buildOperationsHistoryScope} from "../src/pages/record/composables/useRecordQuery.ts";
import {parseAdminQuery,encodeAdminQuery} from "../src/composables/adminStatisticsQuery.ts";
import {ADMIN_STATISTICS_DEFINITION as definition} from "../src/services/types/adminStatistics.ts";
test("runtime entrances and record return scope retain one exact snapshot range in the configured timezone",()=>{
  for(const [window,duration] of Object.entries({"15m":900000,"1h":3600000,"6h":21600000,"24h":86400000})){
    const snapshot={window,generated_at:1791000000456},id="9007199254740993";
    const range=providerRuntimeRange(snapshot);assert.deepEqual(range,{start_ms:1791000000000-duration,end_ms:1791000000000});
    const native=providerRuntimeStatisticsQuery(snapshot,id,"Asia/Shanghai"),selected=parseAdminQuery(native);
    assert.deepEqual(selected.time,adminTimeForRange(range,"Asia/Shanghai"));assert.equal(selected.filters.provider_id,id);assert.equal(selected.view,"COMPONENT");assert.equal(selected.order,"COST");
    const record=providerRuntimeRecordsQuery(snapshot,id,"Asia/Shanghai");
    const params=buildRecordListParams(parseRecordRouteState(record).filters);
    assert.equal(params.received_at_from,range.start_ms);assert.equal(params.received_at_to,range.end_ms);assert.equal(params.provider_id,id);
    assert.deepEqual(statisticsBacklinkQuery(record.statistics_scope),Object.fromEntries(native));
    assert.equal("st_metric" in Object.fromEntries(native),false);
  }
});
test("historical record candidates preserve all common AND conditions and exact User/Key identities",()=>{
  const raw={received_at_from:"1790985600000",received_at_to:"1791000000000",provider_id:"9007199254740993",model_id:"9007199254740994",primary_model_id:"3",logical_model_id:"4",user_id:"5",api_key_id:"9223372036854775807",api_id:"responses",downstream_protocol:"RESPONSES",operation:"CONVERSATION",status:"ERROR",response_mode:"STREAMING",source:"FORMAL_DIAGNOSTIC",failure_category:"NETWORK",view:"COMPONENT"};
  const scope=buildOperationsHistoryScope(parseRecordRouteState(raw).filters,{timezone:"Asia/Shanghai",server_time_ms:1791000000000});
  assert.deepEqual(scope.time,adminTimeForRange({start_ms:1790985600000,end_ms:1791000000000},"Asia/Shanghai"));assert.equal(scope.as_of_ms,1791000000000);assert.deepEqual(scope.expected_definition,definition);
  assert.deepEqual(scope.filters,{provider_id:raw.provider_id,physical_model_id:raw.model_id,primary_model_id:"3",logical_model_id:"4",user_id:"5",api_key_id:raw.api_key_id,channel_api:"responses",protocol:"RESPONSES",operation:"CONVERSATION",status:"ERROR",response_mode:"STREAMING",source:"FORMAL_DIAGNOSTIC",failure_category:"NETWORK"});
  assert.equal(scope.view,"COMPONENT");
  const fallback=buildOperationsHistoryScope(parseRecordRouteState({}).filters,{timezone:"UTC",server_time_ms:10000});assert.deepEqual(fallback.time,{kind:"PRESET",preset:"LAST_THIRTY_DAYS"});
});
test("custom return scopes close unknown fields, reject old absolute contracts and preserve repeated DST hours",()=>{
  const time=adminTimeForRange({start_ms:Date.parse("2026-11-01T05:30:00Z"),end_ms:Date.parse("2026-11-01T06:30:00Z")},"America/New_York");
  assert.equal(time.start_local,time.end_local);assert.equal(time.start_offset_seconds,-14400);assert.equal(time.end_offset_seconds,-18000);
  const raw=encodeAdminQuery({...parseAdminQuery({}),time,filters:{api_key_id:"9223372036854775807"}}),query=new URLSearchParams({...raw,redirect:"https://example.invalid"});
  assert.deepEqual(statisticsBacklinkQuery(query.toString()),raw);
  for(const value of [undefined,["st_time=CUSTOM"],"st_time=ABSOLUTE&st_from_ms=0&st_to_ms=1000","st_time=CUSTOM&st_start=invalid&st_end=invalid"])assert.equal(statisticsBacklinkQuery(value),null);
});
test("personal quality ratios retain wide integer accuracy and never invent a zero-denominator rate",()=>{
  assert.equal(exactRatio("9007199254740993001","1000",2,"en-US"),"9,007,199,254,740,993.00");assert.equal(exactRatio("1","3",3,"en-US"),"0.333");assert.equal(exactRatio("2","3",2,"de-DE"),"0,67");assert.equal(exactRatio("0","1",2,"en-US"),"0.00");assert.equal(exactRatio("1","0"),null);
});
