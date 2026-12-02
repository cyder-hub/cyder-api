import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { productionConsole, root, delay, wait } from '../helpers/nativeConsole.mjs';
import { nativeAccounts } from '../helpers/accounts.mjs';

async function ollamaCloudAllowance(app, page, actors, access, messages) {
 const name = 'Synthetic Ollama Cloud';
 const provider = app.ok(await app.api('POST', '/api/admin/provider', {
  provider_key: 'synthetic-ollama-cloud', name, channel_type: 'OLLAMA_CLOUD',
  channel_config: { channel_type: 'OLLAMA_CLOUD', config: {
   base_url_override: null, use_proxy: false,
   generation_api_policy: { default_api: 'chat_completions', disabled_apis: [] },
  } },
 }, access.admin), 'Ollama Cloud Provider');
 const key = app.ok(await app.api('POST', `/api/admin/provider/${provider.id}/credentials`, {
  api_key: 'synthetic-ollama-allowance', description: 'Synthetic Ollama Key',
 }, access.manager), 'saved Ollama Cloud Key');
 const queryPath = '/api/admin/provider/balances/query';
 const pools = [
  ['included', '12.34567', 'includedBalance', 'USD 12.346'],
  ['purchased', '0', 'purchasedBalance', 'USD 0.000'],
 ];
 const metrics = pools.map(([pool, remaining]) => ({
  metric_id: `ollama_cloud.${pool}.USD`, scope: 'ACCOUNT', kind: 'MONEY',
  state: 'AVAILABLE', data: { currency: 'USD', remaining, categories: [] }, error: null,
 }));
 const readAt = Date.now();
 const body = Buffer.from(JSON.stringify({ code: 0, data: {
  started_at: readAt, completed_at: readAt,
  items: [{
   provider_id: provider.id, provider_revision: provider.revision, status: 'SUCCESS',
   success_count: 1, partial_count: 0, failure_count: 0, error: null,
   keys: [{
    credential_id: key.id, description: key.description, key_mask: key.key_mask,
    attempted_at: readAt, completed_at: readAt, duration_ms: 0,
    status: 'SUCCESS', metrics, error: null,
   }],
   groups: metrics.map(metric => ({
    group_id: metric.metric_id, credential_ids: [key.id], aggregation: 'SINGLE', metric,
   })),
  }],
 } })).toString('base64');
 const queryRequests = [];
 const onPaused = event => {
  const message = JSON.parse(event.data);
  if (message.method !== 'Fetch.requestPaused') return;
  queryRequests.push({
   method: message.params.request.method,
   response: page.send('Fetch.fulfillRequest', {
    requestId: message.params.requestId, responseCode: 200,
    responseHeaders: [{ name: 'Content-Type', value: 'application/json' }], body,
   }),
  });
 };
 const selector = `button[aria-label*="${name}"]`;
 async function assertPools(container) {
  for (const [pool, , label, amount] of pools) {
   const row = `${container} [data-allowance-metric="ollama_cloud.${pool}.USD"]`;
   const text = await page.eval(`[...document.querySelectorAll(${JSON.stringify(row)})].find(node => node.getClientRects().length)?.innerText`);
   assert.ok(text?.includes(messages.providerPage.balance[label]), text);
   assert.ok(text.includes(amount), text);
  }
 }
 await page.logout();
 page.ws.addEventListener('message', onPaused);
 await page.send('Fetch.enable', { patterns: [{ urlPattern: app.base + queryPath, requestStage: 'Request' }] });
 try {
  for (const [index, [role, width, height]] of [['admin', 1440, 1000], ['manager', 390, 844]].entries()) {
   await page.viewport(width, height);
   await page.login(actors[role].username, actors[role].password);
   await page.navigate('/app/admin/provider');
   await page.wait(`!!document.querySelector('${selector}')`, `${role} sees branded balance control`);
   assert.equal(queryRequests.length, index, 'no automatic balance reads');
   assert.equal(await page.eval(`!!document.querySelector('${selector} [data-allowance-metric]')`), false, 'old account snapshot absent');
   await page.click('button', messages.providerPage.balance.query);
   await wait(() => queryRequests.length === index + 1, `${role} manual balance request`);
   await queryRequests[index].response;
   await page.wait(`!!document.querySelector('${selector} [data-allowance-metric]')`, 'two pool summary');
   await assertPools(selector);
   assert.equal(await page.eval('document.documentElement.scrollWidth <= innerWidth + 1'), true);
   const hint = `[data-help-hint][aria-label="${messages.providerPage.table.balance}"]`;
   assert.equal(await page.eval(`document.querySelector(${JSON.stringify(hint)})?.getBoundingClientRect().right <= innerWidth`), true);
   await page.screenshot(`ollama-cloud-allowance-${width}`);
   await page.click(selector);
   await page.wait("!!document.querySelector('[role=dialog] [data-allowance-source]')", 'Ollama Cloud balance details');
   await assertPools('[role=dialog]');
   assert.equal(await page.eval("document.querySelector('[role=dialog]').textContent.includes('Synthetic Ollama Key')"), true);
   await page.click('[role=dialog] button', messages.common.close);
   await page.wait("!document.querySelector('[role=dialog]')", 'close Ollama Cloud balance details');
   await page.logout();
  }
 } finally {
  await page.send('Fetch.disable');
  page.ws.removeEventListener('message', onPaused);
 }
 await page.login(actors.user.username, actors.user.password);
 const before = page.requests.length;
 await page.navigate('/app/admin/provider');
 await page.wait("location.pathname === '/app/forbidden'", 'ordinary User denied Provider list');
 assert.equal(page.requests.slice(before).some(({ url }) => new URL(url).pathname.startsWith('/api/admin/provider')), false);
 assert.equal((await app.api('POST', queryPath, { provider_id: provider.id }, access.user)).status, 403);
 assert.deepEqual(queryRequests.map(({ method }) => method), ['POST', 'POST']);
}

export async function run() {
const messages=JSON.parse(readFileSync(join(root,'front/src/i18n/locales/en/messages.json'),'utf8'));
let fail=false;const calls=[];
const upstream=createServer((req,res)=>{calls.push({method:req.method,path:req.url});assert.equal(req.headers.authorization,'Bearer synthetic-local-allowance');res.writeHead(fail?403:200,{'Content-Type':'application/json'});res.end(JSON.stringify(fail?{message:'<fake-secret>'}:{code:true,data:{unlimited_quota:false,total_available:'9007199254740993.000000000001'}}));});
await new Promise(resolve=>upstream.listen(0,'127.0.0.1',resolve));let app;
try {
 app=await productionConsole();const {actors,access:allAccess}=await nativeAccounts(app);const actor=actors.manager, access=allAccess.manager;
 const provider=app.ok(await app.api('POST','/api/admin/provider',{provider_key:'synthetic-allowance-list',name:'Synthetic allowance list',channel_type:'NEW_API',channel_config:{channel_type:'NEW_API',config:{base_url:`http://127.0.0.1:${upstream.address().port}/prefix/`,use_proxy:false,generation_api_policy:{default_api:'chat_completions',disabled_apis:[]}}}},access),'New API provider');
 app.ok(await app.api('POST',`/api/admin/provider/${provider.id}/credentials`,{api_key:'synthetic-local-allowance',description:'Synthetic allowance Key'},access),'saved synthetic Key');
 const page=await app.tab();await page.viewport(390,900);await page.login(actor.username,actor.password);await page.navigate('/app/admin/provider');
 await page.wait(`document.body.textContent.includes('Synthetic allowance list')`,'provider list');await delay(150);assert.equal(calls.length,0);
 await page.click('button',messages.providerPage.balance.query);await wait(()=>calls.length===1,'one manual query');
 await page.wait("document.body.textContent.includes('9007199254740993.000000000001')",'exact native points');
 const detailsSelector=`button[aria-label*="Synthetic allowance list"]`;
 await page.click(detailsSelector);await page.wait("!!document.querySelector('[role=dialog]')",'Key allowance Dialog');
 assert.equal(await page.eval("document.querySelector('[role=dialog]').textContent.includes('Synthetic allowance Key')"),true);
 await delay(250);assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth"),true);await page.screenshot('allowance-key-dialog-390');
 await page.click('[role=dialog] button',messages.common.close);await delay(100);assert.equal(calls.length,1);
 // Navigate through the SPA's real menu to retain Pinia data; this never asks for allowance.
 await page.viewport(1440,900);await page.click('[role=tab]',messages.catalog.tabs.models);await page.wait("location.pathname==='/app/admin/model'",'model navigation');
 await page.click('[role=tab]',messages.catalog.tabs.providers);await page.wait("location.pathname==='/app/admin/provider'",'provider return');await delay(100);assert.equal(calls.length,1);
 fail=true;await page.click('button',messages.providerPage.balance.query);await wait(()=>calls.length===2,'manual failure');
 await page.wait(`!!document.querySelector('${detailsSelector} .lucide-triangle-alert')`,'failed query changes the status icon');
 assert.equal(await page.eval(`document.body.innerText.includes(${JSON.stringify(messages.providerPage.balance.stale)})`),false,'retained snapshot has no old-snapshot caption');
 assert.equal(await page.eval("document.body.textContent.includes('9007199254740993.000000000001')"),true);
 assert.equal(await page.eval("document.body.textContent.includes('fake-secret')"),false);
 for(const width of [320,390,768,1440]){await page.viewport(width,900);assert.equal(await page.eval('document.documentElement.scrollWidth<=innerWidth'),true);assert.equal(await page.eval(`(()=>{const button=document.querySelector('${detailsSelector}');return button.scrollWidth<=button.clientWidth})()`),true);await page.screenshot(`allowance-list-${width}`);}
 assert.deepEqual(calls,[{method:'GET',path:'/prefix/api/usage/token/'},{method:'GET',path:'/prefix/api/usage/token/'}]);
 await ollamaCloudAllowance(app, page, actors, allAccess, messages);
 assert.deepEqual(page.errors,[]);
 writeFileSync(join(app.artifactDir,'provider-allowance-report.json'),JSON.stringify({result:'passed',calls,manual_only:true,exact_points:true,failed_snapshot_retained:true,ollama_cloud:{two_pools:true,fixture:'browser API response',desktop:[1440,1000],mobile:[390,844],roles:['admin','manager','user forbidden']},million_scale:'SKIPPED_NOT_REQUIRED'},null,2));
 console.log(`native provider allowance passed: ${app.artifactDir}`);
} finally {await app?.close();await new Promise(resolve=>upstream.close(resolve));}

}
