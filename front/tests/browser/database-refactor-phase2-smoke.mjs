#!/usr/bin/env node
// Real Current31 serve/UI/Chrome, with authentic revoked Source28 sessions.
import assert from "node:assert/strict";
import {readFileSync,writeFileSync} from "node:fs";
import {join} from "node:path";
import {productionConsole,createCurrentRateCard,database,root,wait} from "./helpers/productionConsole.mjs";

const app=await productionConsole({cutover:true});
const messages=JSON.parse(readFileSync(join(root,"front/src/i18n/locales/en/messages.json"),"utf8"));
const report={result:"pending",chrome:app.version,production_router:true,source_steps:28,current_steps:31,checks:[],million_scale:"SKIPPED_NOT_REQUIRED"};
let page;
try {
  const source=database(app.dbPath,String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]);print(json.dumps({'steps':c.execute('SELECT count(*) FROM __diesel_schema_migrations').fetchone()[0],'revoked':c.execute('SELECT count(*) FROM user_auth_session WHERE revoked_at IS NOT NULL').fetchone()[0],'wallets':[str(r[0]) for r in c.execute('SELECT available_amount_picos FROM credit_account')]}));c.close()`);
  assert.equal(source.steps,31);assert.equal(source.revoked,3);assert.ok(source.wallets.length>=3&&source.wallets.every(value=>value==="0"));
  page=await app.tab();await page.viewport(1440,1000);
  for(const identity of app.cutoverSessions){
    assert.equal((await app.api("GET","/api/me",undefined,identity.access)).status,401);
    await page.send("Network.setCookie",{name:"cyder_session_dev",value:identity.mediator,url:app.base,path:"/api/auth",httpOnly:true,secure:false,sameSite:"Strict"});
    const begin=page.requests.length;
    await page.navigate("/app/account");await page.wait("location.pathname==='/app/login' && !!document.querySelector('input[autocomplete=username]')","old session requires login");
    assert.equal(page.requests.slice(begin).some(item=>item.method==="POST"&&/\/wallet\/adjustments|\/plan(?:\/|$)|\/fx-rates\/(manual|automatic-source|refresh)/.test(new URL(item.url).pathname)),false);
    await page.login(identity.username,identity.password);await page.wait("!!document.querySelector('[data-self-home]')","fresh personal home");
    if(identity.role!=="admin"){
      const start=page.requests.length;await page.navigate("/app/admin/user");await page.wait("location.pathname==='/app/forbidden'","closed management permission");
      assert.equal(page.requests.slice(start).some(item=>new URL(item.url).pathname==="/api/admin/user"),false);
    }
    await page.logout();
  }
  report.checks.push("three authentic Source28 sessions revoked when crossing step29; normal31 browser relogin, no replayed financial commands, admin/manager/user routes remain closed");
  const admin=app.cutoverSessions.find(identity=>identity.role==="admin");
  await page.login(admin.username,admin.password);
  const access=app.ok(await app.api("POST","/api/auth/login/password",{username:admin.username,password:admin.password}),"admin login").access_token;
  const state=()=>app.api("GET","/api/admin/fx-rates/status",undefined,access).then(result=>app.ok(result,"FX state"));
  const initial=await state();assert.equal(initial.current_fact_id,null);assert.equal(initial.automatic_enabled,false);
  await page.navigate("/app/admin/fx-rate");await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.fxRatePage.availability.initialize)})`,"explicit FX initialization");
  await page.click("#fx-rate button",messages.common.view);
  await page.click("button",messages.fxRatePage.manual.action);await page.wait("!!document.querySelector('#fx-manual-rate')","manual FX form");
  await page.fill("#fx-manual-rate","7");await page.click("[role=dialog] button[type=submit]");await page.wait("!document.querySelector('#fx-manual-rate')","manual FX committed");
  const first=await state();assert.ok(first.current_fact_id);assert.equal(first.automatic_enabled,false);
  await page.click("button",messages.fxRatePage.manual.action);await page.wait("!!document.querySelector('#fx-manual-rate')","conflict draft");await page.fill("#fx-manual-rate","8");
  app.ok(await app.api("POST","/api/admin/fx-rates/manual",{expected_revision:first.revision,expected_fact_id:first.current_fact_id,rate_picos:"7100000000000",reason:"Synthetic concurrent browser fact"},access),"concurrent FX");
  const before=page.requests.filter(item=>item.method==="POST"&&new URL(item.url).pathname==="/api/admin/fx-rates/manual").length;
  await page.click("[role=dialog] button[type=submit]");await page.wait("!!document.querySelector('[role=dialog] [role=alert]') && document.querySelector('[role=dialog] button[type=submit]').disabled","FX conflict requires explicit review");
  assert.equal(page.requests.filter(item=>item.method==="POST"&&new URL(item.url).pathname==="/api/admin/fx-rates/manual").length,before+1);
  assert.equal(await page.eval("document.querySelector('#fx-manual-rate').value"),"8");
  await page.click("[role=dialog] button",messages.fxRatePage.manual.reviewCurrent);
  assert.equal(await page.eval("document.querySelector('[role=dialog] button[type=submit]').disabled"),false);
  await page.click("[role=dialog] button",messages.common.cancel);
  report.checks.push("missing FX is explicit; browser initializes manual USD/CNY; stale (revision,fact) conflicts keep draft, block submission and never auto-replay");

  const token=(direction,cache)=>({selector:{kind:"USAGE",key:{measure:"TOKEN",direction,modality:"TEXT",cache,purpose:"STANDARD",scope:"COMPONENT"}},unit_price:{mode:"FLAT",amount_picos:"1000000000000000"},charge_trigger:null});
  const card=await createCurrentRateCard(app,access,{name:"Phase2 fixed unit browser",scene:"CONVERSATION",currency_code:"USD",pricing_schema_version:5,pricing:{standard:{tier_mode:"NONE",base:{min_basis_quantity:"0",items:[token("INPUT","UNCACHED"),token("OUTPUT","NOT_APPLICABLE")]},tiers:[]},scheduled:null}});
  await page.navigate(`/app/admin/rate-card/edit/${card.id}`);await page.wait("!!document.querySelector('[data-rate-card-current]') && /1,000,000/.test(document.querySelector('[data-rate-card-current]').textContent)","fixed million-token prices");
  await page.click("[data-rate-card-current] button",messages.rateCardEditPage.timeline.reuse);await page.wait("!!document.querySelector('[data-rate-card-editor]')","fixed unit editor");
  assert.equal(await page.eval("document.querySelector('[data-rate-card-editor]').textContent.includes('1,000,000') && !document.querySelector('[data-rate-card-editor] input[id*=pricing-quantity]')"),true);
  await page.viewport(390,844);assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"),true);await page.screenshot("phase2-fixed-units-mobile");
  report.checks.push("actual V5 preview/editor show fixed million-token units, no editable pricing basis, mobile viewport remains bounded");

  const user=app.cutoverSessions.find(identity=>identity.role==="user");
  const plan=()=>app.api("GET",`/api/admin/user/${user.user_id}/plan`,undefined,access).then(result=>app.ok(result,"plan"));
  await page.viewport(1440,1000);await page.navigate(`/app/admin/user/${user.user_id}`);await page.wait("!!document.querySelector('#detail-username')","native User detail");
  await page.click("button",messages.userPage.createPlan);await page.wait("!!document.querySelector('#user-plan-grant')","plan form");
  await page.fill("#user-plan-grant","0.25");assert.equal(await page.eval("document.querySelector('#user-plan-cap').value"),"");
  assert.equal(await page.eval("document.querySelector('#user-plan-cap').placeholder"),messages.creditAccount.plan.noCap);
  await page.click("button[type=submit][form=user-plan-form]");await page.wait("!document.querySelector('#user-plan-form')","plan saved");
  const saved=await plan();assert.equal(saved.enabled,false);assert.equal(saved.cap_amount_picos,null);
  await page.click("button",messages.userPage.enablePlan);await wait(async()=>(await plan()).enabled,"plan enabled");
  await page.click("#detail-enabled");await page.click("button",messages.userPage.save);
  await wait(async()=>!app.ok(await app.api("GET",`/api/admin/user/${user.user_id}`,undefined,access),"disabled User").is_enabled,"User disabled");
  assert.equal((await plan()).enabled,true);
  await page.click("button",messages.userPage.disablePlan);await page.wait("!!document.querySelector('[role=alertdialog]')","explicit plan disable confirmation");await page.click("[role=alertdialog] button",messages.userPage.disablePlan);
  await wait(async()=>(await plan()).enabled===false,"plan independently disabled");
  await page.click("#detail-enabled");await page.click("button",messages.userPage.save);
  await wait(async()=>app.ok(await app.api("GET",`/api/admin/user/${user.user_id}`,undefined,access),"enabled User").is_enabled,"User enabled");
  assert.equal((await plan()).enabled,false);
  await page.click("button",messages.userPage.enablePlan);await wait(async()=>(await plan()).enabled,"explicit plan resume");
  const financial=()=>database(app.dbPath,String.raw`import sqlite3,json,sys
c=sqlite3.connect(sys.argv[1]);uid=int(sys.argv[2]);print(json.dumps({'grants':c.execute("SELECT count(*) FROM credit_transaction WHERE user_id=? AND kind='PERIODIC_GRANT'",(uid,)).fetchone()[0],'available':str(c.execute('SELECT available_amount_picos FROM credit_account WHERE user_id=?',(uid,)).fetchone()[0])}));c.close()`,[String(user.user_id)]);
  await wait(()=>financial().grants===1,"one actual grant");assert.equal(financial().available,"250000000000");
  await page.viewport(390,844);assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"),true);await page.screenshot("phase2-independent-plan-mobile");
  report.checks.push("blank fixed-grant cap persists NULL/unlimited; saving leaves plan disabled; User and plan switches remain independent; resume posts one exact250e9picos current-period grant");

  await page.viewport(1440,1000);const requestStart=page.requests.length;
  await page.navigate("/app/admin/record?terminal_stage=UPSTREAM_EXECUTE");await page.wait(`document.body.textContent.includes(${JSON.stringify(messages.recordV22.retiredFilters)})`,"retired URL is rejected");
  assert.equal(page.requests.slice(requestStart).some(item=>new URL(item.url).pathname==="/api/admin/request-records"),false);
  await page.wait("!!document.querySelector('#admin-history-KEY') && !document.querySelector('#admin-history-KEY').disabled","lazy record Key selector ready");
  await page.click("button",messages.recordPage.filter.resetButton);await page.wait("!new URLSearchParams(location.search).has('terminal_stage')","explicit retired-filter reset");
  await wait(()=>page.requests.slice(requestStart).some(item=>new URL(item.url).pathname==="/api/admin/request-records"),"fresh native list query");
  report.checks.push("retired-only record URL issues no list query until a real explicit reset");
  assert.deepEqual(page.errors,[]);report.result="passed";
  console.log(JSON.stringify({...report,artifactDir:app.artifactDir}));
}catch(error){report.error=String(error);if(page)try{writeFileSync(join(app.artifactDir,"phase2-failure-dom.json"),JSON.stringify({page:await page.eval("({href:location.href,text:document.body.textContent})"),requests:page.requests,errors:page.errors},null,2),{mode:0o600});await page.screenshot("phase2-failure");}catch{}throw error;}
finally{writeFileSync(join(app.artifactDir,"database-refactor-phase2-report.json"),JSON.stringify(report,null,2)+"\n",{mode:0o600});page?.close();await app.close();}
