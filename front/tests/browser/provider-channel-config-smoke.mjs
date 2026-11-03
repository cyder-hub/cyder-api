#!/usr/bin/env node
// Real Vue controls and HTTP persistence with disposable SQLite and a loopback public catalog.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, root, wait } from "./helpers/productionConsole.mjs";

const messages = JSON.parse(readFileSync(join(root,"front/src/i18n/locales/en/messages.json"),"utf8"));
const calls=[];
const upstream=createServer((request,response)=>{
  calls.push({method:request.method,path:request.url,auth:!!request.headers.authorization,session:!!request.headers["x-opencode-session"]});
  response.writeHead(200,{"Content-Type":"application/json"});
  response.end(JSON.stringify({data:[{id:"synthetic/public-model",supported_endpoints:["messages"]}]}));
});
await new Promise(resolve=>upstream.listen(0,"127.0.0.1",resolve));
let app;
try {
  app=await productionConsole({phase3Records:true});
  const actor=app.recordSamples.accounts.find(actor=>actor.role==="manager");
  const access=app.ok(await app.api("POST","/api/auth/login/password",{username:actor.username,password:actor.password}),"manager login").access_token;
  const config=(type,fixed=null)=>({channel_type:type,config:{base_url_override:`http://127.0.0.1:${upstream.address().port}/provider/v1`,use_proxy:false,generation_api_policy:{default_api:"chat_completions",disabled_apis:[]},...(type==="OPENCODE_GO"?{options:{fixed_session_id:fixed}}:{})}});
  const create=async(type,key)=>app.ok(await app.api("POST","/api/admin/provider",{name:key,provider_key:key,channel_type:type,channel_config:config(type,type==="OPENCODE_GO"?"fixed-a":null)},access),"provider create");
  const go=await create("OPENCODE_GO","synthetic-go-config");
  const command=await create("COMMAND_CODE","synthetic-command-config");
  const detail=async id=>app.ok(await app.api("GET",`/api/admin/provider/${id}/detail`,undefined,access),"saved detail");
  const saved=async()=> (await detail(go.id)).provider.channel_config.config.options.fixed_session_id;
  const path=`/app/admin/provider/edit/${go.id}`;
  const page=await app.tab();await page.viewport(320,900);await page.login(actor.username,actor.password);await page.navigate(path);
  await page.wait("document.querySelector('#channel-fixed-session')?.value === 'fixed-a'","saved fixed session");
  await page.fill("#channel-fixed-session","fixed-b");
  await page.click("button",messages.providerEditPage.buttonUpdateBaseInfo);
  await wait(async()=>await saved()==="fixed-b","persisted updated session");
  assert.equal(await page.eval("location.pathname"),path);
  await page.navigate(path);await page.wait("document.querySelector('#channel-fixed-session')?.value === 'fixed-b'","reload saved session");
  await page.fill("#channel-fixed-session","");await page.click("button",messages.providerEditPage.buttonUpdateBaseInfo);
  await wait(async()=>await saved()===null,"persisted cleared session");
  await page.navigate(path);await page.wait("document.querySelector('#channel-fixed-session')?.value === ''","reload cleared session");
  const before=(await detail(go.id)).provider.revision;
  await page.fill("#channel-fixed-session","x".repeat(257));await page.click("button",messages.providerEditPage.buttonUpdateBaseInfo);
  await page.wait("!!document.querySelector('#channel-fixed-session-error')","invalid header field error");
  assert.equal((await detail(go.id)).provider.revision,before);
  const provider=(await detail(go.id)).provider;
  assert.equal((await app.api("PUT",`/api/admin/provider/${go.id}`,{expected_revision:provider.revision,name:provider.name,is_enabled:provider.is_enabled,credential_selection_mode:provider.credential_selection_mode,channel_type:"OPENCODE_GO",channel_config:config("OPENCODE_GO","bad\nheader")},access)).status,400);
  assert.equal((await detail(go.id)).provider.revision,before);
  await page.fill("#channel-fixed-session","unsaved-fixed-c");
  await page.select("#channel-type",messages.providerEditPage.channel.types.COMMAND_CODE);
  await page.wait("!document.querySelector('#channel-fixed-session')","Command has no fixed session input");
  await page.select("#channel-type",messages.providerEditPage.channel.types.OPENCODE_GO);
  await page.wait("document.querySelector('#channel-fixed-session')?.value === ''","Go switch does not restore old session");
  await page.wait("![...document.querySelectorAll('[role=listbox]')].some(node=>node.getClientRects().length)","channel selector closed");
  await page.wait(`!document.body.textContent.includes(${JSON.stringify(messages.providerEditPage.channel.validation.FIXED_SESSION_ID_INVALID)})`,"validation toast dismissed");
  for(const width of [320,390]) {
    await page.viewport(width,900);
    assert.equal(await page.eval("(()=>{const input=document.querySelector('#channel-fixed-session');input.scrollIntoView({block:'center'});const rect=input.getBoundingClientRect();return rect.left>=0 && rect.right<=innerWidth && document.documentElement.scrollWidth<=innerWidth})()"),true);
    await page.screenshot(`go-session-${width}`);
  }
  await page.navigate(`/app/admin/provider/edit/${command.id}`);
  await page.wait("!!document.querySelector('[role=tab]')","Command edit tabs");
  await page.click("[role=tab]",messages.providerEditPage.tabs.models);
  await page.click("button",messages.modelDiscovery.open);
  await page.wait(`document.querySelector('[role=dialog]')?.textContent.includes(${JSON.stringify(messages.modelDiscovery.publicCatalogLabel)})`,"public directory context");
  assert.equal(await page.eval("!!document.querySelector('#discovery-credential')"),false);
  assert.equal((await detail(command.id)).provider_credentials.length,0);
  await page.click("[role=dialog] button",messages.modelDiscovery.read);
  await page.wait("document.querySelector('[role=dialog]')?.textContent.includes('synthetic/public-model')","public directory result without Key");
  assert.deepEqual(calls,[{method:"GET",path:"/provider/v1/models",auth:false,session:false}]);
  for(const width of [320,390]) {
    await page.viewport(width,900);
    assert.equal(await page.eval("(()=>{const dialog=document.querySelector('[role=dialog]');return dialog.scrollWidth<=dialog.clientWidth && document.documentElement.scrollWidth<=innerWidth})()"),true);
    await page.click("[role=dialog] button",messages.modelDiscovery.selectPage);
    await page.click("[role=dialog] button",messages.modelDiscovery.clearSelection);
    await page.screenshot(`command-public-directory-${width}`);
  }
  await page.navigate(path);await page.wait("!!document.querySelector('[role=tab]')","Go edit tabs");
  await page.click("[role=tab]",messages.providerEditPage.tabs.models);await page.click("button",messages.modelDiscovery.open);
  await page.wait(`document.querySelector('[role=dialog]')?.textContent.includes(${JSON.stringify(messages.modelDiscovery.noCredential)})`,"Go existing credential required");
  assert.equal(await page.eval(`([...document.querySelectorAll('[role=dialog] button')].find(node=>node.textContent.trim()===${JSON.stringify(messages.modelDiscovery.read)}))?.disabled`),true);
  assert.equal(calls.length,1);
  assert.deepEqual(page.errors,[]);
  const report={result:"passed",checks:["saved and reloaded session","cleared and reloaded null","frontend and backend invalid headers rejected without writes","Go-Command-Go clears session","320/390px reachable controls","Command anonymous directory without saved Keys","Go missing credential blocks read"],calls,million_scale:"SKIPPED_NOT_REQUIRED"};
  writeFileSync(join(app.artifactDir,"provider-channel-config-report.json"),JSON.stringify(report,null,2),{mode:0o600});
  console.log(`provider-channel-config-smoke passed: ${app.artifactDir}`);
} finally {
  await app?.close();
  await new Promise(resolve=>upstream.close(resolve));
}
