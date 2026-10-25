import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {productionConsole,initializeFx, createCurrentRateCard,root,wait,delay,database} from '../helpers/productionConsole.mjs';
import {hostedToolFixture} from './pre1HostedTool.mjs';

export async function runStatisticsSmoke() {
  const messages=JSON.parse(readFileSync(join(root,'front/src/i18n/locales/en/messages.json'),'utf8'));
  const labels=messages.operationsStatistics;
  const app=await productionConsole({controlledClock:true});
  const {api,ok}=app;
  const steps=database(app.dbPath,String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT count(*) FROM __diesel_schema_migrations').fetchone()[0]));c.close()`);
  assert.equal(steps,30);
  const report={result:'pending',chrome:app.version,production_router:true,sqlite_steps:steps,sections:['statistics'],checks:[],artifactDir:app.artifactDir};
  let page,mockFailure;const calls=[],open=new Set();
  const upstream=createServer(async(request,response)=>{
    try {
      let raw='';for await(const chunk of request) raw+=chunk;const input=JSON.parse(raw);calls.push({path:request.url,model:input.model});
      if(request.url==='/v1/responses') {
        assert.equal(input.tools[0].model,'synthetic-upstream-tool');response.writeHead(200,{'Content-Type':'application/json'});
        response.end(JSON.stringify({id:'resp-statistics-tool',object:'response',status:'completed',model:input.model,output:[{id:'ig-statistics',type:'image_generation_call',status:'completed',result:'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII='}],usage:{input_tokens:4,output_tokens:2,total_tokens:6,input_tokens_details:{cached_tokens:0}}}));return;
      }
      assert.equal(request.url,'/v1/chat/completions');const text=input.messages.at(-1).content;
      if(text==='failure') {response.writeHead(503,{'Content-Type':'application/json'});response.end(JSON.stringify({error:{message:'synthetic failure',type:'server_error'}}));return;}
      if(input.stream) {
        response.writeHead(200,{'Content-Type':'text/event-stream'});
        const chunk={id:'chatcmpl-statistics-stream',object:'chat.completion.chunk',created:1,model:input.model,choices:[{index:0,delta:{role:'assistant',content:'first'},finish_reason:null}]};
        response.write(`data: ${JSON.stringify(chunk)}\n\n`);
        if(text==='cancel') {open.add(response);response.on('close',()=>open.delete(response));return;}
        await delay(80);response.write(`data: ${JSON.stringify({...chunk,choices:[{index:0,delta:{content:' second'},finish_reason:null}]})}\n\n`);
        await delay(80);response.write(`data: ${JSON.stringify({...chunk,choices:[{index:0,delta:{},finish_reason:'stop'}],usage:{prompt_tokens:2,completion_tokens:2,total_tokens:4,prompt_tokens_details:{cached_tokens:0}}})}\n\n`);response.end('data: [DONE]\n\n');return;
      }
      response.writeHead(200,{'Content-Type':'application/json'});response.end(JSON.stringify({id:'chatcmpl-statistics',object:'chat.completion',created:1,model:input.model,choices:[{index:0,message:{role:'assistant',content:'synthetic completion'},finish_reason:'stop'}],...(text==='unknown'?{}:{usage:{prompt_tokens:2,completion_tokens:1,total_tokens:3,prompt_tokens_details:{cached_tokens:0}}})}));
    } catch(error) {mockFailure=error;response.writeHead(500);response.end('fixture failure');}
  });
  await new Promise(yes=>upstream.listen(0,'127.0.0.1',yes));
  try {
    const password='PRE1 statistics administrator password 123';
    const admin=ok(await api('POST','/api/auth/bootstrap',{password}),'bootstrap');let access=admin.access_token;await initializeFx(app,access);
    const approve=async scope=>ok(await api('POST','/api/auth/reauth',{scope,method:'password',password},access),'approval').approval_ticket;
    const createUser=async username=>ok(await api('POST','/api/admin/user',{username,nickname:username,currency_code:'USD',opening_balance_micros:1000000,approval_ticket:await approve('user_create')},access),'create User');
    const manager=await createUser('statisticsmanager'),user=await createUser('statisticsuser');
    ok(await api('POST',`/api/admin/user/${manager.user.id}/role`,{role:'manager',expected_revision:manager.user.revision,expected_credential_revision:manager.user.credential_revision,approval_ticket:await approve('user_role_change')},access),'fixed manager');
    const login=async(username,password)=>ok(await api('POST','/api/auth/login/password',{username,password}),'login').access_token;
    let managerAccess=await login('statisticsmanager',manager.password),userAccess=await login('statisticsuser',user.password);
    const group=ok(await api('POST','/api/admin/user-groups',{name:'Statistics fixture access',default_action:'ALLOW',rules:[],is_enabled:true},access),'group');
    const membership=ok(await api('GET',`/api/admin/user/${user.user.id}/groups`,undefined,access),'membership');
    ok(await api('PATCH',`/api/admin/user/${user.user.id}/groups`,{add_group_ids:[group.state.id],remove_group_ids:[]},access),'grant fixture models');
    const provider=ok(await api('POST','/api/admin/provider',{name:'Statistics frozen Provider',provider_key:'statistics-provider',channel_type:'OPENAI',channel_config:{channel_type:'OPENAI',config:{base_url_override:`http://127.0.0.1:${upstream.address().port}/v1`,use_proxy:false,generation_api_policy:{default_api:'chat_completions',disabled_apis:[]}}}},managerAccess),'Provider');
    ok(await api('POST',`/api/admin/provider/${provider.id}/credentials`,{api_key:'synthetic-joint-upstream-key'},managerAccess),'credential');
    const tokenKey=(direction,cache)=>({measure:'TOKEN',direction,modality:'TEXT',cache,purpose:'STANDARD',scope:'COMPONENT'});
  const card=await createCurrentRateCard(app,access,{name:'Statistics token price',scene:'CONVERSATION',currency_code:'USD',pricing_schema_version:5,pricing:{standard:{tier_mode:"NONE",base:{min_basis_quantity:"0",items:[['INPUT','UNCACHED'],['OUTPUT','NOT_APPLICABLE']].map(([direction,cache])=>({selector:{kind:'USAGE',key:tokenKey(direction,cache)},unit_price:{mode:'FLAT',amount_picos:"1000000000000000"},charge_trigger:null}))},tiers:[]},scheduled:null}});
    const model=ok(await api('POST','/api/admin/model',{provider_id:provider.id,public_name:'Statistics frozen model',upstream_model_name:'synthetic-statistics-primary',capabilities:['CONVERSATION'],is_enabled:true,direct_access_enabled:true,billing_profiles:[{scene:'CONVERSATION',accounting_mode:'WALLET_AND_COST',rate_card_id:card.id}]},managerAccess),'model');
    const logical=ok(await api('POST','/api/admin/logical_model',{public_name:'statistics-frozen-logical',target_model_id:model.id,is_enabled:true,capability_policy:{mode:'FOLLOW_TARGET'}},managerAccess),'Logical');
    const key=ok(await api('POST','/api/me/keys',{name:'Statistics historical Key'},userAccess),'own Key');
    const direct=`statistics-provider/${model.public_name}`;
    const proxy=async(text,name=direct,stream=false,signal)=>fetch(app.base+'/ai/chat/completions',{method:'POST',headers:{Authorization:`Bearer ${key.api_key}`,'Content-Type':'application/json'},body:JSON.stringify({model:name,messages:[{role:'user',content:text}],stream}),signal});
    for(const [text,name,status] of [['success',direct,200],['failure',logical.public_name,503],['unknown',direct,200]]) {const result=await proxy(text,name);assert.equal(result.status,status);await result.json();}
    const abort=new AbortController(),cancelled=await proxy('cancel',direct,true,abort.signal);assert.equal(cancelled.status,200);await cancelled.body.getReader().read();abort.abort();
    const tool=await hostedToolFixture(app,access,managerAccess,userAccess,user.user.id,key,card.id,`http://127.0.0.1:${upstream.address().port}`);
    app.advanceToRealTime();access=await login('admin',password);managerAccess=await login('statisticsmanager',manager.password);userAccess=await login('statisticsuser',user.password);
    const success=await proxy('today');assert.equal(success.status,200);await success.json();
    const stream=await proxy('stream',direct,true);assert.equal(stream.status,200);await stream.text();
    const image=await fetch(app.base+'/ai/openai/responses',{method:'POST',headers:{Authorization:`Bearer ${key.api_key}`,'Content-Type':'application/json'},body:JSON.stringify({model:'zz-joint-tool/joint-primary',input:'draw',tools:[{type:'image_generation'}]})});assert.equal(image.status,200);await image.json();
    const range={start_ms:Date.now()-172800000,end_ms:Date.now()};
    const input={range,view:'REQUEST',grouping:'PHYSICAL',metric:'COST',filters:{user_id:String(user.user.id)},model_page:{limit:1,offset:0},order:'REQUESTS'};
    let native;
    await wait(async()=>{native=ok(await api('POST','/api/admin/statistics/usage',input,access),'native usage');return native.current.totals.requests.total==="8" && native.current.query_complete;},'native eight requests and projection',60000);
    assert.equal(native.current.totals.owner_count,"10");assert.ok(native.current.totals.quality.ttft.valid_samples>0);assert.ok(native.current.totals.tokens.output.unknown_samples>0);
    const current=ok(await api('GET',`/api/admin/model/${model.id}`,undefined,managerAccess),'current model');
    ok(await api('PUT',`/api/admin/model/${model.id}`,{expected_revision:current.revision,public_name:'Renamed current model',upstream_model_name:current.upstream_model_name,capabilities:current.capabilities,default_image_tool_model_id:current.default_image_tool_model_id,is_enabled:current.is_enabled,direct_access_enabled:current.direct_access_enabled},managerAccess),'rename current model');
    ok(await api('POST',`/api/me/keys/${key.key.id}/revoke`,{expected_revision:key.key.revision},userAccess),'revoke historical Key');
    const factTables=['request_record','request_record_data','request_record_tool','request_artifact','fx_rate_fact','credit_account','credit_transaction','credit_adjustment_receipt','credit_replenishment_plan','credit_replenishment_plan_version','credit_replenishment_cycle','operation_audit'];
    const sourceSnapshot=()=>database(app.dbPath,String.raw`import sqlite3,sys,json,hashlib
c=sqlite3.connect(sys.argv[1]); names=json.loads(sys.argv[2]); actual={r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='table'")};assert set(names)<=actual;assert 'operation_audit_stage' not in actual;print(json.dumps({name:hashlib.sha256(repr(c.execute('SELECT * FROM "'+name+'" ORDER BY 1').fetchall()).encode()).hexdigest() for name in names}));c.close()`,[JSON.stringify(factTables)]);
    await wait(()=>database(app.dbPath,"import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT count(*) FROM request_artifact WHERE failure_code IS NULL AND object_state IS NULL').fetchone()[0]));c.close()")===0,'artifact manifests settled');const before=sourceSnapshot();assert.deepEqual(Object.keys(before).sort(),[...factTables].sort());
    const url=new URLSearchParams({st_time:'ABSOLUTE',st_from_ms:String(range.start_ms),st_to_ms:String(range.end_ms),st_view:'REQUEST',st_grouping:'PHYSICAL',st_metric:'COST',st_user:String(user.user.id),st_limit:'1',st_offset:'0',st_order:'REQUESTS'});
    const usagePath='/app/admin/usage-statistics?'+url;
    page=await app.tab();await page.viewport(1440,1000);await page.login('admin',password);await page.navigate(usagePath);
    await page.wait("Boolean(document.querySelector('[data-statistics-models] tbody tr')) && document.querySelector('[data-usage-card=requests]')?.textContent.includes('8')",'built statistics native totals');
    await page.wait("[...document.querySelectorAll('#history-API_KEY option')].some(node=>node.textContent==='Statistics historical Key')",'revoked historical Key');
    assert.equal(await page.eval("[...document.querySelectorAll('#history-PHYSICAL option')].some(node=>node.textContent==='Statistics frozen model')"),true);
    assert.equal(await page.eval("document.querySelector('#history-PHYSICAL').textContent.includes('Renamed current model')"),false);
    await page.screenshot('statistics-admin-desktop');
    const nativeSelect=async(selector,value)=>{assert.equal(await page.eval(`(()=>{const node=document.querySelector(${JSON.stringify(selector)});if(!node || node.disabled)return false;node.value=${JSON.stringify(value)};node.dispatchEvent(new Event('change',{bubbles:true}));return true})()`),true,selector);};
    await nativeSelect('#history-API_KEY',String(key.key.id));await page.wait(`new URLSearchParams(location.search).get('st_api_key')==='${key.key.id}' && !document.querySelector('#history-API_KEY').disabled`,'exact historical Key selection');
    await page.click('[data-statistics-controls] button',labels.views.COMPONENT);await page.wait("new URLSearchParams(location.search).get('st_view')==='COMPONENT' && !document.querySelector('#history-API_KEY').disabled",'component view');
    await page.click('[data-statistics-evidence] [role=tab]',labels.qualityTab);await page.wait("Boolean(document.querySelector('[data-statistics-quality]'))",'component quality panel');
    assert.equal(await page.eval(`document.querySelector('[data-statistics-quality]').textContent.includes(${JSON.stringify(labels.componentQuality)})`),true);
    assert.equal(await page.eval(`document.querySelector('[data-statistics-models]').textContent.includes(${JSON.stringify(labels.requestOverlap)})`),true);
    assert.equal(await page.eval(`!![...document.querySelectorAll('[data-statistics-controls] button')].find(node=>node.textContent.trim()===${JSON.stringify(messages.usageStatistics.metrics.WALLET_DEBIT)} && !node.disabled)`),true);
    await nativeSelect('#history-PHYSICAL',tool.toolId);await page.wait(`new URLSearchParams(location.search).get('st_model')==='${tool.toolId}' && document.querySelector('[data-usage-card=requests]')?.textContent.includes('0') && !document.querySelector('#history-PHYSICAL').disabled`,'actual tool component filter');
    for(const [metric,field] of [['VALUATION','valuation'],['COST','cost'],['WALLET_DEBIT','wallet_usd']]) {
      await page.click('[data-statistics-controls] button',messages.usageStatistics.metrics[metric]);
      await page.wait(`new URLSearchParams(location.search).get('st_metric')==='${metric}' && !document.querySelector('#history-PHYSICAL').disabled`,'tool '+metric+' view');
      const selected=ok(await api('POST','/api/admin/statistics/usage',{...input,view:'COMPONENT',metric,filters:{...input.filters,api_key_id:String(key.key.id),physical_model_id:tool.toolId}},access),'tool '+metric+' oracle');
      assert.equal(selected.current.totals.owner_count,'2');assert.equal(selected.current.totals.requests.total,'0');
      assert.equal(selected.current.totals[field].known_usd_picos,'4000000000');
    }
    await page.click('[data-statistics-controls] button',messages.usageStatistics.metrics.COST);await page.wait("new URLSearchParams(location.search).get('st_metric')==='COST' && !document.querySelector('#history-PHYSICAL').disabled",'restore cost metric');
    await page.click('[data-statistics-controls] button',labels.groupings.LOGICAL);await page.wait("new URLSearchParams(location.search).get('st_grouping')==='LOGICAL' && !document.querySelector('#history-PHYSICAL').disabled",'logical grouping preserves actual tool');
    const link=await page.eval("document.querySelector('[data-statistics-models] tbody a').getAttribute('href')");const recordUrl=new URL(link,app.base);
    for(const [name,value] of Object.entries({view:'COMPONENT',grouping:'LOGICAL',model_id:tool.toolId,user_id:String(user.user.id),api_key_id:String(key.key.id),received_at_from:String(range.start_ms),received_at_to:String(range.end_ms),group_kind:'PHYSICAL_DIRECT'})) assert.equal(recordUrl.searchParams.get(name),value,name);
    const recordParams=new URLSearchParams(recordUrl.searchParams);recordParams.delete('statistics_scope');
    recordParams.set('page','1');recordParams.set('page_size','50');
    const rows=ok(await api('GET','/api/admin/request-records?'+recordParams,undefined,access),'matching component record oracle');assert.equal(rows.total,2);
    await page.click('[data-statistics-models] tbody a');await page.wait("Boolean(document.querySelector('[data-statistics-backlink]'))",'record backlink');
    assert.equal(await page.eval("new URLSearchParams(location.search).get('api_key_id')"),String(key.key.id));
    await page.click('[data-statistics-backlink]');await page.wait("Boolean(document.querySelector('[data-statistics-models]')) && !document.querySelector('#history-PHYSICAL').disabled",'frozen statistics return');
    assert.equal(await page.eval("new URLSearchParams(location.search).get('st_from_ms')"),String(range.start_ms));assert.equal(await page.eval("new URLSearchParams(location.search).get('st_model')"),tool.toolId);
    report.checks.push('native eight terminals/ten components, posted tool debit, frozen name after rename and revoked historical Key, conjunctive component drilldown and exact range return');
    await page.navigate(usagePath);await page.wait("Boolean(document.querySelector('[data-statistics-models]')) && !document.querySelector('#history-PHYSICAL').disabled",'request ready');await page.click('[data-statistics-evidence] [role=tab]',labels.qualityTab);await page.wait("Boolean(document.querySelector('[data-quality-metric=ttft]'))",'request quality');
    assert.ok(await page.eval("document.querySelector('[data-quality-metric=ttft]').textContent.includes('≈')"));
    assert.match(await page.eval("document.querySelector('[data-output-rate=end_to_end_output_rate] p.tabular-nums').textContent"),/^≈.+ Token\/s$/);
    assert.doesNotMatch(await page.eval("document.querySelector('[data-output-rate=generation_output_rate] p.tabular-nums').textContent"),/^≈/);
    assert.equal(native.current.totals.usage.cache_ratio.read_tokens,'0');assert.ok(BigInt(native.current.totals.usage.cache_ratio.valid_samples)>0n);
    assert.equal(await page.eval(`([...document.querySelectorAll('[data-statistics-quality] h3')].find(node=>node.textContent===${JSON.stringify(messages.homeStats.cards.cache)})).parentElement.querySelector('p.tabular-nums').textContent`),'0.00%');

    assert.equal(await page.eval(`document.querySelector('[data-quality-metric=ttft]').textContent.includes(${JSON.stringify(labels.lowSample)})`),true);
    await page.click('[data-statistics-evidence] [role=tab]',labels.moneyTab);
    await page.click('[data-money-gap-details] [data-slot=collapsible-trigger]');assert.equal(await page.eval(`document.querySelector('[data-money-gap-details]').textContent.includes(${JSON.stringify(labels.gapOverlap)})`),true);
    await page.click('[data-statistics-models] button',labels.nextPage);await page.wait("new URLSearchParams(location.search).get('st_offset')==='1' && !document.querySelector('#history-PHYSICAL').disabled",'shared next model page');assert.equal(await page.eval("document.querySelector('[data-usage-card=requests]').textContent.includes('8')"),true);
    await page.viewport(390,844);await page.screenshot('statistics-admin-mobile');assert.equal(await page.eval('document.documentElement.scrollWidth<=innerWidth+1'),true);
    const point=await page.eval("(()=>{const node=document.querySelector('[data-usage-trend] canvas');node.scrollIntoView({block:'center'});const r=node.getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2}})()");
    await delay(600);const chartBefore=await page.send('Page.captureScreenshot',{format:'png'});
    await page.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[{...point,id:1,radiusX:4,radiusY:4,force:1}]});await delay(150);await page.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});await delay(100);
    const chartAfter=await page.send('Page.captureScreenshot',{format:'png'});assert.notEqual(chartAfter.data,chartBefore.data,'touch reveals a real ECharts tooltip/axis');writeFileSync(join(app.artifactDir,'statistics-mobile-touch-chart.png'),Buffer.from(chartAfter.data,'base64'));
    await page.click('[data-usage-more-trigger]');await page.wait("Boolean(document.querySelector('#history-PRIMARY'))",'mobile advanced identities');
    await page.wait("[...document.querySelectorAll('#history-PRIMARY option')].some(node=>node.textContent==='Statistics frozen model')",'primary frozen history');
    await nativeSelect('#history-PRIMARY',String(model.id));await page.wait(`new URLSearchParams(location.search).get('st_primary')==='${model.id}' && !document.querySelector('#history-PRIMARY').disabled`,'independent Primary filter');
    await page.screenshot('statistics-mobile-history');await page.send('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape'});await page.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Escape',code:'Escape'});
    const emptyUrl=new URLSearchParams(url);emptyUrl.set('st_failure','IDENTITY');await page.navigate('/app/admin/usage-statistics?'+emptyUrl);await page.wait("document.querySelector('[data-usage-card=requests]')?.textContent.includes('0')",'native zero match');await page.click('[data-statistics-evidence] [role=tab]',labels.qualityTab);assert.equal(await page.eval("document.querySelector('[data-quality-metric=ttft]').textContent.includes('No valid data')"),true);
    // Home chart ranks freeze the observed range and use the same group drilldown.
    await page.navigate('/app/admin/dashboard');await page.wait("Boolean(document.querySelector('[data-home-group=request] a'))",'Home chart model links');
    const homeHref=await page.eval("document.querySelector('[data-home-group=request] a').getAttribute('href')");const homeQuery=new URL(homeHref,app.base).searchParams;
    assert.equal(homeQuery.get('view'),'REQUEST');assert.equal(new URLSearchParams(homeQuery.get('statistics_scope')).get('st_time'),'ABSOLUTE');
    await page.click('[data-statistics-controls] button',labels.views.COMPONENT);await page.wait(`document.querySelector('[data-home-group=ttft]')?.textContent.includes(${JSON.stringify(labels.componentQuality)})`,'Home component quality scope');
    await page.screenshot('statistics-home-mobile-component');
    await page.navigate('/app/admin/dashboard#runtime');await page.wait("Boolean(document.querySelector('[data-provider-runtime] a[href*=usage-statistics]'))",'actual dashboard runtime');
    const runtimeHref=await page.eval("document.querySelector('[data-provider-runtime] a[href*=usage-statistics]').getAttribute('href')");assert.equal(new URL(runtimeHref,app.base).searchParams.get('st_view'),'COMPONENT');assert.equal(new URL(runtimeHref,app.base).searchParams.get('st_time'),'ABSOLUTE');
    await page.click('[data-provider-runtime] a[href*=usage-statistics]');await page.wait("Boolean(document.querySelector('[data-statistics-models]'))",'runtime to statistics');
    report.checks.push('request TTFT bucket bounds/low sample, unknown coverage and gap overlap, shared paging leaves full totals intact, mobile advanced filters, zero data, active runtime absolute drilldown');
    // Hold an actual successful product response while signing out.
    const paused=[];const onPaused=event=>{const msg=JSON.parse(event.data);if(msg.method==='Fetch.requestPaused')paused.push(msg.params);};page.ws.addEventListener('message',onPaused);
    await page.send('Fetch.enable',{patterns:[{urlPattern:app.base+'/api/admin/statistics/usage',requestStage:'Response'}]});
    await page.navigate(usagePath);await wait(()=>paused.length>0,'hold actual statistics response');assert.equal(paused[0].responseStatusCode,200);
    await page.logout();for(const item of paused){try{await page.send('Fetch.continueResponse',{requestId:item.requestId});}catch{}}
    await page.send('Fetch.disable');page.ws.removeEventListener('message',onPaused);assert.equal(await page.eval("Boolean(document.querySelector('[data-statistics-models]'))"),false);
    await page.login('statisticsmanager',manager.password);await page.navigate(usagePath);await page.wait("Boolean(document.querySelector('[data-statistics-models]')) && !document.querySelector('#history-API_KEY').disabled",'manager current state');
    await page.click('[data-statistics-evidence] [role=tab]',labels.moneyTab);
    assert.equal(await page.eval("Boolean(document.querySelector('[data-cost-maintenance-trigger]'))"),false);
    assert.equal((await api('GET',`/api/admin/user/${user.user.id}/keys`,undefined,managerAccess)).status,403);
    await delay(550);await page.eval("document.querySelector('[data-statistics-money-coverage]').scrollIntoView({block:'start'})");await page.screenshot('statistics-manager-mobile-money');assert.equal(await page.eval('document.documentElement.scrollWidth<=innerWidth+1'),true);
    await page.logout();await page.login('statisticsuser',user.password);const requestCount=page.requests.length;await page.navigate(usagePath);await page.wait("location.pathname==='/app/forbidden'",'ordinary User denied');assert.equal(page.requests.slice(requestCount).some(item=>new URL(item.url).pathname.startsWith('/api/admin/statistics')),false);
    await page.navigate('/app/account/statistics');await page.wait("Boolean(document.querySelector('[data-self-usage-statistics]'))",'personal statistics unchanged');
    assert.equal(await page.eval("Boolean(document.querySelector('[data-statistics-controls]'))"),false);await page.click('[data-self-usage-statistics] [data-slot=select-trigger]');await page.wait("document.querySelectorAll('[role=option]').length===6",'personal six presets preserved');
    assert.deepEqual(sourceSnapshot(),before,'UI and permission denials preserve immutable audit/source/finance');assert.deepEqual(page.errors,[]);assert.equal(mockFailure,undefined);
    report.checks.push('real delayed response across logout discarded, manager historical selectors and retired maintenance absent, no general Key read, ordinary User management denial and personal page unchanged, source/financial/audit hashes unchanged');
    report.result='passed';report.native={requests:8,components:10,ttft_samples:native.current.totals.quality.ttft.valid_samples,source_tables:Object.keys(before).length,upstreamCalls:calls.length};console.log(JSON.stringify(report));
  } catch(error) {report.error=String(error);console.error(JSON.stringify({artifactDir:app.artifactDir,error:report.error}));if(page)try{await page.screenshot('statistics-failure');}catch{}throw error;}
  finally {writeFileSync(join(app.artifactDir,'statistics-report.json'),JSON.stringify(report,null,2)+'\n',{mode:0o600});for(const response of open)response.destroy();upstream.closeAllConnections();await new Promise(yes=>upstream.close(yes));await app.close();}
}
