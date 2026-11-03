#!/usr/bin/env node
// A real Vue list and Key dialog against the product and one local New API deployment.
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { productionConsole, root, delay, wait } from './helpers/productionConsole.mjs';
const messages=JSON.parse(readFileSync(join(root,'front/src/i18n/locales/en/messages.json'),'utf8'));
let fail=false;const calls=[];
const upstream=createServer((req,res)=>{calls.push({method:req.method,path:req.url});assert.equal(req.headers.authorization,'Bearer synthetic-local-allowance');res.writeHead(fail?403:200,{'Content-Type':'application/json'});res.end(JSON.stringify(fail?{message:'<fake-secret>'}:{code:true,data:{unlimited_quota:false,total_available:'9007199254740993.000000000001'}}));});
await new Promise(resolve=>upstream.listen(0,'127.0.0.1',resolve));let app;
try {
 app=await productionConsole({phase3Records:true});const actor=app.recordSamples.accounts.find(a=>a.role==='manager');
 const access=app.ok(await app.api('POST','/api/auth/login/password',{username:actor.username,password:actor.password}),'manager login').access_token;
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
 assert.deepEqual(calls,[{method:'GET',path:'/prefix/api/usage/token/'},{method:'GET',path:'/prefix/api/usage/token/'}]);assert.deepEqual(page.errors,[]);
 writeFileSync(join(app.artifactDir,'provider-allowance-report.json'),JSON.stringify({result:'passed',calls,manual_only:true,exact_points:true,failed_snapshot_retained:true,million_scale:'SKIPPED_NOT_REQUIRED'},null,2));
 console.log(`provider-allowance-smoke passed: ${app.artifactDir}`);
} finally {await app?.close();await new Promise(resolve=>upstream.close(resolve));}
