#!/usr/bin/env node
import assert from "node:assert/strict";
import {writeFileSync} from "node:fs";
import {join} from "node:path";
import {productionConsole,wait} from "./helpers/productionConsole.mjs";

const app=await productionConsole();let page;
const report={result:"pending",chrome:app.version,artifactDir:app.artifactDir,checks:[]};
const business=request=>request.url.includes("/api/admin/")||request.url.includes("/api/me/")&&!request.url.includes("/performance-events");
try {
  console.log(`artifacts: ${app.artifactDir}`);
  const password="manual refresh browser administrator password 123";
  const admin=app.ok(await app.api("POST","/api/auth/bootstrap",{password}),"bootstrap");
  page=await app.tab();await page.login("admin",password);
  const cases=[
    ["/app/account","[data-self-refresh]",2],
    ["/app/account/statistics","[data-self-refresh]",1],
    ["/app/account/credit","[data-self-refresh]",2],
    ["/app/admin/dashboard","[data-statistics-refresh]",1],
    ["/app/admin/usage-statistics","[data-statistics-refresh]",1],
    ["/app/operations/events","[data-events-refresh]",1],
  ];
  async function virtualTime() {
    await page.send("Emulation.setVirtualTimePolicy",{policy:"pause"});
    const completed=page.eval("new Promise(resolve => setTimeout(resolve,65000))");
    await page.send("Emulation.setVirtualTimePolicy",{policy:"pauseIfNetworkFetchesPending",budget:65010});
    await completed;
    await page.send("Emulation.setVirtualTimePolicy",{policy:"advance"});
  }
  for(const [path,selector,reads] of cases) {
    await page.navigate(path);await page.wait(`Boolean(document.querySelector('${selector}'))`,path);
    await page.wait(`!document.querySelector('${selector}').disabled`,`${path} initial read`);
    const before=page.requests.filter(business).length;
    await virtualTime();assert.equal(page.requests.filter(business).length,before,`${path} has no 5/15/60 second polling`);
    const accessBefore=page.requests.filter(request=>request.url.includes("/api/auth/access")).length;
    await page.eval("window.dispatchEvent(new Event('focus'));document.dispatchEvent(new Event('visibilitychange'))");
    await wait(()=>page.requests.filter(request=>request.url.includes("/api/auth/access")).length>accessBefore,"identity verification request");
    await page.wait("!document.querySelector('[role=status].fixed.inset-0')","same identity verified");
    await page.wait(`!document.querySelector('${selector}').disabled`,"read remains idle");
    assert.equal(page.requests.filter(business).length,before,`${path} same-identity verification does not reload`);
    await page.eval(`(()=>{const node=document.querySelector('${selector}');node.click();node.click();})()`);
    await wait(()=>page.requests.filter(business).length>=before+reads,"manual requests");
    await page.wait(`!document.querySelector('${selector}').disabled`,`${path} refresh completes`);
    assert.equal(page.requests.filter(business).length,before+reads,`${path} double click sends one region read`);
    report.checks.push(`${path}: no timed/focus reload; double-click ${reads} expected reads`);
  }
  await page.navigate("/app/admin/dashboard");await page.wait("Boolean(document.querySelector('[data-fx-refresh]'))","FX refresh");
  await page.wait("!document.querySelector('[data-fx-refresh]').disabled","FX loaded");
  const fxBefore=page.requests.filter(request=>request.url.includes("/fx-rates/current")).length;
  await page.click("[data-fx-refresh]");await page.wait("!document.querySelector('[data-fx-refresh]').disabled","FX refreshed");
  assert.equal(page.requests.filter(request=>request.url.includes("/fx-rates/current")).length,fxBefore+1);
  const provider=app.ok(await app.api("POST","/api/admin/provider",{name:"Manual guide",provider_key:"manual-guide",channel_type:"OPENAI",channel_config:{channel_type:"OPENAI",config:{base_url_override:"http://127.0.0.1:9/v1",use_proxy:false,generation_api_policy:{default_api:"chat_completions",disabled_apis:[]}}}},admin.access_token),"guide provider");
  app.ok(await app.api("POST",`/api/admin/provider/${provider.id}/credentials`,{api_key:"synthetic-manual-guide-key",description:"Local browser fixture"},admin.access_token),"guide credential");
  app.ok(await app.api("POST","/api/admin/model",{provider_id:provider.id,public_name:"one",upstream_model_name:"one",capabilities:["CONVERSATION"],is_enabled:true,direct_access_enabled:true,billing_profiles:[]},admin.access_token),"guide model");
  const group=app.ok(await app.api("POST","/api/admin/user-groups",{name:"Manual guide access",default_action:"ALLOW",rules:[],is_enabled:true},admin.access_token),"guide group");
  const memberPath=`/api/admin/user/${admin.subject.user_id}/groups`,membership=app.ok(await app.api("GET",memberPath,undefined,admin.access_token),"guide membership");
  app.ok(await app.api("PUT",memberPath,{expected_access_revision:membership.access_revision,group_ids:[group.state.id]},admin.access_token),"guide membership update");
  await page.navigate("/app/account/models");await page.wait("Boolean(document.querySelector('[data-open-connection]'))","call name");
  await page.click("[data-open-connection]");await page.wait("Boolean(document.querySelector('[data-connection-code]'))","connection guide");
  const guideBefore=page.requests.filter(business).length;await virtualTime();assert.equal(page.requests.filter(business).length,guideBefore,"guide never polls");
  await page.eval("(()=>{const node=document.querySelector('[data-connection-refresh]');node.click();node.click();})()");
  await wait(()=>page.requests.filter(business).length===guideBefore+1,"manual connection refresh");await page.wait("Boolean(document.querySelector('[data-connection-code]'))","guide refreshed");
  assert.equal(page.requests.filter(business).length,guideBefore+1);report.checks.push("native model guide: no timed reads, one explicit refresh, text remains valid");
  await page.viewport(390,844);await page.navigate("/app/account/credit");await page.wait("Boolean(document.querySelector('[data-self-refresh]'))","mobile wallet refresh");
  assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth"),true);await page.screenshot("manual-refresh-wallet-mobile");
  assert.equal(page.errors.length,0);report.result="passed";writeFileSync(join(app.artifactDir,"manual-refresh-report.json"),JSON.stringify(report,null,2));console.log(JSON.stringify(report));
} catch(error) {if(page)await page.screenshot("manual-refresh-failure");throw error;}
finally {await app.close();}
