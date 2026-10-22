import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { applyPreset, buildSimulationUsage, canAcceptSimulation, emptyUsageDraft, isValidQuantity, labelToken, presetsForScene, selectorLabelId, simulationPricingAt, simulationSignature, specLabels, totalInputQuantity } from "../src/components/pricing/priceSimulationState.ts";
import { formatPicoAmountString } from "../src/utils/exactAmounts.ts";

test("conversation and cache presets fill separate partitions with explicit zero for unused quantities", () => {
  const expected={short:["1000","500","0","0"],daily:["8000","2000","0","0"],long:["64000","4000","0","0"],cacheRead:["1000","1000","7000","0"],cacheWrite:["1000","1000","0","7000"]};
  for(const [preset,values] of Object.entries(expected)) {
    const draft=applyPreset("CONVERSATION",preset);
    assert.deepEqual(["token_input_uncached","token_output","token_input_cache_read","token_input_cache_write"].map(id=>draft.quantities.find(q=>q.id===id).quantity),values);
    assert.equal(draft.quantities.some(q=>q.id==="token_input_aggregate"),false);
    assert.equal(totalInputQuantity(draft),String(BigInt(values[0])+BigInt(values[2])+BigInt(values[3])));
    assert.equal(draft.quantities.every(q=>q.unknown===false),true);
    assert.equal(buildSimulationUsage("CONVERSATION",draft,null).ok,true);
  }
  assert.throws(()=>applyPreset("EMBEDDING","cacheRead"));
});

test("image and utility presets stay within their scene and preserve editable assumptions", () => {
  for(const scene of ["CONVERSATION","IMAGE_GENERATION","IMAGE_EDIT","HOSTED_IMAGE_TOOL"]) for(const [preset,count] of [["oneImage",1],["fourImages",4]]) for(const size of ["1024x1024","1024x1536","1536x1024"]) {
    const draft=applyPreset(scene,preset,size);
    assert.equal(draft.quantities.find(q=>q.id==="image_final").quantity,String(count));
    assert.equal(draft.images.length,count);
    const result=buildSimulationUsage(scene,draft,null);assert.equal(result.ok,true);
    assert.deepEqual([result.usage.images[0].width,result.usage.images[0].height],size.split("x").map(Number));
    assert.equal(result.usage.images[0].quality,null,"image presets must not guess provider quality");
  }
  for(const scene of ["EMBEDDING","RERANK","COUNT_TOKENS"]) {
    assert.deepEqual(presetsForScene(scene),["inputSmall","inputLarge"]);
    assert.equal(applyPreset(scene,"inputSmall").quantities.find(q=>q.id==="token_input_uncached").quantity,"1000");
    assert.equal(applyPreset(scene,"inputLarge").quantities.find(q=>q.id==="token_input_uncached").quantity,"8000");
  }
});

test("usage integer boundaries distinguish zero, empty, unknown and exact values above JS safe integer", () => {
  for(const value of ["0","9007199254740993","9223372036854775807"]) assert.equal(isValidQuantity(value),true,value);
  for(const value of ["","-1","1.5","+1","1e3","9223372036854775808"]) assert.equal(isValidQuantity(value),false,value);
  const draft=emptyUsageDraft("CONVERSATION");draft.quantities[0].quantity="";
  assert.equal(buildSimulationUsage("CONVERSATION",draft,null).ok,false);
  draft.quantities[0].unknown=true;
  let result=buildSimulationUsage("CONVERSATION",draft,null);assert.equal(result.ok,true);assert.deepEqual(result.usage.quantities[0].value,{state:"UNKNOWN"});
  assert.equal(totalInputQuantity(draft),null);
  draft.quantities[0].unknown=false;draft.quantities[0].quantity="9007199254740993";
  result=buildSimulationUsage("CONVERSATION",draft,null);assert.equal(result.usage.quantities[0].value.quantity,"9007199254740993");
  assert.equal(formatPicoAmountString("9223372036854775807","USD"),"USD 9223372.036854775807");
  draft.quantities.push({...draft.quantities[0]});assert.equal(buildSimulationUsage("CONVERSATION",draft,null).error,"invalidSelector");
});

test("image labels come from card specifications, never guessed namespaced values", () => {
  const label={namespace:"saved-provider",value:"high"};
  const pricing={standard:{tier_basis:null,base:{min_basis_quantity:0,items:[{selector:{kind:"USAGE"},unit_price:{mode:"SPEC_TABLE",rows:[{spec:{quality:label,resolution_tier:null}}]}}]},tiers:[]},scheduled:null};
  assert.deepEqual(specLabels(pricing,"quality"),[label]);
  const draft=applyPreset("IMAGE_GENERATION","oneImage");draft.images[0].quality=labelToken(label);
  let result=buildSimulationUsage("IMAGE_GENERATION",draft,pricing);assert.equal(result.ok,true);assert.deepEqual(result.usage.images[0].quality,label);
  draft.images[0].quality=labelToken({namespace:"guess",value:"high"});assert.equal(buildSimulationUsage("IMAGE_GENERATION",draft,pricing).error,"invalidImage");
  draft.images[0].unknown=true;result=buildSimulationUsage("IMAGE_GENERATION",draft,pricing);assert.equal(result.ok,true);assert.equal(result.usage.images[0],null);
  draft.images=Array(33).fill(draft.images[0]);assert.equal(buildSimulationUsage("IMAGE_GENERATION",draft,pricing).error,"tooMany");
});

function imageVersion(id, effectiveFrom, schema = 3, cancelledAt = null) {
  const quality = { namespace: `version-${id}`, value: "quality" };
  const resolution = { namespace: `version-${id}`, value: "resolution" };
  const profile = {
    tier_basis: null,
    base: { min_basis_quantity: 0, items: [{
      selector: { kind: "USAGE" },
      unit_price: { mode: "SPEC_TABLE", rows: [{ spec: { quality, resolution_tier: resolution } }] },
    }] },
    tiers: [],
  };
  return {
    id, version_no: id, effective_from: effectiveFrom, cancelled_at: cancelledAt,
    pricing_schema_version: schema,
    pricing: { standard: profile, scheduled: null },
  };
}

test("saved image simulation selects specifications at historical, current and future timestamps", () => {
  const history = imageVersion(1, 100, 2);
  const current = imageVersion(2, 200);
  const future = imageVersion(3, 300);
  const cancelled = imageVersion(4, 250, 3, 0);
  const versions = [future, cancelled, history, current];
  const order = [...versions];
  const target = { kind: "MODEL_BINDING", scene: "IMAGE_GENERATION", modelId: 10, modelRevision: 0, profileRevision: 0, versions };
  for (const [at, expected] of [[100, history], [199, history], [200, current], [250, current], [299, current], [300, future], [400, future]]) {
    const pricing = simulationPricingAt(target, at);
    assert.equal(pricing, expected.pricing, `version at ${at}`);
    const draft = applyPreset(target.scene, "oneImage");
    for (const [field, specField] of [["quality", "quality"], ["resolution", "resolution_tier"]]) {
      const labels = specLabels(pricing, specField);
      assert.deepEqual(labels, [{ namespace: `version-${expected.id}`, value: field }]);
      draft.images[0][field] = labelToken(labels[0]);
    }
    const built = buildSimulationUsage(target.scene, draft, pricing);
    assert.equal(built.ok, true);
    assert.equal(built.usage.images[0].quality.namespace, `version-${expected.id}`);
    assert.equal(built.usage.images[0].resolution_tier.namespace, `version-${expected.id}`);
  }
  assert.deepEqual(versions, order, "selecting metadata must not sort or change the saved timeline");
  const draft = applyPreset(target.scene, "oneImage");
  draft.images[0].quality = labelToken(specLabels(history.pricing, "quality")[0]);
  assert.equal(buildSimulationUsage(target.scene, draft, simulationPricingAt(target, 300)).error, "invalidImage", "outdated selections require explicit reselection");
});

test("simulation metadata has no current-version fallback before publication and keeps draft semantics", () => {
  const version = imageVersion(10, 100);
  const target = { kind: "MODEL_BINDING", scene: "IMAGE_GENERATION", modelId: 10, modelRevision: 0, profileRevision: 0, versions: [version] };
  for (const at of [99, -1, NaN, Infinity]) {
    assert.equal(simulationPricingAt(target, at), null);
    assert.deepEqual(specLabels(simulationPricingAt(target, at), "quality"), []);
  }
  assert.equal(simulationPricingAt({ ...target, versions: [] }, 300), null);
  assert.equal(simulationPricingAt({ ...target, versions: [{ ...version, cancelled_at: 1 }] }, 300), null);
  const tied = { ...imageVersion(11, 100), version_no: 1 };
  assert.equal(simulationPricingAt({ ...target, versions: [tied, version] }, 100), tied.pricing, "same-instant tie uses the backend's version ID ordering");
  const draft = { kind: "DRAFT", scene: "IMAGE_GENERATION", currency: "USD", pricing: version.pricing };
  for (const at of [0, 100, 300]) assert.equal(simulationPricingAt(draft, at), version.pricing);
  assert.equal(simulationPricingAt({ ...draft, pricing: null }, 300), null);
  assert.equal(simulationPricingAt(null, 300), null);
});

test("saved version updates invalidate simulation tickets even at an unchanged timestamp", () => {
  const version = imageVersion(1, 100);
  const target = { kind: "MODEL_BINDING", scene: "IMAGE_GENERATION", modelId: 10, modelRevision: 0, profileRevision: 0, versions: [version] };
  const draft = applyPreset(target.scene, "oneImage");
  const time = "2030-01-01T10:00";
  const ticket = { serial: 1, signature: simulationSignature(target, draft, time) };
  for (const versions of [[{ ...version, cancelled_at: 200 }], [version, imageVersion(2, 200)], [{ ...version, pricing: imageVersion(3, 100).pricing }]]) {
    assert.equal(canAcceptSimulation(1, simulationSignature({ ...target, versions }, draft, time), true, ticket), false);
  }
});

test("late results cannot survive any input, price draft, saved revision, time or dialog change", async () => {
  const target={kind:"DRAFT",scene:"CONVERSATION",currency:"USD",pricing:{standard:null,scheduled:null}};
  const draft=applyPreset("CONVERSATION","short");const signature=simulationSignature(target,draft,"2030-01-01T10:00");
  const ticket={serial:1,signature};
  assert.equal(canAcceptSimulation(1,signature,true,ticket),true);
  for(const changed of [simulationSignature({...target,currency:"CNY"},draft,"2030-01-01T10:00"),simulationSignature(target,applyPreset("CONVERSATION","daily"),"2030-01-01T10:00"),simulationSignature(target,draft,"2030-01-01T11:00")]) assert.equal(canAcceptSimulation(1,changed,true,ticket),false);
  assert.equal(canAcceptSimulation(1,simulationSignature({...target,pricing:{standard:{base:{items:[]}},scheduled:null}},draft,"2030-01-01T10:00"),true,ticket),false);
  const saved={kind:"MODEL_BINDING",scene:"CONVERSATION",modelId:10,modelRevision:1,profileRevision:2,versions:[]};
  const savedTicket={serial:1,signature:simulationSignature(saved,draft,"2030-01-01T10:00")};
  for(const patch of [{modelRevision:2},{profileRevision:3},{modelId:11},{scene:"IMAGE_GENERATION"}]) assert.equal(canAcceptSimulation(1,simulationSignature({...saved,...patch},draft,"2030-01-01T10:00"),true,savedTicket),false);
  assert.equal(canAcceptSimulation(2,signature,true,ticket),false);
  assert.equal(canAcceptSimulation(1,signature,false,ticket),false);
  let resolve;const late=new Promise(r=>{resolve=r});const output=[];
  const completion=late.then(value=>{if(canAcceptSimulation(2,signature,true,ticket))output.push(value)});
  resolve("old amount");await completion;assert.deepEqual(output,[]);
  const selector=buildSimulationUsage("CONVERSATION",draft,null).usage.quantities[0].key;
  assert.equal(selectorLabelId({key:selector,kind:"USAGE"}),"token_input_uncached");
});

test("all entry points share dialog and structural draft builder; monetary arithmetic stays on the server", async () => {
  const read=path=>readFile(new URL(path,import.meta.url),"utf8");
  const [dialog,panel,create,edit,service]=await Promise.all([
    "../src/components/pricing/PriceSimulationDialog.vue","../src/pages/model-edit/components/ModelRateCardPanel.vue","../src/pages/rate-card/RateCardNewPage.vue","../src/pages/rate-card/RateCardEditPage.vue","../src/services/priceSimulation.ts",
  ].map(read));
  for(const source of [panel,create,edit]) assert.match(source,/PriceSimulationDialog/);
  for(const source of [create,edit]) assert.match(source,/buildPricingV5Structure/);
  assert.match(panel,/profileRevision: profile\.revision/);assert.match(panel,/modelRevision: props\.modelRevision/);
  assert.match(panel,/versions: card\?\.versions \?\? \[\]/);
  assert.doesNotMatch(panel,/buildRateCardLifecycleCapabilities/);
  assert.match(dialog,/simulationPricingAt\(props\.target, pricingAt\.value\)/);
  assert.match(dialog,/buildSimulationUsage\(scene\.value, draft\.value, pricing\.value\)/);
  for (const field of ["quality", "resolution_tier"]) assert.ok(dialog.includes(`specLabels(pricing.value, "${field}")`));
  assert.match(dialog,/canAcceptSimulation/);assert.match(dialog,/controller\?\.abort/);assert.match(dialog,/watch\(signature, invalidate/);
  assert.match(dialog,/layer="layer"/);assert.match(dialog,/DialogFooter/);assert.match(dialog,/app-scroll-x/);
  assert.match(dialog,/formatPicoAmountString/);assert.doesNotMatch(dialog,/Number\(.*amount|parseFloat|calculateLineAmount/);
  assert.match(service,/\.\/http/);assert.match(service,/schedule_id: target\.scheduleId/);assert.match(service,/PricingPayloadV5/);assert.doesNotMatch(service,/fetch\(|wallet_debit|cost_accounting|fx_rate/);
});
