#!/usr/bin/env node

// Production router, disposable migrated SQLite, built UI, and two real Chrome accounts.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdtempSync, mkdirSync, rmSync, symlinkSync, writeFileSync, readFileSync } from "node:fs";
import { createServer } from "node:net";
import { createServer as createHttpServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("../../../", import.meta.url)));
const binary = join(root, "target/debug/cyder-api");
const dist = join(root, "front/dist");
assert.ok(existsSync(binary), "build cyder-api before the console browser smoke");
assert.ok(existsSync(join(dist, "index.html")), "build front before the console browser smoke");
const temporary = mkdtempSync(join(tmpdir(), "cyder-pre1-model-management-"));
const dataDir = join(temporary, "data");
const configDir = join(dataDir, "config");
const dbDir = join(dataDir, "db");
for (const path of [dataDir, configDir, dbDir]) mkdirSync(path, { recursive: true, mode: 0o700 });
symlinkSync(dist, join(temporary, "public"));
const dbPath = join(dbDir, "console.sqlite");
const source = spawnSync("cargo", ["test", "--locked", "-p", "cyder-api", "--test", "user_login_browser_fixture", "write_step17_browser_source", "--", "--ignored", "--exact", "--test-threads=1"], {
  cwd: root, env: { ...process.env, CYDER_USER_LOGIN_BROWSER_SOURCE_PATH: dbPath }, encoding: "utf8", timeout: 120_000,
});
assert.equal(source.status, 0, `disposable source generation failed: ${source.stdout?.slice(-300)} ${source.stderr?.slice(-300)}`);
// The frozen migration fixture intentionally carries a pre-runtime provider
// recipe. Add a current, valid version for this browser execution without
// altering its retained provider version or request evidence.
const recipe = spawnSync("python3", ["-c", String.raw`import json,sqlite3,sys
c=sqlite3.connect(sys.argv[1]); p=c.execute('SELECT current_version_id FROM provider WHERE id=1').fetchone(); assert p
v=c.execute('SELECT provider_id,version_no,name,credential_selection_mode,channel_type FROM provider_version WHERE id=?',p).fetchone(); assert v
config=json.dumps({'base_url_override':None,'use_proxy':False,'generation_api_policy':{'default_api':'chat_completions','disabled_apis':[]}})
c.execute('INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(?,?,?,?,?,?,?,?,?,?)',(9001,v[0],v[1]+1,v[2],1,v[3],1790000000000,v[4],2,config))
c.execute('UPDATE provider SET current_version_id=9001,revision=revision+1,updated_at=1790000000000 WHERE id=1')
for profile_id,model_id,version_no in c.execute('SELECT p.id,p.model_id,v.version_no FROM model_billing_profile p JOIN model_billing_profile_version v ON v.id=p.current_version_id').fetchall():
    new_id=90000+profile_id
    c.execute('INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(?,?,?,?,?,?,?)',(new_id,profile_id,model_id,version_no+1,'COST_ONLY',None,1790000000000))
    c.execute('UPDATE model_billing_profile SET current_version_id=?,revision=revision+1,updated_at=1790000000000 WHERE id=?',(new_id,profile_id))
c.commit(); c.close()`, dbPath], { encoding: "utf8", timeout: 10_000 });
assert.equal(recipe.status, 0, `disposable active recipe failed: ${recipe.stderr?.slice(-300)}`);
const listener = createServer();
await new Promise((resolve) => listener.listen(0, "127.0.0.1", resolve));
const port = listener.address().port;
await new Promise((resolve) => listener.close(resolve));
const base = `http://127.0.0.1:${port}`;
const adminPassword = "browser migration admin password";
const redisUrl = process.argv.find((value) => value.startsWith("--redis-url="))?.slice("--redis-url=".length) ?? null;
const redisConfig = redisUrl ? `redis:\n  url: ${JSON.stringify(redisUrl)}\ncache:\n  catalog:\n    backend: redis\n    redis:\n      key_prefix: 'console-${randomBytes(8).toString("hex")}:'\n` : "";
const configPath = join(configDir, "config.yaml");
writeFileSync(configPath, `host: 127.0.0.1\nport: ${port}\njwt_secret: '${randomBytes(48).toString("base64")}'\ndb_url: '${dbPath}'\nwallet:\n  default_currency: USD\nmanager_auth:\n  browser_origin: '${base}'\nsecret_encryption:\n  encryption_key: '${randomBytes(32).toString("hex")}'\n${redisConfig}`, { mode: 0o600 });
const childEnv = { ...process.env, CYDER_DATA_DIR: dataDir, CYDER_CONFIG_PATH: configPath, CYDER_MANAGER_AUTH_BROWSER_ORIGIN: base };
for (const key of ["CYDER_HOST", "CYDER_PORT", "CYDER_BASE_PATH"]) delete childEnv[key];
const server = spawn(binary, ["serve"], { cwd: temporary, env: childEnv, stdio: ["ignore", "pipe", "pipe"] });
let serverLog = "";
for (const stream of [server.stdout, server.stderr]) stream.on("data", (chunk) => { serverLog += chunk.toString(); });
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function ready() {
  for (let n = 0; n < 600; n += 1) {
    if (server.exitCode !== null) throw new Error(`server exited: ${server.exitCode}`);
    try { if ((await fetch(`${base}/api/ready`)).status === 200) return; } catch { /* Starting. */ }
    await delay(100);
  }
  throw new Error("server did not become ready");
}
async function api(method, path, body, access) {
  const response = await fetch(`${base}${path}`, { method, headers: {
    Origin: base, "Sec-Fetch-Site": "same-origin", "X-Cyder-Auth": "1",
    ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    ...(access ? { Authorization: `Bearer ${access}` } : {}),
  }, body: body === undefined ? undefined : JSON.stringify(body) });
  const payload = (response.headers.get("content-type") ?? "").includes("json") ? await response.json() : null;
  return { status: response.status, data: payload?.data, code: payload?.code, message: payload?.msg };
}
function expectOk(value, label) { assert.equal(value.status, 200, `${label}: HTTP ${value.status} code ${value.code} ${value.message ?? ""}`); return value.data; }
class Cdp {
  constructor(url) {
    this.socket = new WebSocket(url); this.id = 0; this.pending = new Map(); this.requests = []; this.errors = [];
    this.ready = new Promise((resolve, reject) => { this.socket.onopen = resolve; this.socket.onerror = reject; });
    this.socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (!message.id) {
        if (message.method === "Network.requestWillBeSent") this.requests.push(message.params.request.url);
        if (message.method === "Runtime.exceptionThrown") this.errors.push(message.params.exceptionDetails.text);
        return;
      }
      const pending = this.pending.get(message.id); if (!pending) return;
      this.pending.delete(message.id);
      message.error ? pending.reject(new Error(message.error.message)) : pending.resolve(message.result);
    };
  }
  async send(method, params = {}) { await this.ready; const id = ++this.id; const result = new Promise((resolve, reject) => this.pending.set(id, { resolve, reject })); this.socket.send(JSON.stringify({ id, method, params })); return result; }
  async eval(expression) { const result = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text); return result.result.value; }
  close() { this.socket.close(); }
}
const messages=JSON.parse(readFileSync(join(root,"front/src/i18n/locales/en/messages.json"),"utf8"));
let chrome,tab,upstream;
let directoryFails=true;
let directoryReads=0;
const generated=[];
let mockFailure=null;
const syntheticSecret="synthetic-pre1-upstream-credential";
try {
  upstream=createHttpServer(async(request,response)=>{
    try {
    assert.equal(request.headers.authorization,`Bearer ${syntheticSecret}`);
    if(request.url==="/v1/models") {
      directoryReads+=1;response.setHeader("Content-Type","application/json");
      if(directoryFails){response.statusCode=503;response.end(JSON.stringify({error:"synthetic directory failure"}));return;}
      response.end(JSON.stringify({data:[{id:"Alpha-V1"},{id:"Beta-V1"},{id:"Alpha-V1"},{id:" bad "},{other:"missing ID"}]}));return;
    }
    assert.ok(["/v1/chat/completions","/v1/responses"].includes(request.url));let body="";for await(const chunk of request)body+=chunk;
    const input=JSON.parse(body);generated.push(input);
    response.setHeader("Content-Type","application/json");
    if(request.url==="/v1/responses")response.end(JSON.stringify({id:"resp_synthetic",object:"response",status:"completed",model:input.model,output:[{id:"msg_synthetic",type:"message",status:"completed",role:"assistant",content:[{type:"output_text",text:"synthetic completion",annotations:[]}]}],usage:{input_tokens:2,output_tokens:1,total_tokens:3,input_tokens_details:{cached_tokens:0},output_tokens_details:{reasoning_tokens:0}}}));
    else response.end(JSON.stringify({id:"synthetic-pre1",object:"chat.completion",created:1,model:input.model,choices:[{index:0,message:{role:"assistant",content:"synthetic completion"},finish_reason:"stop"}],usage:{prompt_tokens:2,completion_tokens:1,total_tokens:3,prompt_tokens_details:{cached_tokens:0},completion_tokens_details:{reasoning_tokens:0}}}));
    } catch(error) {mockFailure=error;response.statusCode=500;response.end("synthetic fixture failed");}

  });
  await new Promise(resolve=>upstream.listen(0,"127.0.0.1",resolve));
  const upstreamBase=`http://127.0.0.1:${upstream.address().port}/v1`;
  await ready();
  const admin=expectOk(await api("POST","/api/auth/login/password",{username:"admin",password:adminPassword}),"admin login");const access=admin.access_token;
  const group=expectOk(await api("POST","/api/admin/user-groups",{name:"PRE1 browser access",description:null,default_action:"ALLOW",is_enabled:true,rules:[]},access),"group");
  const defaultPolicy=expectOk(await api("GET","/api/admin/user-groups/default",undefined,access),"default policy");
  expectOk(await api("PUT","/api/admin/user-groups/default",{expected_access_revision:defaultPolicy.access_revision,group_id:group.state.id},access),"default group");
  async function createUser(username){const approval=expectOk(await api("POST","/api/auth/reauth",{scope:"user_create",method:"password",password:adminPassword},access),"create approval");return expectOk(await api("POST","/api/admin/user",{username,nickname:username,currency_code:"USD",opening_balance_micros:1000000,approval_ticket:approval.approval_ticket},access),"create User");}
  const alice=await createUser("pre1alice");
  const updatedDefault=expectOk(await api("GET","/api/admin/user-groups/default",undefined,access),"updated default");
  expectOk(await api("PUT","/api/admin/user-groups/default",{expected_access_revision:updatedDefault.access_revision,group_id:null},access),"clear default");
  const bob=await createUser("pre1bob");
  const aliceLogin=expectOk(await api("POST","/api/auth/login/password",{username:"pre1alice",password:alice.password}),"Alice login");
  const bobLogin=expectOk(await api("POST","/api/auth/login/password",{username:"pre1bob",password:bob.password}),"Bob login");
  const key1=expectOk(await api("POST","/api/me/keys",{name:"pre1-key-one"},aliceLogin.access_token),"first User Key");
  const key2=expectOk(await api("POST","/api/me/keys",{name:"pre1-key-two"},aliceLogin.access_token),"second User Key");
  const provider=expectOk(await api("POST","/api/admin/provider",{name:"PRE1 browser Provider",provider_key:"pre1-browser",channel_type:"OPENAI",channel_config:{channel_type:"OPENAI",config:{base_url_override:upstreamBase,use_proxy:false,generation_api_policy:{default_api:"chat_completions",disabled_apis:[]}}}},access),"Provider");
  expectOk(await api("POST",`/api/admin/provider/${provider.id}/credentials`,{api_key:syntheticSecret,description:"Synthetic browser credential"},access),"saved credential");
  const debug=createServer();await new Promise(resolve=>debug.listen(0,"127.0.0.1",resolve));const debugPort=debug.address().port;await new Promise(resolve=>debug.close(resolve));
  chrome=spawn(process.env.CHROME_BIN||"/usr/bin/google-chrome",["--headless=new","--disable-gpu","--disable-dev-shm-usage","--no-first-run","--no-default-browser-check",`--remote-debugging-port=${debugPort}`,`--user-data-dir=${join(temporary,"chrome")}`,"--lang=en-US","about:blank"],{stdio:["ignore","ignore","pipe"]});
  async function debugJson(path,init){for(let n=0;n<100;n++){try{const response=await fetch(`http://127.0.0.1:${debugPort}${path}`,init);if(response.ok)return response.json();}catch{}await delay(100);}throw Error("Chrome startup failed");}
  const version=await debugJson("/json/version");const target=await debugJson(`/json/new?${encodeURIComponent("about:blank")}`,{method:"PUT"});tab=new Cdp(target.webSocketDebuggerUrl);
  for(const method of ["Page.enable","Runtime.enable","Network.enable"])await tab.send(method);
  await tab.send("Page.bringToFront");
  async function waitFor(expression,label){for(let n=0;n<200;n++){try{if(await tab.eval(expression))return;}catch{}await delay(100);}throw Error(`timeout ${label}: url=${await tab.eval("location.href")} body=${await tab.eval("document.body?.innerText.slice(-1600)")} dom=${await tab.eval("[...document.querySelectorAll('[role=dialog]')].map(node=>({text:node.innerText.slice(0,600),html:node.outerHTML.slice(0,300)}))")} requests=${JSON.stringify(tab.requests.slice(-8))} exceptions=${JSON.stringify(tab.errors.slice(-3))}`);}
  async function navigate(path){await tab.send("Page.navigate",{url:`${base}${path}`});await tab.send("Page.bringToFront");}
  async function fill(selector,value){assert.equal(await tab.eval(`(()=>{const input=document.querySelector(${JSON.stringify(selector)});if(!input)return false;Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(value)});input.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`),true,`fill ${selector}`);}
  async function click(selector,text){const expression=`[...document.querySelectorAll(${JSON.stringify(selector)})].find(node=>{const rect=node.getBoundingClientRect();return rect.width>0&&rect.height>0&&${text===undefined?"true":`node.textContent.trim()===${JSON.stringify(text)}`};})`;await waitFor(`Boolean(${expression})`,`control ${text??selector}`);await delay(180);const point=await tab.eval(`(()=>{const node=${expression};node.scrollIntoView({block:'center',behavior:'instant'});const rect=node.getBoundingClientRect();const x=rect.left+rect.width/2,y=rect.top+rect.height/2,hit=document.elementFromPoint(x,y);return {x,y,reachable:hit===node||node.contains(hit)};})()`);assert.equal(point.reachable,true,`reachable ${text??selector}`);delete point.reachable;for(const type of ["mouseMoved","mousePressed","mouseReleased"])await tab.send("Input.dispatchMouseEvent",{type,...point,...(type==="mouseMoved"?{}:{button:"left",clickCount:1})});}
  async function select(selector,label){await click(selector);await click("[role=option]",label);}
  async function login(username,password){await navigate("/app/login");await waitFor("Boolean(document.querySelector('input[autocomplete=username]'))","login form");await fill("input[autocomplete=username]",username);await fill("input[autocomplete=current-password]",password);await tab.eval("document.querySelector('form').dispatchEvent(new Event('submit',{bubbles:true,cancelable:true}))");await waitFor("location.pathname==='/app/account'",`${username} login`);}
  async function logout(){await click('button[aria-label="Account menu"]');await click("[role=menuitem]","Log out this session");await waitFor("location.pathname==='/app/login'","logout");}
  const providerPath=`/app/admin/provider/edit/${provider.id}?tab=models`;
  await tab.send("Emulation.setDeviceMetricsOverride",{width:1440,height:1000,deviceScaleFactor:1,mobile:false});
  await login("admin",adminPassword);await navigate(providerPath);
  await click("button",messages.modelDiscovery.open);await waitFor("Boolean(document.querySelector('[data-model-discovery] #discovery-credential'))","saved credential directory");
  await click("[data-model-discovery] button",messages.modelDiscovery.read);
  await waitFor("document.querySelector('[data-model-discovery]')?.innerText.includes('Incomplete')","incomplete directory");
  assert.equal(await tab.eval("[...document.querySelectorAll('[data-model-discovery] [role=checkbox]')].filter(node=>!node.disabled&&node.id!=='discovery-unmatched').length"),0,"incomplete cannot select");
  directoryFails=false;await click("[data-model-discovery] button",messages.modelDiscovery.read);
  await waitFor("document.querySelector('[data-model-discovery]')?.innerText.includes('Alpha-V1')","complete directory");
  assert.equal(generated.length,0,"directory and management reads must not generate");
  assert.equal(await tab.eval("[...document.querySelectorAll('[data-model-discovery] [role=checkbox]')].filter(node=>node.id!=='discovery-unmatched'&&node.getAttribute('aria-checked')==='true').length"),0,"no initial selection");
  await click("[data-model-discovery] button",messages.modelDiscovery.selectPage);
  await click("[data-model-discovery] button","Add 2 with defaults");
  await waitFor("document.querySelector('[data-model-import-results]')?.innerText.includes('Created')","default import results");
  await click("[data-model-discovery] button",messages.common.close);
  const detail=expectOk(await api("GET",`/api/admin/provider/${provider.id}/detail`,undefined,access),"imported Provider");
  const alpha=detail.models.find(model=>model.upstream_model_name==="Alpha-V1");const beta=detail.models.find(model=>model.upstream_model_name==="Beta-V1");assert.ok(alpha&&beta);assert.equal(detail.models.length,2);
  for(const model of detail.models){assert.equal(model.public_name,model.upstream_model_name);assert.ok(model.is_enabled&&model.direct_access_enabled);assert.equal(model.billing_profiles[0].accounting_mode,"COST_ONLY");assert.equal(model.billing_profiles[0].rate_card_id,null);}
  const aliceModels=expectOk(await api("GET","/api/me/models",undefined,aliceLogin.access_token),"immediate authorized models");assert.ok(aliceModels.items.some(model=>model.model_id===alpha.id||model.id===alpha.id));
  await navigate(`/app/admin/model?edit=${alpha.id}`);await waitFor("Boolean(document.querySelector('#upstream_model_name'))","name editor");
  assert.equal(await tab.eval("document.querySelector('#public_name')===null"),true,"same names initially use one field");
  await click("#custom-call-name");await fill("#public_name","Friendly Alpha");await click("[data-slot=drawer-content] button",messages.common.save);
  await waitFor("!document.querySelector('#upstream_model_name')","saved custom name");
  const renamed=expectOk(await api("GET",`/api/admin/model/${alpha.id}`,undefined,access),"renamed model");assert.equal(renamed.public_name,"Friendly Alpha");assert.equal(renamed.upstream_model_name,"Alpha-V1");
  const key=(direction,cache)=>({measure:"TOKEN",direction,modality:"TEXT",cache,purpose:"STANDARD",scope:"COMPONENT"});
  const price={standard:{tier_basis:null,base:{min_basis_quantity:0,items:[{selector:{kind:"USAGE",key:key("INPUT","UNCACHED")},unit_price:{mode:"FLAT",amount_picos:1000000000,pricing_quantity:1},charge_trigger:null},{selector:{kind:"USAGE",key:key("OUTPUT","NOT_APPLICABLE")},unit_price:{mode:"FLAT",amount_picos:1000000000,pricing_quantity:1},charge_trigger:null}]},tiers:[]},scheduled:null};
  const card=expectOk(await api("POST","/api/admin/rate-card",{name:"PRE1 browser price",description:null,scene:"CONVERSATION",currency_code:"USD",effective_from:Date.now()-120000,pricing_schema_version:3,pricing:price},access),"price card");
  expectOk(await api("PUT",`/api/admin/model/${alpha.id}/billing-profile/CONVERSATION`,{expected_revision:0,accounting_mode:"COST_ONLY",rate_card_id:card.id},access),"individual card binding");
  await navigate(`/app/admin/model?edit=${alpha.id}`);await waitFor("Boolean(document.querySelector('#upstream_model_name'))","saved model editor");
  await click("[role=tab]",messages.rateCardV2.modelBillingTitle);await click("button",messages.priceSimulation.run);await waitFor("Boolean(document.querySelector('[data-price-simulation]'))","shared saved simulation");
  await click("[data-price-simulation] button",messages.priceSimulation.run);await waitFor("Boolean(document.querySelector('[data-simulation-result]'))","simulation result");assert.equal(await tab.eval("document.querySelector('[data-simulation-result]').innerText.includes('Complete') && document.querySelector('[data-simulation-result]').innerText.includes('USD')"),true,"saved simulation computes a complete original-currency price");
  assert.equal(generated.length,0,"price simulation must not generate");
  await fill("#simulation-token_input_uncached","2");await waitFor("document.querySelector('[data-simulation-result]')?.innerText.includes('Out of date')","edited simulation invalidates result");
  await click("[data-price-simulation] button",messages.common.close);await navigate(providerPath);
  await click(`[data-model-id="${alpha.id}"] [role=checkbox]`);await click("[data-model-batch-selection] button",messages.modelBatch.open);
  await waitFor("Boolean(document.querySelector('#batch-kind'))","Provider batch dialog");await select("#batch-kind",messages.modelBatch.kinds.ACCOUNTING);await select("#batch-scene",messages.modelCapabilities.items.CONVERSATION.label);await select("#batch-wallet",messages.modelBatch.switches.ON);
  await click("[data-model-batch-dialog] button",messages.modelBatch.preview);await waitFor("Boolean(document.querySelector('[data-model-batch-preview]'))","wallet preview");
  await select("#batch-cost",messages.modelBatch.switches.OFF);assert.equal(await tab.eval("document.querySelector('[data-model-batch-preview]')===null"),true,"patch changes invalidate preview");
  await click("[data-model-batch-dialog] button",messages.modelBatch.preview);await waitFor("Boolean(document.querySelector('[data-model-batch-preview]'))","new wallet preview");await click("[data-model-batch-dialog] button",messages.modelBatch.apply);await waitFor("document.querySelector('[data-model-batch-results]')?.innerText.includes('Changed')","wallet policy result");await click("[data-model-batch-dialog] button",messages.common.close);
  const walletProfile=expectOk(await api("GET",`/api/admin/model/${alpha.id}`,undefined,access),"wallet profile");assert.equal(walletProfile.billing_profiles[0].accounting_mode,"WALLET_ONLY");assert.equal(walletProfile.billing_profiles[0].rate_card_id,card.id);
  await tab.send("Emulation.setDeviceMetricsOverride",{width:390,height:844,deviceScaleFactor:1,mobile:true});await navigate("/app/admin/model");await waitFor("Boolean(document.querySelector('[data-model-batch-selection]'))","mobile library selection");
  await tab.eval("(()=>{const node=[...document.querySelectorAll('article')].find(node=>node.innerText.includes('Beta-V1'));node.querySelector('[role=checkbox]').click();})()");await click("[data-model-batch-selection] button",messages.modelBatch.open);await waitFor("Boolean(document.querySelector('#batch-enabled'))","mobile shared batch");
  await select("#batch-enabled",messages.modelBatch.switches.OFF);await click("[data-model-batch-dialog] button",messages.modelBatch.preview);await waitFor("Boolean(document.querySelector('[data-model-batch-preview]'))","mobile state preview");assert.equal(await tab.eval("document.documentElement.scrollWidth<=innerWidth+1"),true,"mobile dialog fits viewport");await click("[data-model-batch-dialog] button",messages.modelBatch.apply);await waitFor("Boolean(document.querySelector('[data-model-batch-results]'))","mobile result");await click("[data-model-batch-dialog] button",messages.common.close);
  const betaSaved=expectOk(await api("GET",`/api/admin/model/${beta.id}`,undefined,access),"mobile saved model");assert.equal(betaSaved.is_enabled,false);assert.equal(betaSaved.direct_access_enabled,true);
  const logical=expectOk(await api("POST","/api/admin/logical_model",{public_name:"pre1-shortcut",description:null,target_model_id:alpha.id,is_enabled:true,capability_policy:{mode:"FOLLOW_TARGET"}},access),"Logical shortcut");
  expectOk(await api("PUT",`/api/admin/user-groups/${group.state.id}`,{expected_revision:group.state.revision,name:group.state.name,description:null,default_action:"DENY",is_enabled:true,rules:[{effect:"ALLOW",target:{target_kind:"LOGICAL_MODEL",target_id:logical.id}}]},access),"Logical-only policy");
  async function proxy(path,body,secret,extra={}){const response=await fetch(`${base}${path}`,{method:body===undefined?"GET":"POST",headers:{Authorization:`Bearer ${secret}`,...(body===undefined?{}:{"Content-Type":"application/json"}),...extra},body:body===undefined?undefined:JSON.stringify(body)});const result=await response.json();assert.equal(response.status,200,`proxy ${path}: HTTP ${response.status}`);return result;}
  for(const path of ["/ai/openai/models","/ai/anthropic/models","/ai/gemini/models"]){const directory=await proxy(path,undefined,key1.api_key);assert.ok(JSON.stringify(directory).includes("pre1-shortcut"));assert.equal(JSON.stringify(directory).includes("pre1-browser/Friendly Alpha"),false,"Logical grant does not allow direct calls");}
  const beforeWallet=expectOk(await api("GET","/api/me/overview",undefined,aliceLogin.access_token),"wallet before");
  for(const [index,path,body] of [
    [0,"/ai/openai/chat/completions",{model:"pre1-shortcut",messages:[{role:"user",content:"synthetic prompt"}],stream:false}],
    [1,"/ai/openai/responses",{model:"pre1-shortcut",input:"synthetic prompt",stream:false}],
    [2,"/ai/anthropic/messages",{model:"pre1-shortcut",max_tokens:32,messages:[{role:"user",content:"synthetic prompt"}],stream:false}],
    [3,"/ai/gemini/models/pre1-shortcut:generateContent",{contents:[{role:"user",parts:[{text:"synthetic prompt"}]}]}]
  ])await proxy(path,body,index%2?key2.api_key:key1.api_key,path.includes("anthropic")?{"anthropic-version":"2023-06-01"}:{});
  assert.equal(generated.length,4);assert.ok(generated.every(input=>input.model==="Alpha-V1"));
  let records;for(let n=0;n<100;n++){records=expectOk(await api("GET","/api/me/request-records",undefined,aliceLogin.access_token),"record projection");if(records.total===4)break;await delay(100);}assert.equal(records.total,4);assert.equal(new Set(records.items.map(record=>record.key_name)).size,2,"both Keys share User usage");assert.ok(records.items.every(record=>record.consumption.state==="DEBITED"));
  const afterWallet=expectOk(await api("GET","/api/me/overview",undefined,aliceLogin.access_token),"wallet after");const decimalPicos=value=>{const negative=value.startsWith("-");const [whole,fraction=""]=(negative?value.slice(1):value).split(".");return (negative?-1n:1n)*BigInt(whole+fraction.padEnd(12,"0"));};assert.ok(decimalPicos(afterWallet.balance)<decimalPicos(beforeWallet.balance));
  const historical=expectOk(await api("GET",`/api/me/request-records/${records.items[0].request_id}`,undefined,aliceLogin.access_token),"wallet-only historical detail");assert.equal(historical.wallet_pricing_components.length,1);assert.equal(Object.hasOwn(historical,"valuation_lines"),false);assert.equal(historical.sensitive_content.status,"DISABLED");assert.deepEqual(historical.sensitive_content.rules,[]);assert.equal((await api("GET",`/api/me/request-records/${records.items[0].request_id}`,undefined,bobLogin.access_token)).status,404);
  const policyChange=expectOk(await api("POST","/api/admin/model/batch-update",{kind:"ACCOUNTING",targets:[{model_id:alpha.id,expected_revision:walletProfile.revision,expected_profile_revision:walletProfile.billing_profiles[0].revision}],scene:"CONVERSATION",patch:{wallet_debit_enabled:false,cost_included:true}},access),"change current policy after records");
  assert.equal(policyChange.results[0].status,"APPLIED",JSON.stringify(policyChange.results[0]));
  const currentPolicy=expectOk(await api("GET",`/api/admin/model/${alpha.id}`,undefined,access),"current policy after batch");assert.equal(currentPolicy.billing_profiles[0].accounting_mode,"COST_ONLY");
  const retained=expectOk(await api("GET",`/api/me/request-records/${records.items[0].request_id}`,undefined,aliceLogin.access_token),"retained pricing");assert.deepEqual(retained,historical,"current policies cannot rewrite frozen wallet evidence");
  assert.equal((await api("POST","/api/admin/model/batch-update/preview",{kind:"MODEL_STATE",targets:[{model_id:alpha.id,expected_revision:walletProfile.revision}],patch:{is_enabled:false}},aliceLogin.access_token)).status,403);
  await logout();await login("pre1alice",alice.password);const userStart=tab.requests.length;
  await navigate("/app/account/models");await waitFor("document.body.innerText.includes('Friendly Alpha')","Logical-only personal model");await click("[data-self-models] button",messages.selfModels.price);await waitFor("document.querySelector('[data-slot=popover-content]')?.innerText.includes('No wallet debit for the main call')","free primary price explanation");assert.equal(await tab.eval(`document.querySelector('[data-slot=popover-content]')?.innerText.includes(${JSON.stringify(messages.selfModels.priceNote)})`),true,"free explanation includes separate tools");
  await navigate("/app/account/records");await waitFor("Boolean(document.querySelector('[data-self-record-item]'))","User retained records");await click("[data-self-record-item]");await waitFor("document.body.innerText.includes('Request overview')","User wallet detail");assert.deepEqual(tab.requests.slice(userStart).filter(url=>url.includes('/api/admin/')),[]);
  await tab.send("Input.dispatchKeyEvent",{type:"keyDown",key:"Escape",code:"Escape",windowsVirtualKeyCode:27});await tab.send("Input.dispatchKeyEvent",{type:"keyUp",key:"Escape",code:"Escape",windowsVirtualKeyCode:27});await waitFor("document.querySelector('[data-slot=sheet-content]')===null","close record detail before logout");
  expectOk(await api("POST","/api/admin/model/batch-update",{kind:"MODEL_STATE",targets:[{model_id:beta.id,expected_revision:betaSaved.revision}],patch:{is_enabled:true}},access),"enable next Logical target");
  expectOk(await api("PUT",`/api/admin/logical_model/${logical.id}`,{expected_revision:logical.revision,public_name:"pre1-shortcut",description:null,target_model_id:beta.id,is_enabled:true,capability_policy:{mode:"FOLLOW_TARGET"}},access),"rebind Logical target");
  await proxy("/ai/openai/chat/completions",{model:"pre1-shortcut",messages:[{role:"user",content:"synthetic rebound prompt"}],stream:false},key2.api_key);
  assert.equal(generated.at(-1).model,"Beta-V1","new calls follow the new target");
  assert.equal(expectOk(await api("GET","/api/me/overview",undefined,aliceLogin.access_token),"rebound free wallet").balance,afterWallet.balance,"default unbound target does not debit the shared wallet");
  assert.deepEqual(expectOk(await api("GET",`/api/me/request-records/${records.items[0].request_id}`,undefined,aliceLogin.access_token),"frozen pre-rebind identity"),historical);
  await navigate("/app/account/models");await waitFor("document.body.innerText.includes('Beta-V1')","rebound personal directory");assert.equal(await tab.eval("document.querySelector('[data-self-models]').innerText.includes('Friendly Alpha')"),false);
  const currentGroup=expectOk(await api("GET",`/api/admin/user-groups/${group.state.id}`,undefined,access),"current group revision");
  expectOk(await api("PUT",`/api/admin/user-groups/${group.state.id}`,{expected_revision:currentGroup.state.revision,name:group.state.name,description:null,default_action:"DENY",is_enabled:true,rules:[{effect:"ALLOW",target:{target_kind:"LOGICAL_MODEL",target_id:logical.id}},{effect:"DENY",target:{target_kind:"MODEL",target_id:beta.id}}]},access),"explicit physical denial");
  const upstreamCount=generated.length;const denied=await fetch(`${base}/ai/openai/chat/completions`,{method:"POST",headers:{Authorization:`Bearer ${key1.api_key}`,"Content-Type":"application/json"},body:JSON.stringify({model:"pre1-shortcut",messages:[{role:"user",content:"synthetic denied prompt"}],stream:false})});await denied.arrayBuffer();assert.equal(denied.status,403);assert.equal(generated.length,upstreamCount,"explicit physical DENY prevents dispatch");
  assert.deepEqual(expectOk(await api("GET",`/api/me/request-records/${records.items[0].request_id}`,undefined,aliceLogin.access_token),"owned history after access revoked"),historical);
  await logout();await login("pre1bob",bob.password);await navigate("/app/account/models");await waitFor("document.body.innerText.includes('No visible models')","second account isolation");assert.equal(await tab.eval("document.body.innerText.includes('Friendly Alpha')"),false);
  assert.equal(mockFailure,null);assert.deepEqual(tab.errors,[]);assert.equal(serverLog.includes(syntheticSecret)||serverLog.includes(key1.api_key)||serverLog.includes(key2.api_key),false,"credentials do not enter process logs");
  console.log(JSON.stringify({passed:true,browser:version.Browser,real_router:true,desktop:true,mobile:true,users:2,directory_reads:directoryReads,default_import:true,custom_name:true,saved_price_simulation:true,both_batch_entries:true,four_protocol_calls:true,shared_user_wallet:true,historical_wallet_frozen:true,logical_rebind:true,explicit_physical_deny:true,personal_isolation:true}));
} catch(error){console.error(error);console.error(`server_exit=${server.exitCode}; logs_omitted=true`);process.exitCode=1;}
finally {
  tab?.close();chrome?.kill("SIGTERM");server.kill("SIGTERM");upstream?.closeAllConnections();upstream?.close();
  await Promise.race([new Promise(resolve=>server.once("exit",resolve)),delay(20000)]);if(server.exitCode===null)server.kill("SIGKILL");
  if(process.env.CYDER_KEEP_BROWSER_SOURCE)console.error(`fixture_path=${temporary}`);else rmSync(temporary,{recursive:true,force:true,maxRetries:5,retryDelay:100});
}
