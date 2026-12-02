import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createPinia, setActivePinia } from 'pinia';
import { useAuthStore } from '../src/store/authStore.ts';
import { useProviderBalanceStore } from '../src/store/providerBalanceStore.ts';
import { useProviderStore } from '../src/store/providerStore.ts';
const pending = () => { let resolve, reject; const promise = new Promise((a,b) => {resolve=a;reject=b;}); return { promise, resolve, reject }; };
const item = (id, value='0', status='SUCCESS') => ({provider_id:id, provider_revision:4, status, success_count:status==='SUCCESS'?1:0, partial_count:status==='PARTIAL'?1:0, failure_count:status==='FAILED'?1:0, keys:[], groups: status==='FAILED'?[]:[{group_id:'group-1',credential_ids:[id],aggregation:'SINGLE',metric:{metric_id:'wallet',scope:'ACCOUNT',state:'AVAILABLE',kind:'MONEY',data:{currency:'USD',remaining:value,categories:[]},error:null}}], error:status==='FAILED'?{code:'AUTH_FAILED',message:'<secret>',http_status:401}:null});
const batch = (items, completed_at=200) => ({started_at:completed_at-10,completed_at,items});
const value = (store,id) => store.itemsByProviderId[id]?.groups[0].metric.data.remaining;
const setup = () => {setActivePinia(createPinia()); return useProviderBalanceStore();};

test('A02: same scope shares one request; independent scopes coexist', async () => {
 const store=setup(), all=pending(), a=pending(), b=pending(); let calls=0;
 const loader=()=>{calls++;return all.promise;};
 const p=store.queryBalances(null,loader); const repeated=store.queryBalances(null,loader);assert.equal(repeated,p);
 const pa=store.queryBalances(1,()=>a.promise); const repeatedA=store.queryBalances(1,()=>assert.fail());assert.equal(repeatedA,pa);
 const pb=store.queryBalances(2,()=>b.promise); await Promise.resolve(); assert.equal(calls,1);
 all.resolve(batch([]));a.resolve(batch([item(1,'0')]));b.resolve(batch([item(2,'9')]));await Promise.all([p,pa,pb,repeated,repeatedA]);
 assert.equal(value(store,1),'0');assert.equal(value(store,2),'9');assert.equal(store.loading,false);store.$dispose();
});

test('A03: newer direct result survives an older all result and omission', async () => {
 for(const include of [true,false]) {
 const store=setup();await store.queryBalances(null,async()=>batch([item(1,'old'),item(2,'old')]));
 const a=pending(),b=pending();const pa=store.queryBalances(null,()=>a.promise);const pb=store.queryBalances(1,()=>b.promise);
 b.resolve(batch([item(1,'new')],400));await pb;a.resolve(batch([...(include?[item(1,'late')]:[]),item(2,'updated')],500));await pa;
 assert.equal(value(store,1),'new');assert.equal(value(store,2),'updated');store.$dispose();
 }
});

test('A04: newer all query wins even when an earlier direct query finishes last', async()=>{
 const store=setup();await store.queryBalances(null,async()=>batch([item(2,'kept')]));
 const a=pending(),b=pending();const pa=store.queryBalances(1,()=>a.promise),pb=store.queryBalances(null,()=>b.promise);
 b.resolve(batch([item(1,'new'),item(2,'fresh')]));await pb;a.resolve(batch([item(1,'late')]));await pa;
 assert.equal(value(store,1),'new');assert.equal(value(store,2),'fresh');
 await store.queryBalances(1,async()=>batch([item(1,'direct')]));assert.equal(value(store,2),'fresh');store.$dispose();
});

test('A05: configuration/delete invalidation cancels direct scope and rejects older all items',async()=>{
 const store=setup();await store.queryBalances(null,async()=>batch([item(1,'5'),item(2,'6')]));
 const a=pending(),b=pending();let signal;const pa=store.queryBalances(null,()=>a.promise),pb=store.queryBalances(1,s=>{signal=s;return b.promise;});await Promise.resolve();
 useProviderStore().notifyBalanceConfigurationChanged(1);assert.equal(signal.aborted,true);assert.equal(value(store,1),undefined);
 a.resolve(batch([item(1,'late'),item(2,'60')]));b.resolve(batch([item(1,'later')]));await Promise.all([pa,pb]);
 assert.equal(value(store,1),undefined);assert.equal(value(store,2),'60');store.$dispose();
});

test('A05: logout and identity changes abort every scope and block late refill',async()=>{
 for(const action of [auth=>auth.setAnonymous(),auth=>auth.setAuthenticated('token',{user_id:2,role:'manager',username:'second',nickname:'',is_enabled:true})]) {
 const store=setup(), auth=useAuthStore();const a=pending(),b=pending();const signals=[];
 const pa=store.queryBalances(null,s=>{signals.push(s);return a.promise;}),pb=store.queryBalances(1,s=>{signals.push(s);return b.promise;});await Promise.resolve();action(auth);
 assert.ok(signals.every(s=>s.aborted));assert.equal(store.loading,false);a.resolve(batch([item(1,'bad')]));b.resolve(batch([item(1,'bad')]));await Promise.all([pa,pb]);assert.deepEqual(store.itemsByProviderId,{});store.$dispose();
 }
});

test('A06: failures retain snapshot/time; partial replaces whole data; success clears stale',async()=>{
 const store=setup();await store.queryBalances(1,async()=>batch([item(1,'12.34')],200));
 await store.queryBalances(1,async()=>batch([item(1,null,'FAILED')],300));
 assert.equal(value(store,1),'12.34');assert.equal(store.attemptsByProviderId[1].snapshotAt,200);assert.equal(store.attemptsByProviderId[1].completedAt,300);assert.equal(store.attemptsByProviderId[1].stale,'QUERY_FAILED');
 await store.queryBalances(1,async()=>{throw Error('<secret>');});assert.equal(value(store,1),'12.34');assert.equal(store.attemptsByProviderId[1].error,'INTERNAL_ERROR');
 await store.queryBalances(1,async()=>batch([item(1,'4','PARTIAL')],400));assert.equal(value(store,1),'4');assert.equal(store.itemsByProviderId[1].groups.length,1);assert.equal(store.attemptsByProviderId[1].snapshotAt,400);
 await store.queryBalances(1,async()=>batch([item(1,'5')],500));assert.equal(store.attemptsByProviderId[1].stale,null);
 store.markStale(1);assert.equal(store.attemptsByProviderId[1].stale,'DIAGNOSTIC');assert.equal(store.attemptsByProviderId[1].snapshotAt,500);store.$dispose();
});

test('first failure is visible; session navigation reuses memory; fresh app is empty',async()=>{
 const store=setup();await store.queryBalances(9,async()=>batch([item(9,null,'FAILED')]));assert.equal(store.resultFor(9).status,'FAILED');assert.equal(useProviderBalanceStore().resultFor(9).status,'FAILED');
 setActivePinia(createPinia());assert.deepEqual(useProviderBalanceStore().itemsByProviderId,{});store.$dispose();
});

test('A10: mount, navigation, diagnostics and reset never schedule an allowance query',async()=>{
 const store=setup();let calls=0;await store.queryBalances(1,async()=>{calls++;return batch([item(1)]);});store.markStale(1);useProviderBalanceStore();await new Promise(resolve=>setTimeout(resolve,10));assert.equal(calls,1);
 const root=new URL('../src/',import.meta.url);
 const [page,cell,details,source]=await Promise.all(['pages/provider/ProviderPage.vue','pages/provider/components/ProviderBalanceCell.vue','pages/provider/components/ProviderBalanceDetails.vue','store/providerBalanceStore.ts'].map(p=>readFile(new URL(p,root),'utf8')));
 assert.match(page,/@click="queryBalances"/);assert.match(cell,/\$emit\('details'/);assert.match(details,/<Dialog /);
 assert.doesNotMatch(source,/localStorage|sessionStorage|setInterval|setTimeout/);assert.doesNotMatch(details,/error\.message|reveal/);store.$dispose();
});

test('all failed component metrics retain the actual safe error and previous balance snapshot',async()=>{
 for(const code of ['QUERY_PERMISSION_DENIED','AUTH_FAILED','INVALID_RESPONSE']){
 const store=setup();await store.queryBalances(1,async()=>batch([item(1,'19.713973328')],200));
 const failure={...item(1,null,'FAILED'),error:null,keys:[{credential_id:1,error:null,metrics:[{metric_id:'openrouter.account_balance.USD',kind:'MONEY',scope:'ACCOUNT',state:'FAILED',data:null,error:{code,http_status:403,message:'<private>'}}]}]};
 await store.queryBalances(1,async()=>batch([failure],300));
 assert.equal(store.attemptsByProviderId[1].error,code);
 assert.equal(store.attemptsByProviderId[1].snapshotAt,200);
 assert.equal(value(store,1),'19.713973328');
 assert.deepEqual(store.attemptsByProviderId[1].failedItem,failure);store.$dispose();
 }
});

test('access-token refresh for the same identity preserves the current session snapshot',async()=>{
 const store=setup(),auth=useAuthStore();const subject={user_id:1,role:'manager',username:'same',nickname:'',is_enabled:true};auth.setAuthenticated('first',subject);
 await store.queryBalances(1,async()=>batch([item(1,'8')]));auth.setAuthenticated('refreshed',{...subject});assert.equal(value(store,1),'8');store.$dispose();
});

test('responses cannot roll a known Provider revision backward',async()=>{
 const store=setup();await store.queryBalances(1,async()=>batch([item(1,'current')]));
 await store.queryBalances(1,async()=>batch([{...item(1,'old'),provider_revision:3}]));assert.equal(value(store,1),'current');store.$dispose();
});

test('a quota response started before diagnostic completion remains stale even if it finishes later',async()=>{
 const store=setup(),a=pending();const request=store.queryBalances(null,()=>a.promise);store.markStale(1);a.resolve(batch([item(1,'old observation'),item(2,'fresh')]));await request;
 assert.equal(store.attemptsByProviderId[1].stale,'DIAGNOSTIC');assert.equal(store.attemptsByProviderId[2].stale,null);
 await store.queryBalances(1,async()=>batch([item(1,'refreshed')]));assert.equal(store.attemptsByProviderId[1].stale,null);store.$dispose();
});
