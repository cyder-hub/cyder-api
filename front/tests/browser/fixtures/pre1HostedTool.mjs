import assert from "node:assert/strict";
import { wait, createCurrentRateCard, database } from "../helpers/productionConsole.mjs";

export async function hostedToolFixture(env, adminAccess, managerAccess, userAccess, userId, key, tokenCardId, upstreamOrigin) {
  const { api, ok } = env;
  const provider = ok(await api("POST", "/api/admin/provider", { name: "ZZ Joint hosted tool", provider_key: "zz-joint-tool", channel_type: "NEW_API", channel_config: { channel_type: "NEW_API", config: { base_url: upstreamOrigin, use_proxy: false, generation_api_policy: { default_api: "responses", disabled_apis: [] } } } }, managerAccess), "tool Provider");
  ok(await api("POST", `/api/admin/provider/${provider.id}/credentials`, { api_key: "synthetic-joint-upstream-key" }, managerAccess), "tool credential");
  const imageKey = { measure: "IMAGE", direction: "OUTPUT", modality: "IMAGE", cache: "NOT_APPLICABLE", purpose: "FINAL_IMAGE", scope: "COMPONENT" };
  const card=await createCurrentRateCard(env,adminAccess,{ name: "Joint tool wallet", scene: "HOSTED_IMAGE_TOOL", currency_code: "USD", pricing_schema_version: 5, pricing: { standard: { tier_mode: "NONE", base: { min_basis_quantity: "0", items: [{ selector: { kind: "USAGE", key: imageKey }, unit_price: { mode: "FLAT", amount_picos: "2000000000" }, charge_trigger: null }] }, tiers: [] }, scheduled: null } });
  const tool = ok(await api("POST", "/api/admin/model", { provider_id: provider.id, public_name: "joint-image-tool", upstream_model_name: "synthetic-upstream-tool", capabilities: ["HOSTED_IMAGE_TOOL"], is_enabled: true, direct_access_enabled: false, billing_profiles: [{ scene: "HOSTED_IMAGE_TOOL", accounting_mode: "WALLET_AND_COST", rate_card_id: card.id }] }, managerAccess), "tool model");
  const primary = ok(await api("POST", "/api/admin/model", { provider_id: provider.id, public_name: "joint-primary", upstream_model_name: "synthetic-tool-primary", capabilities: ["CONVERSATION", "CONVERSATION_IMAGE_OUTPUT"], default_image_tool_model_id: tool.id, is_enabled: true, direct_access_enabled: true, billing_profiles: [{ scene: "CONVERSATION", accounting_mode: "WALLET_AND_COST", rate_card_id: tokenCardId }] }, managerAccess), "tool primary");
  const response = await fetch(env.base + "/ai/openai/responses", { method: "POST", headers: { Authorization: `Bearer ${key.api_key}`, "Content-Type": "application/json" }, body: JSON.stringify({ model: "zz-joint-tool/joint-primary", input: "draw", tools: [{ type: "image_generation" }] }) });
  assert.equal(response.status, 200, "real hosted image request"); await response.json();
  let details;
  await wait(async () => {
    const page = ok(await api("GET", "/api/me/request-records", undefined, userAccess), "tool owned record");
    const row = page.items.find((row) => row.requested_model_name === "zz-joint-tool/joint-primary");
    if (!row) return false;
    details = ok(await api("GET", `/api/me/request-records/${row.request_id}`, undefined, userAccess), "tool detail");
    return details.summary.consumption.state === "DEBITED";
  }, "tool writer and wallet evidence");
  assert.equal(details.summary.consumption.amount, "0.008");
  assert.equal(details.billing.tools.length,1);
  assert.equal(details.billing.pricing.wallet_amount_picos, "6000000000");
  assert.equal(details.billing.tools[0].pricing.wallet_amount_picos, "2000000000");
  const recordId = details.summary.request_id;
  const graph = database(env.dbPath, String.raw`import sqlite3,sys,json
c=sqlite3.connect(sys.argv[1]);r=c.execute('SELECT record_id FROM request_record WHERE request_id=?',(sys.argv[2],)).fetchone()[0]
components=c.execute("SELECT 'PRIMARY',CAST(model_id AS TEXT) FROM request_record WHERE record_id=? UNION ALL SELECT 'HOSTED_IMAGE_TOOL',CAST(v.model_id AS TEXT) FROM request_record_tool t JOIN model_version v ON v.id=t.model_version_id WHERE t.request_record_id=?",(r,r)).fetchall()
debits=c.execute("SELECT CAST(amount_picos AS TEXT) FROM credit_transaction WHERE request_record_id=? AND kind='COST_DEBIT'",(r,)).fetchall()
print(json.dumps({'components':components,'debits':debits}));c.close()`, [recordId]);
  assert.deepEqual(graph.components, [["PRIMARY", String(primary.id)],["HOSTED_IMAGE_TOOL",String(tool.id)]]);
  assert.deepEqual(graph.debits, [["-8000000000"]]);
  return { providerId:String(provider.id),toolId: String(tool.id), primaryId: String(primary.id), requestId: recordId, userId };
}

export async function assertJointStatistics(env, userAccess, userId, toolId, requestCount) {
  const { api, ok } = env;
  async function readCurrent(preset) {
    const time=ok(await api("POST","/api/me/statistics/resolve",{time:{kind:"PRESET",preset}},userAccess),"owned time");
    const input={time:time.time,as_of_ms:time.as_of_ms};
    return {input,value:ok(await api("POST","/api/me/statistics/current",input,userAccess),"real current statistics")};
  }
  let usage,input;
  await wait(async()=>{
    const current=await readCurrent("LAST_SEVEN_DAYS");usage=current.value;input=current.input;
    return usage.query_complete && usage.requests.total===String(requestCount);
  },"real writer personal fact coverage");
  const debits = database(env.dbPath, "import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps([str(r[0]) for r in c.execute(\"SELECT t.amount_picos FROM credit_transaction t WHERE t.user_id=? AND t.kind='COST_DEBIT'\",(int(sys.argv[2]),))]))", [String(userId)]);
  const total = -debits.reduce((sum, value) => sum+BigInt(value), 0n);
  assert.equal(usage.summary.wallet.known_debit_picos, total.toString());
  const pages=[];
  for(const grouping of ["PHYSICAL","LOGICAL"]) {
    const page=ok(await api("POST","/api/me/statistics/models",{...input,grouping},userAccess),"owned model page").models;pages.push(page);
    assert.equal(page.items.reduce((sum,row)=>sum+BigInt(row.requests.total),0n).toString(),String(requestCount));
    assert.equal(page.items.reduce((sum,row)=>sum+BigInt(row.wallet.known_debit_picos),0n).toString(),total.toString());
  }
  assert.equal(pages[0].items.some(row=>row.id===toolId),false,"tool remains within its primary request group");
  assert.equal(usage.requests.success,"4");assert.equal(usage.requests.error,"1");assert.equal(usage.requests.cancelled,"1");
  const today=(await readCurrent("TODAY")).value,yesterday=(await readCurrent("YESTERDAY")).value;
  assert.equal(today.requests.total,"1");assert.equal(yesterday.requests.total,"5");
  assert.equal(today.summary.wallet.known_debit_picos,"3000000000");assert.equal(yesterday.summary.wallet.known_debit_picos,"11000000000");
  return { actual_debit_picos: total.toString(), request_count: requestCount, physical_count: pages[0].total, logical_count: pages[1].total };
}
