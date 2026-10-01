import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { batchModelsFingerprint, buildBatchRequest, canAcceptBatch, defaultBatchDraft, mergeBatchResults, pruneBatchSelection, selectBatchPage, settledBatchIds, toggleBatchSelection } from "../src/components/model/modelBatchState.ts";
const model=(id,patch={})=>({id,provider_id:10,revision:2,public_name:`Model ${id}`,is_enabled:true,direct_access_enabled:true,capabilities:["CONVERSATION"],billing_profiles:[{id:50+id,version_id:60+id,revision:3,scene:"CONVERSATION",accounting_mode:"COST_ONLY",rate_card_id:null}],...patch});
const result=(id,status)=>({model_id:id,public_name:`Model ${id}`,provider_id:10,status,reason:status==="FAILED"?"PERSISTENCE":null,before:null,after:null});

test("page selection is explicit, bounded and removes hidden choices after filtering or paging",()=>{
 const rows=Array.from({length:101},(_,index)=>model(index+1));
 assert.equal(pruneBatchSelection(new Set([1,2,3]),rows.slice(1,2)).size,1);
 assert.deepEqual([...pruneBatchSelection(new Set([1,2]),rows.slice(50,100))],[]);
 const selected=selectBatchPage(new Set(),rows.slice(0,100),true);assert.equal(selected.selected.size,100);
 assert.equal(toggleBatchSelection(selected.selected,101,true).limit,true);assert.equal(toggleBatchSelection(selected.selected,1,false).selected.size,99);
 assert.equal(selectBatchPage(new Set(),rows,true).selected.size,0);assert.equal(selectBatchPage(new Set(),rows,true).limit,true);
 assert.equal(selectBatchPage(selected.selected,rows.slice(0,100),false).selected.size,0);
});
test("three-state switches preserve omission and explicit false with no card, name or capability patch",()=>{
 const draft=defaultBatchDraft();assert.equal(buildBatchRequest([model(1)],draft),null);assert.equal(buildBatchRequest([],draft),null);
 draft.enabled="OFF";
 const request=buildBatchRequest([model(1)],draft);assert.deepEqual(request,{kind:"MODEL_STATE",targets:[{model_id:1,expected_revision:2}],patch:{is_enabled:false}});
 assert.equal(Object.hasOwn(request.patch,"direct_access_enabled"),false);
 draft.direct="ON";assert.deepEqual(buildBatchRequest([model(1)],draft).patch,{is_enabled:false,direct_access_enabled:true});
 assert.equal(buildBatchRequest([model(1),model(1)],draft),null);assert.equal(buildBatchRequest(Array.from({length:101},(_,i)=>model(i)),draft),null);
});
test("accounting needs one scene and passes saved model/profile revisions while missing scenes remain server failures",()=>{
 const draft={...defaultBatchDraft(),kind:"ACCOUNTING",wallet:"OFF"};assert.equal(buildBatchRequest([model(1)],draft),null);draft.scene="CONVERSATION";
 const request=buildBatchRequest([model(1)],draft);assert.deepEqual(request,{kind:"ACCOUNTING",scene:"CONVERSATION",targets:[{model_id:1,expected_revision:2,expected_profile_revision:3}],patch:{wallet_debit_enabled:false}});
 draft.cost="ON";assert.deepEqual(buildBatchRequest([model(1)],draft).patch,{wallet_debit_enabled:false,cost_included:true});
 draft.scene="IMAGE_GENERATION";assert.equal(buildBatchRequest([model(1)],draft).targets[0].expected_profile_revision,0);
 assert.equal(Object.hasOwn(request.patch,"rate_card_id"),false);assert.equal(Object.hasOwn(request.patch,"is_enabled"),false);
});
test("selection patch scene revision and binding changes invalidate the preview signature",()=>{
 const draft={...defaultBatchDraft(),enabled:"OFF"};const baseline=JSON.stringify(buildBatchRequest([model(1)],draft));
 for(const [models,change] of [[[model(2)],draft],[[model(1)],{...draft,enabled:"ON"}],[[model(1,{revision:3})],draft],[[model(1)],{...draft,kind:"ACCOUNTING",scene:"CONVERSATION",cost:"OFF"}]])assert.notEqual(JSON.stringify(buildBatchRequest(models,change)),baseline);
 const fingerprint=batchModelsFingerprint([model(1)]);
 assert.notEqual(batchModelsFingerprint([model(1,{billing_profiles:[{...model(1).billing_profiles[0],revision:4}]})]),fingerprint);
 assert.notEqual(batchModelsFingerprint([model(1,{billing_profiles:[{...model(1).billing_profiles[0],rate_card_id:100}]})]),fingerprint);
});
test("partial retry retains applied noop and committed receipts and targets only failures with fresh revisions",()=>{
 const outcomes=[result(1,"APPLIED"),result(2,"NOOP"),result(3,"COMMITTED_SYNC_FAILED"),result(4,"FAILED")];
 assert.deepEqual([...settledBatchIds(outcomes)],[1,2,3]);
 const draft={...defaultBatchDraft(),enabled:"OFF"};assert.deepEqual(buildBatchRequest([model(1),model(2),model(3),model(4,{revision:5})],draft,settledBatchIds(outcomes)).targets,[{model_id:4,expected_revision:5}]);
 const merged=mergeBatchResults(outcomes,[result(4,"APPLIED"),result(3,"FAILED")]);assert.equal(merged.find(item=>item.model_id===3).status,"COMMITTED_SYNC_FAILED");assert.equal(merged.find(item=>item.model_id===4).status,"APPLIED");assert.equal(buildBatchRequest([model(1),model(2),model(3),model(4)],draft,settledBatchIds(merged)),null);
});
test("closed reopened changed provider and changed request contexts reject late replies",async()=>{
 const ticket={serial:1,context:"provider:10:1,2"};assert.equal(canAcceptBatch(1,true,ticket.context,ticket),true);
 for(const [serial,open,context] of [[2,true,ticket.context],[1,false,ticket.context],[1,true,"provider:20:1,2"],[1,true,"provider:10:1"]])assert.equal(canAcceptBatch(serial,open,context,ticket),false);
 let resolve;const pending=new Promise(r=>resolve=r);let applied=false;const completed=pending.then(()=>{if(canAcceptBatch(2,true,ticket.context,ticket))applied=true});resolve();await completed;assert.equal(applied,false);
});
test("both responsive lists share selection and preview with cancellation and no automatic submission",async()=>{
 const [dialog,bar,selection,library,provider,table,cards,service]=await Promise.all(["../src/components/model/ModelBatchDialog.vue","../src/components/model/ModelBatchSelectionBar.vue","../src/components/model/useModelBatchSelection.ts","../src/pages/model/ModelPage.vue","../src/pages/provider-edit/components/ProviderModelList.vue","../src/pages/model/components/ModelTable.vue","../src/pages/model/components/ModelCards.vue","../src/services/models.ts"].map(path=>readFile(new URL(path,import.meta.url),"utf8")));
 for(const file of [library,provider]){assert.match(file,/ModelBatchDialog/);assert.match(file,/ModelBatchSelectionBar/);assert.match(file,/useModelBatchSelection/);assert.match(file,/shownModels/);}
 for(const file of [dialog,bar,table,cards])assert.doesNotMatch(file,/<(?:input|select|button)\b/);
 assert.match(bar,/PaginationPrevious/);assert.match(bar,/PaginationNext/);
 assert.match(dialog,/previewSignature.value===requestSignature.value/);assert.match(dialog,/watch\(requestSignature/);assert.match(dialog,/batchModelsFingerprint\(props.models\)/);assert.match(dialog,/controller\?\.abort/);assert.match(dialog,/resultUnknown/);assert.match(dialog,/needsReload.value=true/);assert.match(dialog,/onBeforeUnmount\(invalidate\)/);
 assert.match(selection,/openedModels/);assert.match(selection,/if \(!open.value\).*pruneBatchSelection/);assert.match(selection,/watch\(context/);
 assert.doesNotMatch(dialog,/confirm\(/);assert.match(dialog,/@click="apply"/);assert.doesNotMatch(dialog,/setInterval|setTimeout/);
 assert.match(provider,/handleDeleteModel\(editingData.models.indexOf\(model\)\)/);
 assert.match(service,/batch-update\/preview/);assert.match(service,/signal/);
});

test("live selection retains the open result scope when a saved update removes filtered rows, then prunes on close",async()=>{
 const { computed,ref,nextTick }=await import("../node_modules/vue/dist/vue.runtime.esm-bundler.js");
 const { useModelBatchSelection }=await import("../src/components/model/useModelBatchSelection.ts");
 const rows=ref([model(1),model(2)]);const context=ref("library:enabled:page1");const selection=useModelBatchSelection(computed(()=>rows.value),computed(()=>context.value));
 selection.toggle(1,true);selection.toggle(2,true);selection.open.value=true;
 assert.deepEqual(selection.selectedModels.value.map(model=>model.id),[1,2]);
 rows.value=[];await nextTick();assert.deepEqual(selection.selectedModels.value.map(model=>model.id),[1,2],"an applied disable must not destroy its results scope");
 selection.open.value=false;assert.equal(selection.selected.value.size,0);assert.equal(selection.selectedModels.value.length,0);
 rows.value=[model(3)];await nextTick();selection.toggle(3,true);selection.open.value=true;context.value="provider:20:page1";
 assert.equal(selection.open.value,false);assert.equal(selection.selected.value.size,0);
});
