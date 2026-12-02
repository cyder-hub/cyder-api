import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { canReadModelDirectory, canAcceptDiscovery, discoveryCredentialOptions, discoveryRows, failedImportSelection, mergeImportResults, reconcileDiscoveryModels, selectDiscoveryPage, selectableDiscoveryEntry, settledImportIds, toggleDiscoverySelection } from "../src/pages/provider-edit/composables/modelDiscoveryState.ts";

const entry=(id,patch={})=>({id,issue:null,existing_model_id:null,existing_model_revision:null,public_name_conflict:false,...patch});
const result=(models,patch={})=>({provider_id:1,provider_revision:2,credential_id:3,channel_type:"OPENAI",public_catalog:false,completeness:"COMPLETE",reason:null,upstream_status:null,pages_read:1,duplicates:0,missing_ids:0,models,...patch});

test("directory credentials reuse compatible enabled saved choices and preserve credential IDs",()=>{
  const keys=[{id:10,provider_id:1,credential_form:"API_KEY",description:"first",key_mask:"key****1234",revision:1,is_enabled:true},{id:20,provider_id:1,credential_form:"API_KEY",description:"disabled",is_enabled:false},{id:30,provider_id:1,credential_form:"VERTEX_SERVICE_ACCOUNT",description:"wrong form",is_enabled:true},{id:40,provider_id:1,credential_form:"API_KEY",description:null,key_mask:"other****4567",revision:1,is_enabled:true}];
  const options=discoveryCredentialOptions(keys,"API_KEY");
  assert.deepEqual(options.map(option=>option.value),["10","40"]);
  assert.match(options[1].label,/other\*\*\*\*4567/);
  assert.equal(discoveryCredentialOptions(keys.slice(0,1),"API_KEY").length,1);
});

test("only complete unbound valid entries can be selected and local search never selects hidden rows",()=>{
  const rows=[entry("Org/Model-V1"),entry("exists",{existing_model_id:12}),entry("invalid",{issue:"INVALID_NAME"}),entry("conflict",{public_name_conflict:true}),entry("second")];
  const complete=result(rows);let selected=new Set();
  assert.deepEqual(discoveryRows(complete," org/model ",true).map(row=>row.id),["Org/Model-V1"]);
  assert.equal(selected.size,0);
  for(const row of rows.slice(1,4))assert.equal(selectableDiscoveryEntry(complete,row),false);
  selected=selectDiscoveryPage(selected,complete,[rows[0]]).selection;
  assert.deepEqual([...selected],["Org/Model-V1"]);
  assert.equal(discoveryRows(complete,"",false).length,5);
  assert.equal(discoveryRows(complete,"",true).length,4);
  assert.deepEqual([...selected],["Org/Model-V1"],"changing visible rows cannot implicitly select them");
  const incomplete=result(rows,{completeness:"INCOMPLETE",reason:"TIMEOUT"});
  assert.equal(selectableDiscoveryEntry(incomplete,rows[0]),false);
  assert.equal(selectDiscoveryPage(new Set(),incomplete,rows).selection.size,0);
  assert.equal(discoveryRows(result([]),"",true).length,0);
});

test("explicit row and page selection are bounded to 100 without partial or hidden selection",()=>{
  const rows=Array.from({length:101},(_,i)=>entry(String(i)));const response=result(rows);
  const hundred=selectDiscoveryPage(new Set(),response,rows.slice(0,100));assert.equal(hundred.selection.size,100);
  const overflow=toggleDiscoverySelection(hundred.selection,response,rows[100],true);assert.equal(overflow.limit,true);assert.equal(overflow.selection.size,100);
  assert.equal(selectDiscoveryPage(new Set(),response,rows).limit,true);assert.equal(selectDiscoveryPage(new Set(),response,rows).selection.size,0);
  assert.equal(toggleDiscoverySelection(hundred.selection,response,rows[0],false).selection.size,99);
  assert.equal(toggleDiscoverySelection(new Set(),response,rows[0],true,new Set([rows[0].id])).selection.size,0);
});

test("partial import retry retains successful and committed results and selects only unresolved failures",()=>{
  const outcome=(id,status,reason=null)=>({upstream_id:id,status,reason,model_id:status==="FAILED"?null:10,model_revision:status==="FAILED"?null:0});
  const previous=[outcome("created","CREATED"),outcome("exists","EXISTS"),outcome("committed","COMMITTED_SYNC_FAILED","RUNTIME_SYNC"),outcome("retry","FAILED","PERSISTENCE")];
  const response=result(previous.map(item=>entry(item.upstream_id)));
  assert.deepEqual([...failedImportSelection(previous,response,settledImportIds(previous))],["retry"]);
  const next=mergeImportResults(previous,[outcome("retry","CREATED"),outcome("created","FAILED","UNAVAILABLE")]);
  assert.equal(next.find(item=>item.upstream_id==="created").status,"CREATED");
  assert.equal(next.find(item=>item.upstream_id==="committed").status,"COMMITTED_SYNC_FAILED");
  assert.equal(next.find(item=>item.upstream_id==="retry").status,"CREATED");
  assert.equal(failedImportSelection(next,response,settledImportIds(next)).size,0);
  assert.equal(next.length,4);
});

test("saved refresh reconciles exact upstream matches and public collisions without importing aliases or metadata",()=>{
  const response=result([entry("Org/Model-V1"),entry("case"),entry("name-conflict"),entry("Case")]);
  const refreshed=reconcileDiscoveryModels(response,[{id:22,revision:3,public_name:"alias",upstream_model_name:"Org/Model-V1"},{id:23,revision:4,public_name:"name-conflict",upstream_model_name:"other"},{id:24,revision:0,public_name:"Case",upstream_model_name:"Case"}]);
  assert.equal(refreshed.models[0].existing_model_id,22);assert.equal(refreshed.models[0].existing_model_revision,3);
  assert.equal(refreshed.models[1].existing_model_id,null);assert.equal(refreshed.models[1].public_name_conflict,false);
  assert.equal(refreshed.models[2].public_name_conflict,true);
  assert.equal(refreshed.models[3].existing_model_id,24);
  assert.equal(response.models[0].existing_model_id,null,"advisory refresh must not mutate the previous result");
});

test("provider credential dialog or request changes reject late asynchronous completions",async()=>{
  const ticket={serial:2,providerId:1,credential:"3"};
  assert.equal(canAcceptDiscovery(2,true,1,"3",ticket),true);
  for(const [serial,open,provider,key] of [[3,true,1,"3"],[2,false,1,"3"],[2,true,2,"3"],[2,true,1,"4"]])assert.equal(canAcceptDiscovery(serial,open,provider,key,ticket),false);
  let resolve;const late=new Promise(r=>{resolve=r});const values=[];
  const completed=late.then(value=>{if(canAcceptDiscovery(3,true,1,"3",ticket))values.push(value)});
  resolve("old provider directory");await completed;assert.deepEqual(values,[]);
});

test("dialog uses saved context primitives cancellation explicit defaults and safe uncertain-result refresh",async()=>{
  const [dialog,list,service]=await Promise.all(["../src/pages/provider-edit/components/ProviderModelDiscoveryDialog.vue","../src/pages/provider-edit/components/ProviderModelList.vue","../src/services/providers.ts"].map(path=>readFile(new URL(path,import.meta.url),"utf8")));
  for(const primitive of ["DialogContent","DialogFooter","Checkbox","Label","SelectTrigger","Input","Table"])assert.match(dialog,new RegExp(primitive));
  assert.doesNotMatch(dialog,/<(?:input|select|button)\b/);
  assert.match(dialog,/controller\?\.abort/);assert.match(dialog,/canAcceptDiscovery/);assert.match(dialog,/onBeforeUnmount\(invalidate\)/);
  assert.match(dialog,/failedImportSelection/);assert.match(dialog,/settledImportIds/);assert.match(dialog,/resultUnknown/);assert.match(dialog,/needsReload\.value = true/);
  assert.match(dialog,/defaultImpact/);assert.match(dialog,/defaultPriceHint/);assert.doesNotMatch(dialog,/confirm\(/);
  assert.match(dialog,/md:hidden/);assert.match(dialog,/hidden.*md:block/);assert.match(dialog,/sm:flex-col/);
  assert.match(list,/ProviderModelDiscoveryDialog/);assert.match(list,/model_discovery\.supported/);assert.match(list,/editingData\.value\.models = detail\.models/);
  assert.match(service,/credential_id: credentialId/);assert.match(service,/expected_provider_revision: revision, upstream_ids: upstreamIds/);
  assert.doesNotMatch(service,/discovery_token|fetch\(/);
});


test("public Command catalogs work without a Key while Go uses a valid enabled saved selection",()=>{
 const publicDefinition={model_discovery:{supported:true,public_catalog:true}};
 const go={model_discovery:{supported:true,public_catalog:false}};
 assert.equal(canReadModelDirectory(publicDefinition,[],null),true);
 assert.equal(canReadModelDirectory(go,[],null),false);
 assert.equal(canReadModelDirectory(go,[{value:"7"}],"7"),true);
 assert.equal(canReadModelDirectory(go,[{value:"7"}],"8"),false);
 assert.equal(canReadModelDirectory({model_discovery:{supported:false,public_catalog:true}},[],null),false);
});
