#!/usr/bin/env node
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { productionConsole, wait } from './helpers/productionConsole.mjs';
import { createEmptyPricingV4Editor, buildPricingV4Payload } from '../../src/pages/rate-card/composables/pricingProfileV4Editor.ts';
const upstream = createServer(async (req, res) => {
  for await (const _ of req) {}
  res.writeHead(200, {'content-type':'application/json'});
  res.end(JSON.stringify({id:'chatcmpl-local',object:'chat.completion',created:Math.floor(Date.now()/1000),model:'history-upstream',choices:[{index:0,message:{role:'assistant',content:'local history response'},finish_reason:'stop'}],usage:{prompt_tokens:10,completion_tokens:2,total_tokens:12}}));
});
await new Promise(yes=>upstream.listen(0,'127.0.0.1',yes));
const env = await productionConsole({controlledClock:true});
const {api,ok}=env; const report={task:31,passed:false,production_router:true,checks:[]}; let tab;
try {
  const password='Phase1 history administrator password 123';
  let access=ok(await api('POST','/api/auth/bootstrap',{password}),'bootstrap').access_token;
  const now=Date.now(), effective=now-60000;
  const editor=createEmptyPricingV4Editor('CONVERSATION');editor.base.items=editor.base.items.filter(i=>i.selectorId==='request');editor.base.items[0].flatPrimaryAmount='0.01';editor.effectiveFromUtc=new Date(effective).toISOString();
  const built=buildPricingV4Payload(editor,'CONVERSATION',now-86400000);assert.equal(built.ok,true);
  const card=ok(await api('POST','/api/admin/rate-card',{name:'Historical actual price',description:null,scene:'CONVERSATION',currency_code:'USD',pricing_schema_version:4,effective_from:built.effectiveFrom,schedule_id:null,pricing:built.pricing},access),'Rate Card');
  const provider=ok(await api('POST','/api/admin/provider',{name:'Original Provider',provider_key:'history-provider',channel_type:'OPENAI',channel_config:{channel_type:'OPENAI',config:{base_url_override:`http://127.0.0.1:${upstream.address().port}/v1`,use_proxy:false,generation_api_policy:{default_api:'chat_completions',disabled_apis:[]}}}},access),'Provider');
  const cred=ok(await api('POST',`/api/admin/provider/${provider.id}/credentials`,{api_key:'synthetic-history-upstream-original',description:null},access),'Provider credential');
  ok(await api('POST','/api/admin/model',{provider_id:provider.id,public_name:'history-model',upstream_model_name:'history-upstream',capabilities:['CONVERSATION'],default_image_tool_model_id:null,is_enabled:true,direct_access_enabled:true,billing_profiles:[{scene:'CONVERSATION',accounting_mode:'COST_ONLY',rate_card_id:card.id}]},access),'model');
  env.advanceToRealTime();access=ok(await api('POST','/api/auth/login/password',{username:'admin',password}),'fresh session').access_token;
  const approve=async scope=>ok(await api('POST','/api/auth/reauth',{scope,method:'password',password},access),scope).approval_ticket;
  const makeUser=async username=>ok(await api('POST','/api/admin/user',{username,nickname:username,currency_code:'USD',opening_balance_micros:0,approval_ticket:await approve('user_create')},access),'User');
  const alice=await makeUser('historyalice'), bob=await makeUser('historybob');
  const aliceAccess=ok(await api('POST','/api/auth/login/password',{username:'historyalice',password:alice.password}),'Alice session').access_token;
  const bobAccess=ok(await api('POST','/api/auth/login/password',{username:'historybob',password:bob.password}),'Bob session').access_token;
  const group=ok(await api('POST','/api/admin/user-groups',{name:'History allow',default_action:'ALLOW',rules:[],is_enabled:true},access),'Group').state;
  for(const user of [alice,bob])ok(await api('PATCH',`/api/admin/user/${user.user.id}/groups`,{add_group_ids:[group.id],remove_group_ids:[]},access),'membership');
  const issue=async token=>ok(await api('POST','/api/me/keys',{name:'Original Key',description:null,expires_at:null},token),'Key');
  const first=await issue(aliceAccess), other=await issue(bobAccess);
  const send=async key=>{const r=await fetch(`${env.base}/ai/chat/completions`,{method:'POST',headers:{Authorization:`Bearer ${key}`,'Content-Type':'application/json'},body:JSON.stringify({model:'history-provider/history-model',messages:[{role:'user',content:'hello history'}]})});const data=await r.json();assert.equal(r.status,200,JSON.stringify(data));};
  const records=async token=>ok(await api('GET','/api/me/request-records?limit=20',undefined,token),'records');
  await send(first.api_key);await wait(async()=>(await records(aliceAccess)).total===1,'first durable record');
  const old=(await records(aliceAccess)).items[0];
  const rotated=ok(await api('POST',`/api/me/keys/${first.key.id}/rotate`,{expected_revision:first.key.revision},aliceAccess),'rotation');
  ok(await api('PUT',`/api/admin/user/${alice.user.id}/keys/${first.key.id}`,{expected_revision:rotated.key.revision,name:'Current Key',description:null,is_enabled:true,expires_at:null},access,{'X-Cyder-Approval':await approve('secret_governance')}),'Key rename');
  ok(await api('PUT',`/api/admin/provider/${provider.id}`,{expected_revision:provider.revision,name:'Current Provider',is_enabled:provider.is_enabled,credential_selection_mode:provider.credential_selection_mode,channel_type:provider.channel_type,channel_config:provider.channel_config},access),'Provider rename');
  ok(await api('POST',`/api/admin/provider/${provider.id}/credentials`,{api_key:'synthetic-history-upstream-replacement',description:null},access),'replacement credential');
  ok(await api('PUT',`/api/admin/provider/${provider.id}/credentials/${cred.id}`,{expected_revision:cred.revision,is_enabled:false,description:null},access),'disable original credential');
  await send(rotated.api_key);await send(other.api_key);
  await wait(async()=>(await records(aliceAccess)).total===2&&(await records(bobAccess)).total===1,'durable rotated and other-owner records');
  const key=ok(await api('GET','/api/me/keys',undefined,aliceAccess),'current key').items.find(k=>k.id===first.key.id);
  ok(await api('POST',`/api/me/keys/${key.id}/revoke`,{expected_revision:key.revision},aliceAccess),'revoke');
  const rows=(await records(aliceAccess)).items;assert.equal(new Set(rows.map(r=>r.key_mask)).size,2);assert.ok(rows.every(r=>r.key_name==='Current Key'));
  const otherId=(await records(bobAccess)).items[0].request_id;assert.equal((await api('GET',`/api/me/request-records/${otherId}`,undefined,aliceAccess)).status,404);
  const details=[];
  for(const row of rows){const detail=ok(await api('GET',`/api/admin/request-records/${row.request_id}`,undefined,access),'management detail');assert.equal(detail.provider_name,'Current Provider');assert.equal(detail.api_key_mask,row.key_mask);assert.equal(detail.cost_components[0].rate_card_version_id,card.versions[0].id);assert.equal(detail.cost_components[0].rate_card_effective_from,effective);details.push(detail);}
  assert.equal(new Set(details.map(r=>r.api_key_id)).size,1);assert.equal(details[0].api_key_id,first.key.id);assert.equal(new Set(details.map(r=>r.provider_credential_mask)).size,2);
  report.checks.push('real requests retain distinct consumer/upstream masks across rotation and revocation, with one Key Root and current labels','saved V4 version and effective_from survive query; other User detail returns 404');
  tab=await env.tab();await tab.viewport(1440,1000);await tab.login('admin',password);
  await tab.navigate('/app/admin/record');await tab.wait(`Boolean(document.querySelector('tr[data-record-id="${old.request_id}"]'))`,'management history row');
  await tab.click(`tr[data-record-id="${old.request_id}"]`);await tab.wait('Boolean(document.querySelector("[data-record-key-mask]"))','management detail');
  assert.equal(await tab.eval('document.querySelector("[data-record-key-mask]").textContent.includes('+JSON.stringify(first.key.key_mask)+')'),true);
  assert.equal(await tab.eval('document.querySelector("[data-record-provider-mask]").textContent.includes('+JSON.stringify(cred.key_mask)+')'),true);
  assert.equal(await tab.eval('document.querySelector("[data-record-price-lineage]").textContent.includes('+JSON.stringify(String(card.versions[0].id))+')'),true);
  await tab.screenshot('phase1-management-history');await tab.navigate('/app/account');await tab.wait(`Boolean(document.querySelector('button[aria-label="Account menu"]'))`,'account menu after detail');await tab.logout();await tab.login('historyalice',alice.password);
  await tab.navigate(`/app/account/records?request_id=${old.request_id}`);await tab.wait('Boolean(document.querySelector("[data-self-record-key]"))','own history detail');
  assert.equal(await tab.eval('document.querySelector("[data-self-record-key]").textContent.includes('+JSON.stringify(first.key.key_mask)+')'),true);
  assert.equal(await tab.eval('document.body.innerText.includes('+JSON.stringify(cred.key_mask)+')'),false);
  await tab.wait('document.body.innerText.includes("No rule-hit summary was retained")','absent hit summary');
  await tab.screenshot('phase1-personal-history');await tab.navigate(`/app/account/records?request_id=${otherId}`);
  await tab.wait('document.body.innerText.includes("unavailable")','foreign history link unavailable');
  await tab.viewport(390,844);await tab.navigate('/app/account/records');await tab.wait('Boolean(document.querySelector("[data-self-record-item]"))','mobile records');
  assert.equal(await tab.eval('document.documentElement.scrollWidth<=innerWidth'),true);assert.deepEqual(tab.errors,[]);
  report.checks.push('actual management and own history browser show captured masks; personal view excludes upstream mask','absent hit summary remains unknown, foreign deep link unavailable, mobile layout fits');report.passed=true;
}catch(error){if(tab)await tab.screenshot('phase1-task31-failure').catch(()=>{});throw error;}
finally{writeFileSync(join(env.artifactDir,'phase1-task31-report.json'),JSON.stringify(report,null,2));await env.close();await new Promise(yes=>upstream.close(yes));console.log(JSON.stringify({...report,artifacts:env.artifactDir}));}
