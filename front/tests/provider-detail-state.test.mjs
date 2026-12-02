import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createProviderDetailState, providerDetailId } from '../src/pages/provider-detail/composables/providerDetailState.ts';
import { acceptAccountSubject, clearAccountSubject } from '../src/services/accountScope.ts';
const subject={user_id:1,username:'manager',nickname:'',role:'manager',is_enabled:true};
const deferred=()=>{let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b;});return{promise,resolve,reject};};
const detail=(id,count=0)=>({provider:{id,name:`Provider ${id}`},models:Array.from({length:count},(_,n)=>({id:n+1})),provider_credentials:Array.from({length:60},(_,n)=>({id:n})),request_patch_variants:[]});
test('D02: slow A is aborted, erased and cannot replace B after a route change',async()=>{
 acceptAccountSubject(subject);const a=deferred(),b=deferred(),signals=[];
 const state=createProviderDetailState((id,signal)=>{signals.push(signal);return(id===1?a:b).promise;});
 const pa=state.load(1);assert.equal(state.loading.value,true);const pb=state.load(2);assert.equal(signals[0].aborted,true);assert.equal(state.detail.value,null);
 b.resolve(detail(2,101));await pb;a.resolve(detail(1,2));await pa;assert.equal(state.detail.value.provider.id,2);assert.equal(state.loading.value,false);state.dispose();clearAccountSubject();
});
test('D03: models paginate 50/50/1, credentials stay whole, pages clamp and reset',async()=>{
 const state=createProviderDetailState(async id=>detail(id,101));await state.load(1);
 assert.equal(state.shownModels.value.length,50);assert.equal(state.modelPages.value,3);state.setModelPage(2);assert.equal(state.shownModels.value.length,50);state.setModelPage(3);assert.equal(state.shownModels.value.length,1);
 assert.equal(state.detail.value.provider_credentials.length,60);state.detail.value=detail(1,2);assert.equal(state.modelPage.value,1);state.setModelPage(999);assert.equal(state.modelPage.value,1);
 await state.load(2);assert.equal(state.modelPage.value,1);state.dispose();
});
test('D08: 404, 403 and read failures expose safe states and never retry automatically',async()=>{
 for(const [status,expected] of [[404,'NOT_FOUND'],[403,'FORBIDDEN'],[500,'FAILED']]){
 let calls=0;const state=createProviderDetailState(async()=>{calls++;throw {response:{status},message:'<secret>'};});await state.load(1);assert.equal(state.error.value,expected);assert.equal(state.detail.value,null);assert.equal(calls,1);state.dispose();
 }
});
test('D08: logout/identity switch immediately cancels reads and late data stays erased',async()=>{
 acceptAccountSubject(subject);const a=deferred();let signal;const state=createProviderDetailState((_id,s)=>{signal=s;return a.promise;});const load=state.load(1);acceptAccountSubject({...subject,user_id:2});assert.equal(signal.aborted,true);assert.equal(state.detail.value,null);a.resolve(detail(1));await load;assert.equal(state.detail.value,null);state.dispose();clearAccountSubject();
});
test('invalid IDs and disposed loaders never send a detail request; mismatched owner is rejected',async()=>{
 for(const value of ['', '0','-1','1e3','9007199254740993',['1'],undefined])assert.equal(providerDetailId(value),null);
 assert.equal(providerDetailId('123'),123);let calls=0;const state=createProviderDetailState(async()=>{calls++;return detail(2);});await state.load(null);assert.equal(calls,0);await state.load(1);assert.equal(state.error.value,'FAILED');state.dispose();await state.load(2);assert.equal(calls,1);
});
test('D04/D07: five long-page sections use shared reads, metrics and model facts without write controls',async()=>{
 const root=new URL('../src/pages/provider-detail/',import.meta.url);const [page,models,patches]=await Promise.all(['ProviderDetailPage.vue','components/ProviderDetailModels.vue','components/ProviderDetailPatches.vue'].map(path=>readFile(new URL(path,root),'utf8')));
 for(const id of ['base','allowance','models','credentials','request-patch'])assert.match(page,new RegExp(`id="${id}"`));
 assert.doesNotMatch(`${page}\n${models}\n${patches}`,/Tabs|reveal|explain|createProvider\(|deleteProvider\(|updateProvider\(|overflow-y|max-h-|h-\[|fetch\(/);
 assert.match(page,/@click="balances.queryBalances\(detail.provider.id\)"/);assert.match(page,/ProviderAllowanceDetails/);assert.match(models,/ProviderModelLogicalLinks/);assert.match(patches,/formatRequestPatchValueForDisplay/);
 assert.doesNotMatch(page.slice(page.indexOf('id="credentials"')),/Pagination/);
 assert.match(page,/balances.cancelScope/);assert.match(page,/state.dispose/);
});
