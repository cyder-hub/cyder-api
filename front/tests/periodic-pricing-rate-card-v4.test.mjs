import test from "node:test";
import assert from "node:assert/strict";
import {
  addPricingTier as addTier, buildPricingV5Structure, buildPricingV5Payload, createEmptyPricingV5Editor, hydratePricingV5Editor,
} from "../src/pages/rate-card/composables/pricingProfileV5Editor.ts";

const NOW = Date.UTC(2030, 0, 1);
const future = () => new Date(NOW + 120_000).toISOString();

test("simulation validates unsaved V5 structure independently from future publication time", () => {
  const editor = createEmptyPricingV5Editor("CONVERSATION");
  priceAll(editor);
  editor.effectiveFromUtc = new Date(NOW - 60_000).toISOString();
  const before = JSON.stringify(editor);
  assert.equal(buildPricingV5Structure(editor, "CONVERSATION").ok, true);
  assert.equal(buildPricingV5Payload(editor, "CONVERSATION", NOW).ok, false);
  assert.equal(JSON.stringify(editor), before);
  editor.effectiveFromUtc = "unfinished publication date";
  assert.equal(buildPricingV5Structure(editor, "CONVERSATION").ok, true);
  editor.mode = "SCHEDULED";
  assert.equal(buildPricingV5Structure(editor, "CONVERSATION").ok, false, "simulation still needs a saved schedule reference");
  editor.scheduleId = 51;
  assert.equal(buildPricingV5Structure(editor, "CONVERSATION").ok, true);
});
function priceAll(editor, primary = "0.000000000001", alternate = "0.000000000002") {
  for (const band of [editor.base, ...editor.tiers]) for (const item of band.items) {
    item.flatPrimaryAmount = primary;
    item.flatAlternateAmount = alternate;
  }
}
function version(result) {
  return { id: 10, effective_from: NOW, pricing_schema_version: 5, schedule_id: result.scheduleId, pricing: result.pricing, payload_hash: "x", cancelled_at: null, cancellation_reason: null, created_at: NOW };
}

test("new Rate Card writes V5 standard prices and has no legacy date controls in its state", () => {
  const editor = createEmptyPricingV5Editor("CONVERSATION");
  editor.effectiveFromUtc = future();
  priceAll(editor);
  assert.equal("windows" in editor, false);
  assert.equal("timezone" in editor, false);
  assert.equal("tierBasis" in editor, false);
  const result = buildPricingV5Payload(editor, "CONVERSATION", NOW);
  assert.equal(result.ok, true);
  assert.equal(result.pricing.scheduled, null);
  assert.equal(result.pricing.standard.base.items[0].unit_price.amount_picos, "1");
});

test("V5 scheduled reuse retains tiers, exact image specification prices and the external shared schedule", () => {
  const initial = createEmptyPricingV5Editor("IMAGE_GENERATION");
  initial.effectiveFromUtc=future();initial.mode="SCHEDULED";initial.scheduleId=501;
  addTier(initial);initial.tiers[0].threshold="100";priceAll(initial);
  for (const band of [initial.base,...initial.tiers]) {
    const image=band.items.find(item=>item.selectorId==="image_final");image.mode="SPEC_TABLE";
    Object.assign(image.specRows[0],{width:"1024",height:"1024",primaryAmount:"0.123456789012",alternateAmount:"0.023456789012"});
    image.specDefaultEnabled=true;image.specPrimaryDefaultAmount="0.345678901234";image.specAlternateDefaultAmount="0.045678901234";
  }
  const saved=buildPricingV5Payload(initial,"IMAGE_GENERATION",NOW);assert.equal(saved.ok,true);
  const editor=hydratePricingV5Editor(version(saved));editor.effectiveFromUtc=future();
  assert.equal(editor.scheduleId,501);assert.equal(editor.mode,"SCHEDULED");assert.equal("windows" in editor,false);assert.equal("timezone" in editor,false);
  const rebuilt=buildPricingV5Payload(editor,"IMAGE_GENERATION",NOW);assert.equal(rebuilt.ok,true);assert.deepEqual(rebuilt.pricing,saved.pricing);assert.equal(rebuilt.scheduleId,501);
  assert.equal("schedule_id" in rebuilt.pricing.scheduled,false);assert.equal(rebuilt.pricing.scheduled.default_profile.tier_mode,"INPUT_TOTAL_TOKENS");
  editor.scheduleId=null;assert.equal(buildPricingV5Payload(editor,"IMAGE_GENERATION",NOW).ok,false);
});

test("ordinary and scheduled V5 reuse preserve prices and reject retired configuration schemas", () => {
  const editor=createEmptyPricingV5Editor("COUNT_TOKENS");editor.effectiveFromUtc=future();priceAll(editor,"3","1");
  const saved=buildPricingV5Payload(editor,"COUNT_TOKENS",NOW);assert.equal(saved.ok,true);assert.equal(saved.pricing.standard.tier_mode,"NONE");assert.equal("tier_basis" in saved.pricing.standard,false);
  const standard=hydratePricingV5Editor(version(saved));standard.effectiveFromUtc=future();assert.deepEqual(buildPricingV5Payload(standard,"COUNT_TOKENS",NOW).pricing,saved.pricing);
  standard.mode="SCHEDULED";assert.equal(buildPricingV5Payload(standard,"COUNT_TOKENS",NOW).ok,false);
  standard.scheduleId=700;priceAll(standard,"3","1");const scheduled=buildPricingV5Payload(standard,"COUNT_TOKENS",NOW);assert.equal(scheduled.ok,true);
  const reused=hydratePricingV5Editor(version(scheduled));reused.effectiveFromUtc=future();assert.equal(reused.scheduleId,700);assert.deepEqual(buildPricingV5Payload(reused,"COUNT_TOKENS",NOW).pricing,scheduled.pricing);
  reused.mode="STANDARD";const ordinary=buildPricingV5Payload(reused,"COUNT_TOKENS",NOW);assert.equal(ordinary.ok,true);assert.equal(ordinary.scheduleId,null);assert.equal(ordinary.pricing.scheduled,null);assert.deepEqual(ordinary.pricing.standard,scheduled.pricing.scheduled.default_profile);
  for(const schema of [2,3,4])assert.throws(()=>hydratePricingV5Editor({...version(saved),pricing_schema_version:schema}),/requires Pricing V5/);
});

test("Current V5 simulation structure ignores publication time and keeps external calendar binding", () => {
  const editor=createEmptyPricingV5Editor("CONVERSATION");priceAll(editor);editor.effectiveFromUtc="unfinished publication date";
  const standard=buildPricingV5Structure(editor,"CONVERSATION");assert.equal(standard.ok,true);assert.equal(standard.pricing.standard.tier_mode,"NONE");assert.equal("tier_basis" in standard.pricing.standard,false);assert.equal(buildPricingV5Payload(editor,"CONVERSATION",NOW).ok,false);
  editor.mode="SCHEDULED";editor.scheduleId=51;
  const scheduled=buildPricingV5Structure(editor,"CONVERSATION");assert.equal(scheduled.ok,true);assert.equal("schedule_id" in scheduled.pricing.scheduled,false);assert.equal(editor.scheduleId,51);assert.equal(scheduled.pricing.standard,null);assert.equal(scheduled.pricing.scheduled.alternate_profile.tier_mode,"NONE");
  editor.scheduleId=null;assert.equal(buildPricingV5Structure(editor,"CONVERSATION").ok,false);
});


test("Current V5 rejects arbitrary output tier bases and unsupported pricing modes", () => {
  const editor = createEmptyPricingV5Editor("CONVERSATION"); priceAll(editor);
  editor.tierMode = "OUTPUT";
  assert.equal(buildPricingV5Structure(editor, "CONVERSATION").ok, false);
  editor.tierMode = "NONE"; editor.mode = "LEGACY";
  assert.equal(buildPricingV5Structure(editor, "CONVERSATION").ok, false);
});
