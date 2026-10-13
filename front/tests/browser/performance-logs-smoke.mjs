#!/usr/bin/env node
import assert from "node:assert/strict";
import { readFileSync,readdirSync,writeFileSync } from "node:fs";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { productionConsole,wait } from "./helpers/productionConsole.mjs";

const app=await productionConsole();
console.log(`artifacts: ${app.artifactDir}`);
const text=JSON.parse(readFileSync("front/src/i18n/locales/en/messages.json","utf8")).performanceLogs;
const report={result:"pending",chrome:app.version,artifactDir:app.artifactDir,checks:[]};
let testPage;
try {
  const password="performance browser administrator password 123";
  const admin=app.ok(await app.api("POST","/api/auth/bootstrap",{password}),"bootstrap");
  const page=await app.tab();testPage=page;await page.login("admin",password);
  await page.navigate("/app/admin/settings#performance-logs");
  await page.wait("Boolean(document.querySelector('[data-performance-logs]'))","performance settings");
  await page.wait(`document.querySelector('[data-performance-logs]').textContent.includes(${JSON.stringify(text.collector.RUNNING)})`,"collector status");
  const before=page.requests.filter(request=>request.url.includes("/performance-logs/status")).length;
  await page.click("[data-performance-logs] button","Refresh");
  await page.wait(`Array.from(document.querySelectorAll('[data-performance-logs] button')).some(node => node.textContent.trim() === 'Refresh' && !node.disabled)`,"refresh completes");
  assert.equal(page.requests.filter(request=>request.url.includes("/performance-logs/status")).length,before+1);
  await page.select("#performance-log-range",text.presets.CUSTOM);
  await page.wait("Boolean(document.querySelector('#performance-log-from'))","custom UTC fields");
  await page.fill("#performance-log-from","2026-10-12T12:00");await page.fill("#performance-log-to","2026-10-12T11:00");
  await page.click("[data-performance-logs] button",text.download);
  await page.wait(`document.querySelector('[data-performance-logs]').textContent.includes(${JSON.stringify(text.errors.INVALID_RANGE)})`,"invalid UTC range");
  await page.select("#performance-log-range",text.presets.WEEK);
  await page.send("Browser.setDownloadBehavior",{behavior:"allow",downloadPath:app.artifactDir,eventsEnabled:true});
  await page.click("[data-performance-logs] button",text.download);
  await page.wait(`document.querySelector('[data-performance-logs]').textContent.includes(${JSON.stringify(text.saved)})`,"download success");
  let download;
  await wait(()=>{download=readdirSync(app.artifactDir).find(name=>/^cyder-performance-\d+-\d+\.jsonl\.gz$/.test(name));return Boolean(download);},"saved gzip");
  const lines=gunzipSync(readFileSync(join(app.artifactDir,download))).toString("utf8").trim().split("\n").map(line=>JSON.parse(line));
  assert.equal(lines.at(-1).kind,"EXPORT_COMPLETE");
  report.checks.push("manual status refresh, custom UTC validation and real gzip download");
  for(const [width,height] of [[1365,900],[390,844]]) {
    await page.viewport(width,height);await page.navigate("/app/admin/settings#performance-logs");
    await page.wait("Boolean(document.querySelector('[data-performance-logs]'))","responsive settings");
    await page.select("#performance-log-range",text.presets.CUSTOM);
    await page.wait("!document.querySelector('[role=option]')","range menu closed");
    assert.equal(await page.eval("document.documentElement.scrollWidth <= window.innerWidth"),true,"no page overflow");
    await page.screenshot(`performance-logs-${width}`);
  }
  report.checks.push("desktop and mobile controls with no horizontal overflow");
  const approval=app.ok(await app.api("POST","/api/auth/reauth",{scope:"user_create",method:"password",password},admin.access_token),"approval").approval_ticket;
  const user=app.ok(await app.api("POST","/api/admin/user",{username:"performance_viewer",nickname:"Performance viewer",currency_code:"USD",opening_balance_micros:0,approval_ticket:approval},admin.access_token),"create User");
  await page.logout();await page.login("performance_viewer",user.password);
  await page.navigate("/app/admin/settings#performance-logs");
  await page.wait("location.pathname === '/app/forbidden'","ordinary User management guard");
  assert.equal(await page.eval("Boolean(document.querySelector('[data-performance-logs]'))"),false);
  const roleApproval=app.ok(await app.api("POST","/api/auth/reauth",{scope:"user_role_change",method:"password",password},admin.access_token),"role approval").approval_ticket;
  app.ok(await app.api("POST",`/api/admin/user/${user.user.id}/role`,{role:"manager",expected_revision:user.user.revision,expected_credential_revision:user.user.credential_revision,approval_ticket:roleApproval},admin.access_token),"manager role");
  await page.login("performance_viewer",user.password);
  const managerBefore=page.requests.length;
  await page.navigate("/app/admin/settings#performance-logs");
  await page.wait("Boolean(document.querySelector('#model-diagnostics'))","manager settings");
  assert.equal(await page.eval("Boolean(document.querySelector('[data-performance-logs]'))"),false);
  assert.equal(page.requests.slice(managerBefore).some(request=>request.url.includes("/performance-logs/")),false);
  assert.equal(page.errors.length,0);report.checks.push("ordinary User guard and manager settings hide performance logs; no browser exceptions");
  report.result="passed";writeFileSync(join(app.artifactDir,"performance-logs-report.json"),JSON.stringify(report,null,2));
  console.log(JSON.stringify(report));
} catch(error) {
  if(testPage) {await testPage.screenshot("performance-logs-failure");console.log(JSON.stringify({path:await testPage.eval("location.pathname"),exceptions:testPage.errors}));}
  throw error;
} finally {await app.close();}
