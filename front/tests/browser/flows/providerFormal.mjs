import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { DatabaseSync } from 'node:sqlite';
import { createCurrentRateCard, initializeFx, wait, delay } from '../helpers/nativeConsole.mjs';

/** Real formal execution from the detail UI; actor and monetary participation are checked in native Evidence and ledger rows. */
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
 const pids=[];const owner=actors.manager.user_id;
 const facts=()=>{
  const db=new DatabaseSync(app.dbPath,{readOnly:true});
  try{
   const marks=pids.map(()=>'?').join(',');
   const rows=db.prepare("SELECT r.request_id AS id,r.request_source AS source,r.status,r.user_id AS actor,CAST(d.primary_wallet_amount_picos AS TEXT) AS wallet,r.api_key_id AS key,r.api_key_credential_id AS credential,CAST(d.primary_amount_picos AS TEXT) AS cost FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.provider_id IN ("+marks+") ORDER BY r.record_id").all(...pids);
   const debits=db.prepare("SELECT r.request_id FROM credit_transaction t JOIN request_record r ON r.record_id=t.request_record_id WHERE t.kind='COST_DEBIT' AND r.provider_id IN ("+marks+")").all(...pids);
   const wallet=db.prepare("SELECT CAST(available_amount_picos AS TEXT) AS value FROM credit_account WHERE user_id=?").get(owner).value;
   return {rows,debits,wallet};
  } finally {db.close();}
 };
 const capture=event=>{const value=JSON.parse(event.data);if(value.method==='Network.requestWillBeSent'&&value.params.request.url.includes('/diagnostics/plan')){const payload=JSON.parse(value.params.request.postData);intents.push({intent:payload.intent,entry_kind:payload.entry_kind});}};
 page.ws.addEventListener('message',capture);
 try {
  await initializeFx(app,access.admin);
  const card=await createCurrentRateCard(app,access.admin,{name:'Detail exact diagnostic rate',scene:'CONVERSATION',currency_code:'USD',pricing:{standard:{tier_mode:'NONE',base:{min_basis_quantity:'0',items:[{selector:{kind:'REQUEST_COUNT'},unit_price:{mode:'FLAT',amount_picos:'3000000000'},charge_trigger:'UPSTREAM_SUCCESS'}]},tiers:[]},scheduled:null}});
  const diagnosticChannelConfig={channel_type:'NEW_API',config:{base_url:`http://127.0.0.1:${server.address().port}/diag/`,use_proxy:false,generation_api_policy:{default_api:'chat_completions',disabled_apis:['responses','messages','generate_content']}}};
  const provider=app.ok(await app.api('POST','/api/admin/provider',{name:'Detail formal diagnostics',provider_key:'detail-formal-diagnostics',channel_type:'NEW_API',channel_config:diagnosticChannelConfig},access.manager),'formal Provider');pids.push(provider.id);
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
  const opening=BigInt(facts().wallet);assert.equal(opening,0n);
  await page.click(modelSelector);await wait(()=>facts().rows.length===1,'single model real commit');
  await page.wait(`document.querySelector(${JSON.stringify(modelSelector)})?.getAttribute('data-diagnostic-status')==='success'`,'single model result');
  const showResult = async selector => {
   await page.send("Input.dispatchMouseEvent", {type: "mouseMoved", x: 1, y: 1});
   await page.eval("document.querySelector(" + JSON.stringify(selector) + ").dispatchEvent(new FocusEvent('focus'))");
  };
  await showResult(modelSelector);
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
   const input={provider_id:go.id,model_id:modelId,request_contract:'CHAT_COMPLETIONS',suffix:null,enabled:true,expose_in_models:false,rules:[{placement:'HEADER',target:'x-opencode-session',operation,value_json:value,description:'Fixed header wins after shared Patch'}]};const path=modelId===null?`/api/admin/provider/${go.id}/request-patches`:`/api/admin/provider/${go.id}/models/${modelId}/request-patches`;app.ok(await app.api('POST',path,input,access.manager),'Go direct Patch');
  }
  await page.navigate(`/app/admin/provider/${go.id}`);await page.wait("!!document.querySelector('[data-provider-model] [data-diagnostic-status]')",'Go detail');await page.click('[data-provider-model] [data-diagnostic-status]');await wait(()=>facts().rows.length===62,'Go native formal record');assert.equal(calls.at(-1).session,'diagnostic-fixed-session');
  const saved=facts();assert.equal(new Set(saved.rows.map(row=>row.id)).size,62);assert.ok(saved.rows.every(row=>row.source==='ADMIN_DIAGNOSTIC'&&String(row.actor)===String(owner)&&row.key===null&&row.credential===null));assert.equal(saved.rows.filter(row=>row.status==='CANCELLED').length,4);assert.equal(saved.rows.filter(row=>row.status==='ERROR').length,1);
  assert.ok(saved.rows.filter(row=>row.status==='SUCCESS').every(row=>row.wallet==='0'&&row.cost==='3000000000'));
  assert.deepEqual(saved.debits,[]);assert.equal(BigInt(saved.wallet),opening);assert.equal(fault,null);assert.equal(maximum,3);
  for(const kind of ['MODEL_QUICK','CREDENTIAL_QUICK','ALL_MODELS','ALL_CREDENTIALS','MODEL_ADVANCED'])assert.ok(intents.some(item=>item.entry_kind===kind&&item.intent==='PREPARE'),kind);
  const tokenPrice = (direction, cache, amount_picos) => ({
   selector: {kind: "USAGE", key: {measure: "TOKEN", direction, modality: "ALL", cache, purpose: "STANDARD", scope: "COMPONENT"}},
   unit_price: {mode: "FLAT", amount_picos},
  });
  const priceFor = (name, items) => createCurrentRateCard(app, access.admin, {
   name, scene: "CONVERSATION", currency_code: "USD",
   pricing: {standard: {tier_mode: "NONE", base: {min_basis_quantity: "0", items}, tiers: []}, scheduled: null},
  });
  const zero = await priceFor("Formal zero price", [tokenPrice("INPUT", "UNCACHED", "0"), tokenPrice("OUTPUT", "NOT_APPLICABLE", "0")]);
  const partial = await priceFor("Formal partial price", [tokenPrice("INPUT", "UNCACHED", "2500000")]);
  const costProvider = app.ok(await app.api("POST", "/api/admin/provider", {
   name: "Formal cost evidence", provider_key: "formal-cost-evidence", channel_type: "NEW_API",
   channel_config: diagnosticChannelConfig,
  }, access.manager), "cost evidence Provider");
  pids.push(costProvider.id);
  app.ok(await app.api("POST", "/api/admin/provider/" + costProvider.id + "/credentials", {
   api_key: "synthetic-detail-diagnostic-cost", description: "Saved cost probe credential",
  }, access.manager), "cost evidence credential");

  const cases = [
   {name: "disabled", mode: "VALUATION_ONLY", card: card.id, status: "NOT_BILLABLE", reason: label.costExemption.COST_DISABLED},
   {name: "unbound", mode: "COST_ONLY", card: null, status: "NOT_BILLABLE", reason: label.costExemption.NO_EFFECTIVE_RATE_CARD},
   {name: "zero", mode: "COST_ONLY", card: zero.id, status: "COMPLETE", amount: "USD 0"},
   {name: "partial", mode: "COST_ONLY", card: partial.id, status: "PARTIAL", amount: "USD 0.000000000005"},
   {name: "writer-failure", mode: "COST_ONLY", card: zero.id, status: "UNKNOWN", fails: true},
  ];
  for (const scenario of cases) {
   const testModel = app.ok(await app.api("POST", "/api/admin/model", {
    provider_id: costProvider.id, public_name: scenario.name, upstream_model_name: scenario.name,
    capabilities: ["CONVERSATION"], is_enabled: true,
    billing_profiles: [{scene: "CONVERSATION", accounting_mode: scenario.mode, rate_card_id: scenario.card}],
   }, access.manager), scenario.name);
   if (scenario.fails) {
    assert.ok(Number.isSafeInteger(testModel.id));
    const db = new DatabaseSync(app.dbPath);
    try {
     db.exec("CREATE TRIGGER browser_diagnostic_writer_failure BEFORE INSERT ON request_record WHEN NEW.model_id="
      + testModel.id + " BEGIN SELECT RAISE(ABORT,'controlled browser writer failure'); END;");
    } finally {db.close();}
   }
   await page.navigate("/app/admin/provider/" + costProvider.id);
   const selector = '[data-provider-model="' + testModel.id + '"] [data-diagnostic-status]';
   await page.wait("!!document.querySelector(" + JSON.stringify(selector) + ")", scenario.name + " quick control");
   const before = facts().rows.length;
   const callsBefore = calls.length;
   await page.click(selector);
   const expected = scenario.fails ? "error" : "success";
   await page.wait("document.querySelector(" + JSON.stringify(selector) + ")?.getAttribute('data-diagnostic-status') === " + JSON.stringify(expected), scenario.name + " result");
   await showResult(selector);
   const state = "[data-diagnostic-cost-status=" + scenario.status + "]";
   await page.wait("!!document.querySelector(" + JSON.stringify(state) + ")", scenario.name + " accounting state");
   const costText = await page.eval("document.querySelector(" + JSON.stringify(state) + ").textContent");
   if (scenario.amount) assert.ok(costText.includes(scenario.amount), costText);
   if (scenario.reason) assert.ok(costText.includes(scenario.reason), costText);
   assert.equal(calls.length, callsBefore + 1);
   const after = facts();
   assert.equal(after.rows.length, before + (scenario.fails ? 0 : 1));
   assert.deepEqual(after.debits, []);
   if (!scenario.fails) {
    const recordId = after.rows.at(-1).id;
    const detail = app.ok(await app.api("GET", "/api/admin/request-records/" + recordId, undefined, access.manager), scenario.name + " saved evidence");
    assert.equal(detail.diagnostic_actor.user_id, String(owner));
    assert.equal(detail.api_key_id, null);
    assert.equal(detail.primary_wallet_settlement_status, "NOT_REQUIRED");
    if (scenario.reason) assert.equal(detail.diagnostic_cost_exemptions.length, 1);
    if (scenario.name === "zero") assert.deepEqual(detail.totals.money.cost, [{currency: "USD", amount_picos: "0", usd_amount_picos: "0"}]);
    if (scenario.name === "partial") assert.equal(detail.totals.cost_status, "PARTIALLY_RATED");
    await page.navigate("/app/admin/record?request_id=" + recordId + "&record_tab=overview");
    await page.wait("!!document.querySelector('[data-record-usage-cost]')", scenario.name + " saved overview");
    assert.equal(await page.eval("!!document.querySelector('[data-record-key-mask]')"), false);
    assert.ok(await page.eval("document.querySelector('[data-record-money=wallet]').textContent.includes(" + JSON.stringify(messages.recordMoneyLabels.notApplicableAmount) + ")"));
    if (scenario.reason) assert.equal(await page.eval("document.querySelector('[data-diagnostic-cost-exemption]')?.textContent.trim()"), scenario.reason);
   }
  }
  assert.equal(quotaCalls.length,2);return {cost_states:cases.map(scenario=>scenario.status),requests:saved.rows.length,debits:saved.debits.length,charged_picos:String(opening-BigInt(saved.wallet)),max_in_flight:maximum,all_models:51,all_credentials:2,quota_calls:quotaCalls.length,intents,calls};
 } finally {page.ws.removeEventListener('message',capture);for(const res of active)res.destroy();await new Promise(resolve=>server.close(resolve));}
}
