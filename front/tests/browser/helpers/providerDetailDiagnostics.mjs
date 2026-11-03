import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { randomUUID } from 'node:crypto';
import { createCurrentRateCard, database, initializeFx, wait, delay } from './productionConsole.mjs';

/** Real formal execution from the detail UI; every charge is checked in native V24/ledger rows. */
export async function providerDetailDiagnostics(app, page, actors, access, messages) {
 const label=messages.providerEditPage.diagnostics, calls=[],quotaCalls=[],active=new Set(),intents=[];
 let mode='complete',fault=null,maximum=0;
 const server=createServer(async(req,res)=>{
  try {
   if(req.method==='GET'){
    assert.equal(req.url,'/diag/api/usage/token/');quotaCalls.push(req.url);res.writeHead(200,{'Content-Type':'application/json'});res.end(JSON.stringify({code:true,data:{unlimited_quota:false,total_available:25}}));return;
   }
   assert.equal(req.method,'POST');assert.ok(['/diag/v1/chat/completions','/openai/v1/chat/completions'].includes(req.url));
   let raw='';for await(const chunk of req)raw+=chunk;const body=JSON.parse(raw);
   calls.push({path:req.url,model:body.model,stream:body.stream===true,session:req.headers['x-opencode-session']??null});
   assert.ok(req.headers.authorization.startsWith('Bearer synthetic-detail-diagnostic-'));
   active.add(res);maximum=Math.max(maximum,active.size);res.on('close',()=>active.delete(res));
   if(mode==='pending'){res.writeHead(200,{'Content-Type':'application/json'});res.write('{"id":"pending-formal",');return;}
   if(mode==='failure'){res.writeHead(503,{'Content-Type':'application/json'});res.end(JSON.stringify({error:{message:'Synthetic controlled failure'}}));return;}
   res.writeHead(200,{'Content-Type':'application/json'});res.end(JSON.stringify({id:'detail-formal',object:'chat.completion',created:1,model:body.model,choices:[{index:0,message:{role:'assistant',content:'DIAGNOSTIC_OK'},finish_reason:'stop'}],usage:{prompt_tokens:2,prompt_tokens_details:{cached_tokens:0},completion_tokens:1,completion_tokens_details:{reasoning_tokens:0},total_tokens:3}}));
  }catch(error){fault=String(error);res.writeHead(500);res.end();}
 });
 await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
 const pids=[];let owner=actors.user.user_id;
 const facts=()=>database(app.dbPath,String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]);ids=json.loads(sys.argv[2]);uid=int(sys.argv[3]);marks=','.join('?' for _ in ids);rows=c.execute('SELECT r.request_id,r.request_source,r.status,d.record_format_version,CAST(d.primary_wallet_amount_picos AS TEXT),d.request_transform_status,d.response_transform_status FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.provider_id IN ('+marks+') ORDER BY r.record_id',ids).fetchall();debits=c.execute('SELECT r.request_id,CAST(t.amount_picos AS TEXT) FROM credit_transaction t JOIN request_record r ON r.record_id=t.request_record_id WHERE t.user_id=? AND t.kind=\'COST_DEBIT\' AND r.provider_id IN ('+marks+') ORDER BY t.id',[uid]+ids).fetchall();wallet=str(c.execute('SELECT available_amount_picos FROM credit_account WHERE user_id=?',(uid,)).fetchone()[0]);print(json.dumps({'rows':rows,'debits':debits,'wallet':wallet}));c.close()`,[JSON.stringify(pids),String(owner)]);
 const capture=event=>{const value=JSON.parse(event.data);if(value.method==='Network.requestWillBeSent'&&value.params.request.url.includes('/diagnostics/plan')){const payload=JSON.parse(value.params.request.postData);intents.push({intent:payload.intent,entry_kind:payload.entry_kind});}};
 page.ws.addEventListener('message',capture);
 try {
  await initializeFx(app,access.admin);
  const group=app.ok(await app.api('POST','/api/admin/user-groups',{name:'Synthetic detail diagnostics access',default_action:'ALLOW',rules:[],is_enabled:true},access.admin),'formal access');
  app.ok(await app.api('PATCH',`/api/admin/user/${owner}/groups`,{add_group_ids:[group.state.id],remove_group_ids:[]},access.admin),'consumer access');
  app.ok(await app.api('POST',`/api/admin/user/${owner}/wallet/adjustments`,{operation_id:randomUUID(),operation:'ADD',amount_micros:1_000_000,reason:'Isolated detail diagnostic funding'},access.admin),'funded consumer');
  const card=await createCurrentRateCard(app,access.admin,{name:'Detail exact diagnostic rate',scene:'CONVERSATION',currency_code:'USD',pricing_schema_version:5,pricing:{standard:{tier_mode:'NONE',base:{min_basis_quantity:'0',items:[{selector:{kind:'REQUEST_COUNT'},unit_price:{mode:'FLAT',amount_picos:'3000000000'},charge_trigger:'UPSTREAM_SUCCESS'}]},tiers:[]},scheduled:null}});
  const provider=app.ok(await app.api('POST','/api/admin/provider',{name:'Detail formal diagnostics',provider_key:'detail-formal-diagnostics',channel_type:'NEW_API',channel_config:{channel_type:'NEW_API',config:{base_url:`http://127.0.0.1:${server.address().port}/diag/`,use_proxy:false,generation_api_policy:{default_api:'chat_completions',disabled_apis:['responses','messages','generate_content']}}}},access.manager),'formal Provider');pids.push(provider.id);
  const credentials=[];for(const suffix of ['a','b'])credentials.push(app.ok(await app.api('POST',`/api/admin/provider/${provider.id}/credentials`,{api_key:`synthetic-detail-diagnostic-${suffix}`,description:`Formal Key ${suffix}`},access.manager),'formal credential'));
  const createModel=async(pid,index)=>app.ok(await app.api('POST','/api/admin/model',{provider_id:pid,public_name:`detail-formal-${index}`,upstream_model_name:`synthetic-detail-${index}`,capabilities:['CONVERSATION'],is_enabled:true,direct_access_enabled:true,billing_profiles:[{scene:'CONVERSATION',accounting_mode:'WALLET_AND_COST',rate_card_id:card.id}]},access.manager),'metered model');
  const models=[];for(let i=1;i<=51;i++)models.push(await createModel(provider.id,i));
  await page.logout();await page.login(actors.manager.username,actors.manager.password);await page.viewport(1440,1000);await page.navigate(`/app/admin/provider/${provider.id}`);
  await page.wait("document.querySelectorAll('[data-provider-model]').length===50",'formal detail first 50');
  const firstModelId=await page.eval("document.querySelector('[data-provider-model]').getAttribute('data-provider-model')");
  const visibleModel=models.find(model=>String(model.id)===firstModelId);assert.ok(visibleModel);
  const modelSelector=`[data-provider-model="${visibleModel.id}"] [data-diagnostic-status]`,credentialSelector=`[data-provider-credential="${credentials[0].id}"] [data-diagnostic-status]`;
  await page.click('#allowance button',messages.providerPage.balance.query);await wait(()=>quotaCalls.length===2,'two independent saved Key snapshots');
  const allowanceState=()=>page.eval(`(()=>{const store=document.querySelector('#app').__vue_app__.config.globalProperties.$pinia.state.value['provider-balance'];return store?JSON.parse(JSON.stringify({item:store.itemsByProviderId[${provider.id}],attempt:store.attemptsByProviderId[${provider.id}]})):null;})()`);
  await wait(async()=>{const snapshot=await allowanceState();return snapshot?.attempt?.snapshotAt!=null;},'completed allowance snapshot');
  const beforeDiagnostic=await allowanceState();assert.equal(beforeDiagnostic.attempt.stale,null);
  const opening=BigInt(facts().wallet);
  const initialSetting=app.ok(await app.api('GET','/api/admin/model-diagnostics/settings',undefined,access.admin),'initial diagnostic selection');
  if(initialSetting.default_api_key_id!==null)app.ok(await app.api('PUT','/api/admin/model-diagnostics/settings',{expected_revision:initialSetting.revision,default_api_key_id:null},access.admin),'clear isolated diagnostic selection');
  // No selected consumer is a formal blocker, never a free upstream probe.
  await page.click(modelSelector);await page.wait(`${JSON.stringify(modelSelector)} && document.querySelector(${JSON.stringify(modelSelector)})?.getAttribute('data-diagnostic-status')==='error'`,'unconfigured consumer blocked');
  assert.equal(calls.length,0);assert.equal(facts().rows.length,0);
  const key=app.ok(await app.api('POST','/api/me/keys',{name:'Detail selected consumer'},access.user),'consumer Key');
  const setting=app.ok(await app.api('GET','/api/admin/model-diagnostics/settings',undefined,access.admin),'diagnostic setting');
  app.ok(await app.api('PUT','/api/admin/model-diagnostics/settings',{expected_revision:setting.revision,default_api_key_id:key.key.id},access.admin),'admin selects existing consumer');
  await page.click(modelSelector);await wait(()=>facts().rows.length===1,'single model real commit');
  await page.wait(`document.querySelector(${JSON.stringify(modelSelector)})?.getAttribute('data-diagnostic-status')==='success'`,'single model result');
  await page.wait("!!document.querySelector('[data-diagnostic-billing]')",'diagnostic billing facts retained');
  assert.equal(await page.eval("document.querySelector('[data-diagnostic-facts]').textContent.includes('USD 0.003')"),true);
  assert.equal(await page.eval("!!document.querySelector('#allowance [data-diagnostic-billing]') || /\\b(tokens?|cost|consumption)\\b/i.test(document.querySelector('#allowance').textContent)"),false);
  await wait(async()=>(await allowanceState())?.attempt?.stale==='DIAGNOSTIC','diagnostic marks the retained snapshot stale');
  const afterDiagnostic=await allowanceState();assert.deepEqual(afterDiagnostic.item,beforeDiagnostic.item);assert.equal(afterDiagnostic.attempt.snapshotAt,beforeDiagnostic.attempt.snapshotAt);
  assert.equal(await page.eval("document.querySelector('#allowance').textContent.includes('25')"),true);
  assert.equal(await page.eval(`document.querySelector('#allowance').textContent.includes(${JSON.stringify(messages.providerPage.balance.stale)})`),false);assert.equal(quotaCalls.length,2);
  await page.click(credentialSelector);await page.wait("!!document.querySelector('[role=dialog] [role=combobox]')",'credential reference choice');
  await page.click('[role=dialog] [role=combobox]');await page.click('[role=option]',visibleModel.public_name);
  await page.wait(`!![...document.querySelectorAll('[role=dialog] button')].find(node=>node.textContent.trim()===${JSON.stringify(label.start)}&&!node.disabled)`,'reference preview ready');await page.click('[role=dialog] button',label.start);
  await wait(()=>facts().rows.length===2,'single credential real commit');
  const bulk=async(kind)=>{await page.click(kind==='models'?'#models button':'#credentials button',kind==='models'?label.checkAllModels:label.checkAllCredentials);await page.wait(`!![...document.querySelectorAll('[role=dialog] button')].find(node=>node.textContent.trim()===${JSON.stringify(label.start)}&&!node.disabled)`,'bulk formal preview');await page.click('[role=dialog] button',label.start);};
  await bulk('models');await wait(()=>facts().rows.length===53,'all 51 models beyond current page',60_000);assert.equal(calls.length,53);
  await bulk('credentials');await wait(()=>facts().rows.length===55,'both credentials use selected reference');assert.equal(calls.length,55);
  const advanced=async()=>{
   await page.click(`[data-provider-model="${visibleModel.id}"] button`,label.advancedAction);await page.wait("!!document.querySelector('[role=dialog] [role=checkbox]')",'advanced selection');
   for(const api of ['responses','messages','generate_content']){
    const exists=await page.eval(`(()=>{const node=[...document.querySelectorAll('[role=dialog] label')].find(node=>node.querySelector('span.font-mono')?.textContent===${JSON.stringify(api)});const checkbox=node?.querySelector('[role=checkbox]');if(checkbox?.getAttribute('aria-checked')!=='true')return false;checkbox.setAttribute('data-formal-api',${JSON.stringify(api)});return true})()`);if(exists)await page.click(`[data-formal-api="${api}"]`);
   }
   const cases=Object.keys(label.case).filter(id=>id!=='CONVERSATION_TEXT_NON_STREAMING');
   for(const id of cases){const exists=await page.eval(`(()=>{const node=[...document.querySelectorAll('[role=dialog] label')].find(node=>node.textContent.includes(${JSON.stringify(label.case[id])}));const checkbox=node?.querySelector('[role=checkbox]');if(checkbox?.getAttribute('aria-checked')!=='true')return false;checkbox.setAttribute('data-formal-case',${JSON.stringify(id)});return true})()`);if(exists)await page.click(`[data-formal-case="${id}"]`);}
   await page.click('[role=dialog] [role=combobox]');const option=await page.eval("[...document.querySelectorAll('[role=option]')].find(node=>node.textContent.includes('Formal Key a'))?.textContent.trim()");assert.ok(option);await page.click('[role=option]',option);
   await page.wait(`!![...document.querySelectorAll('[role=dialog] button')].find(node=>node.textContent.trim()===${JSON.stringify(label.start)}&&!node.disabled)`,'advanced preview ready');await page.click('[role=dialog] button',label.start);
  };
  await advanced();await wait(()=>facts().rows.length===56,'advanced actual record');await page.wait("!!document.querySelector('[role=dialog] [data-diagnostic-billing]')",'advanced result includes billing');await page.click('[role=dialog] summary');const shownFacts=await page.eval("[...document.querySelectorAll('[role=dialog] [data-diagnostic-facts] dl > div')].map(node=>({label:node.querySelector('dt')?.textContent,value:node.querySelector('dd')?.textContent}))");assert.ok(shownFacts.some(row=>row.value?.includes('USD 0.003')));assert.ok(shownFacts.some(row=>row.label===label.inputTokens&&row.value==='2'));assert.ok(shownFacts.some(row=>row.label===label.outputTokens&&row.value==='1'));await delay(250);await page.screenshot('provider-detail-formal-advanced');await page.click('[role=dialog] button',messages.common.close);
  mode='failure';await page.click(modelSelector);await wait(()=>facts().rows.length===57,'upstream failure retained');await page.wait(`document.querySelector(${JSON.stringify(modelSelector)})?.getAttribute('data-diagnostic-status')==='error'`,'failed row');mode='complete';
  const beforeCancel=calls.length;mode='pending';await advanced();await wait(()=>active.size===1,'one advanced HTTP active');await page.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});await page.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape',windowsVirtualKeyCode:27});await page.wait("!!document.querySelector('[role=alertdialog][data-state=open]')",'advanced close confirms');await page.click('[role=alertdialog] button',messages.common.confirm);await wait(()=>active.size===0&&facts().rows.length===58,'advanced close persisted once');assert.equal(calls.length-beforeCancel,1);
  const beforeLeave=calls.length;await bulk('models');await wait(()=>active.size===3,'three active before leave');await page.click('a[href="/app/admin/provider"]');await page.wait("!!document.querySelector('[role=alertdialog][data-state=open]')",'detail leave confirms');await page.click('[role=alertdialog] button',messages.common.confirm);await page.wait("location.pathname==='/app/admin/provider'",'left running detail');await wait(()=>active.size===0&&facts().rows.length===61,'three cancellations drained');assert.equal(calls.length-beforeLeave,3);mode='complete';
  assert.equal(quotaCalls.length,2);assert.ok(!page.requests.some(r=>/\/api\/admin\/user\/.*keys/.test(new URL(r.url).pathname)));
  const go=app.ok(await app.api('POST','/api/admin/provider',{name:'Detail fixed Go diagnostic',provider_key:'detail-fixed-go',channel_type:'OPENCODE_GO',channel_config:{channel_type:'OPENCODE_GO',config:{base_url_override:`http://127.0.0.1:${server.address().port}`,use_proxy:false,generation_api_policy:{default_api:'chat_completions',disabled_apis:['responses','messages','generate_content']},options:{fixed_session_id:'diagnostic-fixed-session'}}}},access.manager),'fixed Go');pids.push(go.id);
  app.ok(await app.api('POST',`/api/admin/provider/${go.id}/credentials`,{api_key:'synthetic-detail-diagnostic-go',description:'Go formal Key'},access.manager),'Go credential');const goModel=await createModel(go.id,'go');
  for(const [modelId,operation,value] of [[null,'SET','patch-must-not-win'],[goModel.id,'REMOVE',null]]){
   const input={provider_id:go.id,model_id:modelId,request_contract:'CHAT_COMPLETIONS',suffix:null,enabled:true,expose_in_models:false,rules:[{placement:'HEADER',target:'x-opencode-session',operation,value_json:value,description:'Fixed header wins after shared Patch'}]};const path=modelId===null?`/api/admin/provider/${go.id}/request-patches`:`/api/admin/provider/${go.id}/models/${modelId}/request-patches`;const preview=app.ok(await app.api('POST',path+'/preview',{operation:'CREATE',input},access.manager),'Go Patch preview');app.ok(await app.api('POST',path+'/apply',{operation:'CREATE',input,variant_id:preview.impact.root.id,contract_version:preview.impact.contract_version,state_fingerprint:preview.state_fingerprint},access.manager),'Go Patch apply');
  }
  await page.navigate(`/app/admin/provider/${go.id}`);await page.wait("!!document.querySelector('[data-provider-model] [data-diagnostic-status]')",'Go detail');await page.click('[data-provider-model] [data-diagnostic-status]');await wait(()=>facts().rows.length===62,'Go native formal record');assert.equal(calls.at(-1).session,'diagnostic-fixed-session');
  const saved=facts();assert.equal(new Set(saved.rows.map(row=>row[0])).size,62);assert.ok(saved.rows.every(row=>row[1]==='ADMIN_DIAGNOSTIC'&&row[3]===24));assert.equal(saved.rows.filter(row=>row[2]==='CANCELLED').length,4);assert.equal(saved.rows.filter(row=>row[2]==='ERROR').length,1);
  assert.ok(saved.rows.filter(row=>row[2]==='SUCCESS').every(row=>row[4]==='3000000000'));
  assert.equal(new Set(saved.debits.map(row=>row[0])).size,saved.debits.length);for(const row of saved.rows.filter(row=>row[4]!==null&&row[4]!=='0'))assert.equal(saved.debits.filter(debit=>debit[0]===row[0]&&BigInt(debit[1])===-BigInt(row[4])).length,1);
  assert.equal(opening-BigInt(saved.wallet),saved.debits.reduce((sum,row)=>sum-BigInt(row[1]),0n));assert.equal(fault,null);assert.equal(maximum,3);assert.equal(opening-BigInt(saved.wallet),186_000_000_000n);
  for(const kind of ['MODEL_QUICK','CREDENTIAL_QUICK','ALL_MODELS','ALL_CREDENTIALS','MODEL_ADVANCED'])assert.ok(intents.some(item=>item.entry_kind===kind&&item.intent==='PREPARE'),kind);
  assert.equal(quotaCalls.length,2);return {requests:saved.rows.length,debits:saved.debits.length,charged_picos:String(opening-BigInt(saved.wallet)),max_in_flight:maximum,all_models:51,all_credentials:2,quota_calls:quotaCalls.length,intents,calls};
 } finally {page.ws.removeEventListener('message',capture);for(const res of active)res.destroy();await new Promise(resolve=>server.close(resolve));}
}
