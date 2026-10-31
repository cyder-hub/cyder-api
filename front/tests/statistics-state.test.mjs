import test from "node:test";
import assert from "node:assert/strict";
import {createAdminStatisticsState} from "../src/composables/adminStatisticsBlocks.ts";
import {ADMIN_STATISTICS_DEFINITION as definition} from "../src/services/types/adminStatistics.ts";
import {parseAdminQuery,encodeAdminQuery} from "../src/composables/adminStatisticsQuery.ts";
const tick=()=>new Promise(resolve=>setImmediate(resolve));
test("synchronous current failures release the slot and local retry keeps every other terminal result",async()=>{
  let attempts=0;const calls=[];
  const read=kind=>async input=>{calls.push({kind,input});return kind==="models"?{total:"0",items:[]}:{marker:kind};};
  const controller=createAdminStatisticsState({generation:()=>1,blocked:()=>false,context:async()=>({definition}),resolve:async()=>({as_of_ms:10000,previous:{start_ms:0,end_ms:1000}}),
    current:input=>{calls.push({kind:"current",input});if(++attempts===1)throw Error("synchronous");return Promise.resolve({marker:"retried"});},
    previous:read("previous"),models:read("models"),analysis:read("analysis"),options:read("options")});
  controller.restoreUrl({st_user:"9007199254740993"},true);await tick();await tick();
  assert.equal(controller.state.current.status,"failure");assert.equal(controller.state.models.status,"success");assert.equal(controller.state.previous.status,"success");
  controller.retry("current");await tick();assert.equal(controller.state.current.data.marker,"retried");
  assert.equal(calls.filter(c=>c.kind==="models").length,1);assert.equal(calls.filter(c=>c.kind==="previous").length,1);
  assert.ok(calls.every(c=>c.input.as_of_ms===10000));controller.clear();
});
test("canonical native URLs retain committed independent conditions and discard retired controls",()=>{
  const raw={st_time:"PRESET",st_preset:"LAST_YEAR",st_view:"COMPONENT",st_provider:"9223372036854775807",st_model:"9007199254740993",st_primary:"3",st_logical:"4",st_user:"5",st_api_key:"6",st_source:"FORMAL_DIAGNOSTIC",st_response_mode:"STREAMING",st_failure:"NETWORK",st_order:"WALLET",st_direction:"ASC",st_grouping:"LOGICAL",st_limit:"100",st_offset:"100"};
  assert.deepEqual(encodeAdminQuery(parseAdminQuery(raw)),raw);
  const parsed=parseAdminQuery({...raw,st_metric:"COST",st_usage_details:"true",st_from_ms:"0",as_of_ms:"10000",draft:"unsubmitted"});
  assert.deepEqual(encodeAdminQuery(parsed),raw);
});
