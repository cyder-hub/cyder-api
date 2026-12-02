import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, createCurrentRateCard, root, wait } from "../helpers/nativeConsole.mjs";
import { nativeAccounts } from "../helpers/accounts.mjs";

export async function run() {
  const app = await productionConsole();
  let page;
  try {
    const { actors, access } = await nativeAccounts(app);
    const m = JSON.parse(readFileSync(join(root,"front/src/i18n/locales/en/messages.json"),"utf8"));
    const provider = app.ok(await app.api("POST","/api/admin/provider",{name:"Browser image Provider",provider_key:"browser-image",channel_type:"OPENAI",channel_config:{channel_type:"OPENAI",config:{base_url_override:"http://127.0.0.1:9/v1",use_proxy:false,generation_api_policy:{default_api:"responses",disabled_apis:[]}}}},access.manager),"image Provider");
    const create = async (name,capabilities) => app.ok(await app.api("POST","/api/admin/model",{provider_id:provider.id,public_name:name,upstream_model_name:name,capabilities,is_enabled:true,direct_access_enabled:true,billing_profiles:[]},access.manager),"native capability Model");
    const primary = await create("image-primary",["CONVERSATION","IMAGE_GENERATION","CONVERSATION_IMAGE_OUTPUT"]);
    const tool = await create("image-tool",["HOSTED_IMAGE_TOOL"]);
    const alternate = await create("image-alternate",["IMAGE_GENERATION","IMAGE_EDIT"]);
    const card = await createCurrentRateCard(app,access.manager,{name:"Image conversation price",scene:"CONVERSATION",currency_code:"USD",pricing:{standard:{tier_mode:"NONE",base:{min_basis_quantity:"0",items:[{selector:{kind:"REQUEST_COUNT"},unit_price:{mode:"FLAT",amount_picos:"10"},charge_trigger:"UPSTREAM_DISPATCHED"}]},tiers:[]},scheduled:null}});
    page = await app.tab(); await page.viewport(1440,1000);
    await page.login(actors.manager.username,actors.manager.password);
    await page.navigate(`/app/admin/model?edit=${primary.id}`);
    await page.wait("!!document.querySelector('#default-image-tool')","native image Model editor");
    const labels = Object.values(m.modelCapabilities.items).map(value=>value.label);
    for (const label of labels) assert.ok(await page.eval(`[...document.querySelectorAll('[data-slot=drawer-content] label')].some(node=>node.textContent.trim().startsWith(${JSON.stringify(label)}))`));
    assert.equal(labels.length,8);
    await page.click("#default-image-tool");
    await page.wait("!!document.querySelector('[role=option]')","hosted tool options");
    await page.eval("[...document.querySelectorAll('[role=option]')].find(node=>node.textContent.includes('image-tool')).setAttribute('data-browser-tool','')");
    await page.click("[data-browser-tool]");
    const imageLabel=m.modelCapabilities.items.IMAGE_EDIT.label;
    await page.eval(`[...document.querySelectorAll('[data-slot=drawer-content] label')].find(node=>node.textContent.trim().startsWith(${JSON.stringify(imageLabel)})).querySelector('[role=checkbox]').setAttribute('data-browser-image-edit','')`);
    await page.eval("document.querySelector('[data-browser-image-edit]').focus()");
    for(const type of ["rawKeyDown","keyUp"]) await page.send("Input.dispatchKeyEvent",{type,key:" ",code:"Space",windowsVirtualKeyCode:32});
    await page.wait("document.querySelector('[data-browser-image-edit]').getAttribute('data-state')==='checked'","keyboard image capability");
    const before=page.requests.length;
    await page.click("[data-slot=drawer-content] button",m.common.save);
    await page.wait("!document.querySelector('#default-image-tool')","native Model save");
    let saved=app.ok(await app.api("GET",`/api/admin/model/${primary.id}`,undefined,access.manager),"saved image capabilities");
    assert.equal(saved.default_image_tool_model_id,tool.id); assert.ok(saved.capabilities.includes("IMAGE_EDIT"));
    assert.equal(page.requests.slice(before).filter(r=>r.method==="PUT"&&new URL(r.url).pathname===`/api/admin/model/${primary.id}`).length,1);
    await page.navigate(`/app/admin/model?edit=${primary.id}`);
    await page.wait("!!document.querySelector('#default-image-tool')","saved image editor");
    await page.click("[role=tab]",m.rateCard.modelBillingTitle);
    const article="article:has(#wallet-CONVERSATION)";
    await page.click(`${article} [role=combobox]`);
    await page.wait("!!document.querySelector('[role=option]')","current price binding");
    await page.eval("[...document.querySelectorAll('[role=option]')].find(node=>node.textContent.includes('Image conversation price')).setAttribute('data-browser-card','')");
    await page.click("[data-browser-card]");
    for(const [wallet,cost,mode] of [[true,true,"WALLET_AND_COST"],[true,false,"WALLET_ONLY"],[false,false,"VALUATION_ONLY"],[false,true,"COST_ONLY"]]) {
      for(const [id,enabled] of [["wallet-CONVERSATION",wallet],["cost-CONVERSATION",cost]]) if(await page.eval(`document.getElementById(${JSON.stringify(id)}).getAttribute('aria-checked')`)!==String(enabled)) await page.click(`#${id}`);
      const revision=saved.billing_profiles.find(p=>p.scene==="CONVERSATION").revision;
      await page.click(`${article} button`,"Save Changes");
      await wait(async()=>{saved=app.ok(await app.api("GET",`/api/admin/model/${primary.id}`,undefined,access.manager),"native policy readback");return saved.billing_profiles.find(p=>p.scene==="CONVERSATION").revision===revision+1;},"one immutable policy version");
      const profile=saved.billing_profiles.find(p=>p.scene==="CONVERSATION");assert.equal(profile.accounting_mode,mode);assert.equal(profile.rate_card_id,card.id);
      await page.wait(`!document.querySelector(${JSON.stringify(article)}).querySelector('button:disabled')`,"billing command settles");
    }
    await page.navigate(`/app/admin/model?edit=${primary.id}`);await page.wait("!!document.querySelector('#default-image-tool')","image persistence reload");
    assert.ok(await page.eval("document.querySelector('#default-image-tool').textContent.includes('image-tool')"));
    await page.viewport(390,844);assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"),true);await page.screenshot("image-model-mobile");
    const logical=app.ok(await app.api("POST","/api/admin/logical_model",{public_name:"browser-image-logical",target_model_id:primary.id,is_enabled:true,capability_policy:{mode:"FOLLOW_TARGET"}},access.manager),"image Logical Model");
    await page.viewport(1440,1000); await page.navigate("/app/admin/logical-model");
    await page.wait("!!document.querySelector('tbody tr')","saved image Logical list");
    await page.eval("[...document.querySelectorAll('tbody tr')].find(node=>node.textContent.includes('browser-image-logical')).setAttribute('data-browser-image-logical','')");
    await page.click("[data-browser-image-logical] button",m.common.edit);
    await page.viewport(390,844);
    await page.wait("!!document.querySelector('#logical-model-target')","image Logical target editor");
    await page.click("#logical-model-target");await page.wait(`!!document.querySelector('[data-logical-target-model="${alternate.id}"]')`,"image physical target");await page.click(`[data-logical-target-model="${alternate.id}"]`);
    assert.equal(await page.eval("document.documentElement.scrollWidth<=innerWidth+1"),true);
    await page.click("[data-slot=drawer-content] button[type=submit]");await page.wait("!document.querySelector('#logical-model-target')","rebound image Logical Model");
    assert.equal(app.ok(await app.api("GET",`/api/admin/logical_model/${logical.id}`,undefined,access.manager),"rebound native target").target_model_id,alternate.id);
    assert.deepEqual(page.errors,[]);
    console.log(JSON.stringify({flow:"imageModels",passed:true,artifactDir:app.artifactDir,accounting_modes:4,capability_labels:8,default_tool:true,logical_rebind:true}));
  } catch(error) {
    if(page) await page.screenshot("image-model-failure").catch(()=>{});
    console.error(JSON.stringify({flow:"imageModels",error:String(error),artifactDir:app.artifactDir}));throw error;
  } finally { await app.close(); }
}
