import assert from 'node:assert/strict';
import { providerDetailNavigation } from '../helpers/providerNavigation.mjs';
import { providerDetailDiagnostics } from './providerFormal.mjs';
import { createServer } from 'node:http';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { productionConsole, database, root, wait, delay } from '../helpers/nativeConsole.mjs';
import { nativeAccounts } from '../helpers/accounts.mjs';

export async function run() {
const messages=JSON.parse(readFileSync(join(root,'front/src/i18n/locales/en/messages.json'),'utf8'));
const calls=[];
const upstream=createServer((req,res)=>{calls.push({method:req.method,path:req.url});res.writeHead(200,{'Content-Type':'application/json'});res.end(JSON.stringify({code:true,data:{unlimited_quota:false,total_available:'1.0000000000000000000000000001'}}));});
await new Promise(resolve=>upstream.listen(0,'127.0.0.1',resolve));let app, page;
try {
 app=await productionConsole();const {actors,access}=await nativeAccounts(app, { managerBalanceMicros: 0 });
 const provider=app.ok(await app.api('POST','/api/admin/provider',{name:'Synthetic detail A',provider_key:'synthetic-detail-a',channel_type:'NEW_API',channel_config:{channel_type:'NEW_API',config:{base_url:`http://127.0.0.1:${upstream.address().port}/prefix/`,use_proxy:false,generation_api_policy:{default_api:'chat_completions',disabled_apis:['responses']}}}},access.manager),'detail provider');
 const go=app.ok(await app.api('POST','/api/admin/provider',{name:'Synthetic detail B',provider_key:'synthetic-detail-b',channel_type:'OPENCODE_GO',channel_config:{channel_type:'OPENCODE_GO',config:{base_url_override:null,use_proxy:true,generation_api_policy:{default_api:'messages',disabled_apis:[]},options:{fixed_session_id:'saved-visible-fixed-session'}}}},access.manager),'Go saved config');
 const models=[];for(let i=1;i<=101;i++)models.push(app.ok(await app.api('POST','/api/admin/model',{provider_id:provider.id,public_name:`detail-${i}`,upstream_model_name:`synthetic-${i}`,capabilities:['CONVERSATION'],is_enabled:true,direct_access_enabled:true,billing_profiles:[{scene:'CONVERSATION',accounting_mode:'COST_ONLY',rate_card_id:null}]},access.manager),'finite model'));
 for(let i=1;i<=60;i++)app.ok(await app.api('POST',`/api/admin/provider/${provider.id}/credentials`,{api_key:'synthetic-detail-shared-never-external',description:`Saved Key ${i}`},access.manager),'finite credential');
 for(const suffix of ['alpha','beta','gamma']){
  const input={provider_id:provider.id,model_id:null,request_contract:'CHAT_COMPLETIONS',suffix,enabled:true,expose_in_models:true,rules:[{placement:'BODY',target:'/temperature',operation:'SET',value_json:0.2,description:'Original saved rule'},{placement:'HEADER',target:'x-synthetic-detail',operation:'SET',value_json:'long-'+ 'x'.repeat(600),description:'Complete original value'},{placement:'QUERY',target:'debug',operation:'REMOVE',value_json:null,description:'Original remove rule'}]};
  const path=`/api/admin/provider/${provider.id}/request-patches`;
  app.ok(await app.api('POST',path,input,access.manager),'direct Patch');
 }
 for(const role of ['admin','manager'])assert.equal((await app.api('GET',`/api/admin/provider/${provider.id}/detail`,undefined,access[role])).status,200);
 assert.equal((await app.api('GET',`/api/admin/provider/${provider.id}/detail`,undefined,access.user)).status,403);
 page=await app.tab();await page.viewport(1440,1000);await page.login(actors.manager.username,actors.manager.password);
 const path=`/app/admin/provider/${provider.id}`;await page.navigate(path);
 await page.wait("document.querySelectorAll('[data-provider-model]').length===50 && document.querySelectorAll('[data-provider-credential]').length===60",'real saved finite detail');
 assert.equal(await page.eval("['base','allowance','models','credentials','request-patch'].every(id=>!!document.getElementById(id))"),true);
 assert.equal(await page.eval("document.querySelectorAll('[role=tab]').length"),0);
 assert.equal(await page.eval("document.querySelectorAll('[data-provider-patch]').length"),3);
 assert.equal(await page.eval("document.querySelectorAll('#credentials [data-credential-form=API_KEY]').length"),60);
 assert.equal(await page.eval(`Array.from(document.querySelectorAll('#credentials [data-credential-form]')).every(node=>node.textContent.trim()===${JSON.stringify(messages.providerEditPage.channel.credentials.API_KEY)})`),true);
 assert.equal(calls.length,0);
 await page.click('#models [data-slot=pagination-next]');await page.wait(`document.querySelector('[data-provider-model]')?.getAttribute('data-provider-model')===${JSON.stringify(String(models[50].id))}`,'second 50 models');
 assert.equal(await page.eval("document.querySelectorAll('[data-provider-model]').length"),50);
 await page.click('#models [data-slot=pagination-next]');await page.wait("document.querySelectorAll('[data-provider-model]').length===1",'last one model');
 assert.equal(await page.eval("document.querySelectorAll('#credentials [data-slot=pagination],#request-patch [data-slot=pagination]').length"),0);
 await page.click('#request-patch [data-slot=accordion-trigger]');await page.wait("document.querySelectorAll('[data-provider-patch-rule]').length===3",'original rules expanded');
 assert.equal(await page.eval("document.querySelector('#request-patch').textContent.includes('x'.repeat(600))"),true);
 await page.eval("document.querySelectorAll('#request-patch [data-slot=accordion-trigger]')[1].focus()");
 await page.send('Input.dispatchKeyEvent',{type:'rawKeyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});await page.send('Input.dispatchKeyEvent',{type:'char',key:'Enter',code:'Enter',text:'\r',windowsVirtualKeyCode:13});await page.send('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
 await page.wait("document.querySelectorAll('[data-provider-patch-rule]').length===6",'keyboard Patch expansion');
 assert.equal(calls.length,0);
 for(const width of [320,390,768,1440]){
  await page.viewport(width,900);await delay(250);
  const layout=await page.eval("({body:document.documentElement.scrollWidth,width:innerWidth,sections:[...document.querySelectorAll('section')].map(node=>({id:node.id,width:node.clientWidth,scroll:node.scrollWidth})),overflow:[...document.querySelectorAll('#base *,#allowance *,#models *,#credentials *,#request-patch *')].filter(node=>node.clientWidth>0&&node.scrollWidth>node.clientWidth+1).map(node=>({tag:node.tagName,cls:node.className,width:node.clientWidth,scroll:node.scrollWidth})).slice(0,15)})");
  if(layout.body>layout.width || layout.sections.some(node=>node.scroll>node.width)){writeFileSync(join(app.artifactDir,`overflow-${width}.json`),JSON.stringify(layout,null,2));await page.screenshot(`overflow-${width}`);}
  assert.equal(layout.body<=layout.width && layout.sections.every(node=>node.scroll<=node.width),true,JSON.stringify(layout));
  assert.equal(await page.eval("document.querySelectorAll('[data-page-scroll-root]').length===1 && ![...document.querySelectorAll('section')].some(node=>/auto|scroll/.test(getComputedStyle(node).overflowY))"),true);
  await page.eval("document.querySelector('#base').scrollIntoView({block:'start'})");await page.screenshot(`provider-detail-base-${width}`);
  await page.eval("document.querySelector('#request-patch').scrollIntoView({block:'start'})");await page.screenshot(`provider-detail-patch-${width}`);
 }
 await page.click('#allowance button',messages.providerPage.balance.query);await wait(()=>calls.length===1,'directed alias-deduplicated local query');
 await page.wait("document.querySelector('#allowance').textContent.includes('1.0000000000000000000000000001')",'exact point snapshot');
 assert.deepEqual(calls,[{method:'GET',path:'/prefix/api/usage/token/'}]);
 const balanceRequests=page.requests.filter(r=>new URL(r.url).pathname.endsWith('/balances/query'));assert.equal(balanceRequests.length,1);
 const writes=page.requests.filter(r=>new URL(r.url).pathname.startsWith('/api/admin/provider')&&r.method!=='GET');assert.deepEqual(writes.map(r=>({method:r.method,path:new URL(r.url).pathname})),[{method:'POST',path:'/api/admin/provider/balances/query'}]);
 assert.ok(!page.requests.some(r=>/reveal|explain/.test(new URL(r.url).pathname)));
 await page.navigate(`/app/admin/provider/${go.id}`);await page.wait("document.querySelector('#base')?.textContent.includes('saved-visible-fixed-session')",'Go saved configuration');
 assert.equal(await page.eval("document.querySelector('#base').textContent.includes('Synthetic detail A')"),false);
 assert.equal(await page.eval("document.querySelectorAll('[data-provider-model]').length"),0);
 assert.equal(await page.eval("document.querySelector('#base').textContent.includes('https://opencode.ai/inference/go')"),true);
 const originalVersion=database(app.dbPath,"import sqlite3,json,sys;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT current_version_id FROM provider WHERE id=?',(int(sys.argv[2]),)).fetchone()[0]));c.close()",[String(go.id)]);
 database(app.dbPath,String.raw`import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);pid=int(sys.argv[2]);vid=c.execute('SELECT MAX(id)+1 FROM provider_version').fetchone()[0];c.execute("INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json) SELECT ?,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,json_set(config_json,'$.fixture_invalid',1) FROM provider_version WHERE id=(SELECT current_version_id FROM provider WHERE id=?)",(vid,pid));c.execute('UPDATE provider SET current_version_id=? WHERE id=?',(vid,pid));c.commit();c.close()`,[String(go.id)]);
 const failureBefore=page.requests.filter(r=>new URL(r.url).pathname===`/api/admin/provider/${go.id}/detail`).length;
 await page.navigate(`/app/admin/provider/${go.id}`);await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.providerDetail.failed)})`,'safe real native read failure');await delay(200);
 assert.equal(page.requests.filter(r=>new URL(r.url).pathname===`/api/admin/provider/${go.id}/detail`).length,failureBefore+1);
 assert.equal(await page.eval("!!document.querySelector('#base') || document.body.textContent.includes('fixture_invalid')"),false);
 database(app.dbPath,"import sqlite3,sys;c=sqlite3.connect(sys.argv[1]);c.execute('UPDATE provider SET current_version_id=? WHERE id=?',(int(sys.argv[2]),int(sys.argv[3])));c.commit();c.close()",[String(originalVersion),String(go.id)]);
 await page.click('button',messages.providerDetail.retry);await page.wait("!!document.querySelector('#base')",'explicit read retry');
 await page.navigate('/app/admin/provider/123');await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.providerDetail.notFound)})`,'not found state');assert.equal(await page.eval("!!document.querySelector('#base')"),false);
 await page.logout();await page.login(actors.admin.username,actors.admin.password);await page.navigate(path);await page.wait("!!document.querySelector('#base')",'admin detail');
 await page.logout();await page.login(actors.user.username,actors.user.password);await page.navigate(path);await page.wait("location.pathname.includes('forbidden')",'ordinary user forbidden');assert.equal(await page.eval("!!document.querySelector('#base')"),false);assert.equal(calls.length,1);
 const formal=await providerDetailDiagnostics(app,page,actors,access,messages);
 const navigation=await providerDetailNavigation(app,page,actors,access,messages,provider);
 assert.deepEqual(page.errors,[]);
 writeFileSync(join(app.artifactDir,'provider-detail-report.json'),JSON.stringify({result:'passed',formal,navigation,roles:['admin','manager','user-denied'],models:[50,50,1],credentials:60,patches:3,rules:3,calls,requests:page.requests.map(r=>({method:r.method,path:new URL(r.url).pathname})),million_scale:'SKIPPED_NOT_REQUIRED'},null,2));
 console.log(`native provider detail passed: ${app.artifactDir}`);
} catch(error) {
 if(app&&page)try {writeFileSync(join(app.artifactDir,'provider-detail-failure.json'),JSON.stringify({page:await page.eval('({path:location.pathname,hash:location.hash,text:document.body.textContent})'),errors:page.errors},null,2));await page.screenshot('provider-detail-failure');}catch{}
 throw error;
} finally {await app?.close();await new Promise(resolve=>upstream.close(resolve));}

}
