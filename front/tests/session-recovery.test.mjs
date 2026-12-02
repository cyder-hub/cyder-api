import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import ts from "typescript";
import { parse, compileScript } from "@vue/compiler-sfc";
import * as vue from "vue";
import * as credit from "../src/composables/creditAccountState.ts";
import * as userState from "../src/pages/user/userState.ts";
import * as scope from "../src/services/accountScope.ts";
import { createHttpAuthRefreshHandler, createProtectedManagerRequestGate } from "../src/services/httpAuthRefresh.ts";
import { newCreditOperationId } from "../src/composables/creditAccountState.ts";
const subject = {user_id:7,username:"synthetic",nickname:"synthetic",role:"admin",is_enabled:true};
function pending() { let resolve;const promise=new Promise(yes=>{resolve=yes});return {promise,resolve}; }
async function reauthModule(store) {
  const code = await readFile(new URL("../src/services/managerReauth.ts",import.meta.url),"utf8");
  const exports={};
  runInContext(ts.transpileModule(code,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,createContext({exports,require:name=>name==="../store/authStore.ts"?{useAuthStore:()=>store}:name==="./accountScope.ts"?scope:{}}));
  return exports;
}

test("an upgrade-revoked browser cookie clears the scope without replaying a financial write",async()=>{
  scope.clearAccountSubject();scope.acceptAccountSubject(subject);
  const signal=scope.accountScopeSignal();let retries=0,revocations=0;
  const handler=createHttpAuthRefreshHandler({recoverAccess:async()=>{throw {response:{status:401,data:{code:1402,msg:"invalid session"}}}},revokeSession:()=>{revocations++;scope.clearAccountSubject()},retryRequest:async()=>{retries++}});
  await assert.rejects(handler({config:{url:"/api/admin/user/7/wallet/adjustments",method:"post",data:{operation_id:"old-operation"}},response:{status:401,data:{code:1401,msg:"expired access"}}}));
  assert.equal(retries,0);assert.equal(revocations,1);assert.equal(signal.aborted,true);assert.equal(scope.currentAccountSubject(),null);
  scope.acceptAccountSubject(subject);assert.equal(retries,0);scope.clearAccountSubject();
});

test("a pending pre-login request fails its gate and is never queued for the next login",async()=>{
  scope.clearAccountSubject();const restore=pending();let lifecycle="restoring",token=null;
  const gate=createProtectedManagerRequestGate({getAccessToken:()=>token,getLifecycle:()=>lifecycle,restoreSession:()=>restore.promise});
  const waiting=gate({url:"/api/admin/user/7/wallet/adjustments",method:"post"});
  restore.resolve(false);await assert.rejects(waiting,{name:"ManagerAuthenticationRequiredError"});
  lifecycle="authenticated";token="fresh";scope.acceptAccountSubject(subject);
  const next=await gate({url:"/api/admin/user/7/wallet/adjustments",method:"post"});assert.equal(next.headers.Authorization,"Bearer fresh");scope.clearAccountSubject();
});

test("a stale reauthentication prompt cannot consume a new login ticket or send its old action",async()=>{
  scope.clearAccountSubject();scope.acceptAccountSubject(subject);const prompt=pending();let actions=0;
  const store={reauth:null,clearReauth(){this.reauth=null}};
  const module=await reauthModule(store);const stop=module.registerManagerReauthPresenter(()=>prompt.promise);
  const action=module.runWithManagerReauth("user_create",async()=>{actions++});
  scope.clearAccountSubject();scope.acceptAccountSubject(subject);
  const nextTicket={scope:"user_create",approval_ticket:"new-login-ticket",verified_until:Math.floor(Date.now()/1000)+300};store.reauth=nextTicket;
  prompt.resolve(true);await assert.rejects(action,{name:"AccountScopeSupersededError"});
  assert.equal(actions,0);assert.equal(store.reauth,nextTicket);stop();scope.clearAccountSubject();
});

test("each new manual adjustment draft receives a distinct UUID",()=>{
  const ids=new Set(Array.from({length:4},()=>newCreditOperationId()));assert.equal(ids.size,4);
  for(const id of ids)assert.match(id,/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
});

test("revocation closes the real wallet draft and a fresh login opens a new operation",async()=>{
  scope.clearAccountSubject();scope.acceptAccountSubject(subject);
  const file="../src/pages/user/UserDetailPage.vue",source=await readFile(new URL(file,import.meta.url),"utf8");
  const parsed=parse(source,{filename:file}),script=compileScript(parsed.descriptor,{id:"session-recovery-draft"}).content;
  const modules={vue:{...vue,onMounted(){},onUnmounted(){}},"vue-i18n":{useI18n:()=>({t:key=>key,locale:vue.ref("en")})},"vue-router":{useRoute:()=>({params:{id:"7"},query:{}}),useRouter:()=>({}),onBeforeRouteLeave(){}},"@/store/authStore":{useAuthStore:()=>({lifecycle:"authenticated",clearReauth(){}})},"@/services/accountScope":scope,"@/composables/creditAccountState":credit,"./userState":userState};
  const exports={};runInContext(ts.transpileModule(script,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText,createContext({exports,require:name=>modules[name]??{},AbortController}));
  const view=exports.default.setup({},{expose(){}});view.openWallet();const old=view.operationId.value;
  view.adjustmentAmount.value="250";view.adjustmentReason.value="old pending command";
  scope.clearAccountSubject();assert.equal(view.walletOpen.value,false);assert.equal(view.operationId.value,"");assert.equal(view.adjustmentAmount.value,"");assert.equal(view.adjustmentReason.value,"");view.stopScope();
  scope.acceptAccountSubject(subject);const fresh=exports.default.setup({},{expose(){}});fresh.openWallet();assert.notEqual(fresh.operationId.value,old);assert.equal(fresh.adjustmentAmount.value,"");fresh.stopScope();scope.clearAccountSubject();
});
