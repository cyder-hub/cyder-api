import test from "node:test";
import assert from "node:assert/strict";
import {
  addTier, buildPricingPayload, createEmptyPricingEditor,
} from "../src/pages/rate-card/composables/pricingProfileEditor.ts";
import {
  buildPricingV3Payload, buildPricingV3Structure, createEmptyPricingV3Editor, hydratePricingV3Editor,
} from "../src/pages/rate-card/composables/pricingProfileV3Editor.ts";

const NOW = Date.UTC(2030, 0, 1);
const future = () => new Date(NOW + 120_000).toISOString();

test("simulation validates unsaved V3 structure independently from future publication time", () => {
  const editor = createEmptyPricingV3Editor("CONVERSATION");
  priceAll(editor);
  editor.effectiveFromUtc = new Date(NOW - 60_000).toISOString();
  const before = JSON.stringify(editor);
  assert.equal(buildPricingV3Structure(editor, "CONVERSATION").ok, true);
  assert.equal(buildPricingV3Payload(editor, "CONVERSATION", NOW).ok, false);
  assert.equal(JSON.stringify(editor), before);
  editor.effectiveFromUtc = "unfinished publication date";
  assert.equal(buildPricingV3Structure(editor, "CONVERSATION").ok, true);
  editor.mode = "SCHEDULED";
  assert.equal(buildPricingV3Structure(editor, "CONVERSATION").ok, false, "simulation still needs a saved schedule reference");
  editor.scheduleId = 51;
  assert.equal(buildPricingV3Structure(editor, "CONVERSATION").ok, true);
});
function priceAll(editor, primary = "0.000000000001", alternate = "0.000000000002") {
  for (const band of [editor.base, ...editor.tiers]) for (const item of band.items) {
    item.flatPrimaryAmount = primary;
    item.flatAlternateAmount = alternate;
  }
}
function oldVersion(pricing, schema = 2) {
  return { id: 10, version_no: 1, effective_from: NOW, pricing_schema_version: schema, pricing, payload_hash: "x", cancelled_at: null, cancellation_reason: null, created_at: NOW };
}

test("new Rate Card writes V3 standard prices and has no legacy date controls in its state", () => {
  const editor = createEmptyPricingV3Editor("CONVERSATION");
  editor.effectiveFromUtc = future();
  priceAll(editor);
  assert.equal("windows" in editor, false);
  assert.equal("timezone" in editor, false);
  const result = buildPricingV3Payload(editor, "CONVERSATION", NOW);
  assert.equal(result.ok, true);
  assert.equal(result.pricing.scheduled, null);
  assert.equal(result.pricing.standard.base.items[0].unit_price.amount_picos, 1);
});

test("legacy scheduled reuse retains tiers and image specification prices but requires an explicit shared schedule", () => {
  const legacy = createEmptyPricingEditor("IMAGE_GENERATION");
  legacy.effectiveFromUtc = future();
  legacy.mode = "SCHEDULED";
  legacy.timezone = "Asia/Shanghai";
  legacy.windows.push({ selectorKind: "WEEKDAYS", weekdays: [], start: "09:00", end: "17:00" });
  addTier(legacy);
  legacy.tiers[0].threshold = "100";
  priceAll(legacy);
  for (const band of [legacy.base, ...legacy.tiers]) {
    const image = band.items.find((item) => item.selectorId === "image_final");
    image.mode = "SPEC_TABLE";
    Object.assign(image.specRows[0], { width: "1024", height: "1024", primaryAmount: "0.123456789012", alternateAmount: "0.023456789012" });
    image.specDefaultEnabled = true;
    image.specPrimaryDefaultAmount = "0.345678901234";
    image.specAlternateDefaultAmount = "0.045678901234";
  }
  const old = buildPricingPayload(legacy, "IMAGE_GENERATION", NOW);
  assert.equal(old.ok, true);
  const editor = hydratePricingV3Editor(oldVersion(old.pricing));
  assert.equal(editor.migratedFromLegacySchedule, true);
  assert.equal(editor.scheduleId, null);
  assert.equal(editor.mode, "SCHEDULED");
  assert.equal("windows" in editor, false);
  assert.equal(buildPricingV3Payload(editor, "IMAGE_GENERATION", NOW).ok, false);
  editor.scheduleId = 501;
  editor.effectiveFromUtc = future();
  const result = buildPricingV3Payload(editor, "IMAGE_GENERATION", NOW);
  assert.equal(result.ok, true);
  assert.deepEqual(result.pricing.scheduled.default_profile, old.pricing.scheduled.default_profile);
  assert.deepEqual(result.pricing.scheduled.alternate_profile, old.pricing.scheduled.alternate_profile);
  assert.deepEqual(result.pricing.scheduled.schedule_id, 501);
  assert.equal(old.pricing.scheduled.timezone, "Asia/Shanghai");
  assert.equal(old.pricing.scheduled.windows.length, 1);
});

test("ordinary V2 and V3 reuse preserve prices while selecting V3 write semantics", () => {
  const legacy = createEmptyPricingEditor("COUNT_TOKENS");
  legacy.effectiveFromUtc = future();
  priceAll(legacy, "3", "1");
  const old = buildPricingPayload(legacy, "COUNT_TOKENS", NOW);
  assert.equal(old.ok, true);
  const standard = hydratePricingV3Editor(oldVersion(old.pricing));
  assert.equal(standard.mode, "STANDARD");
  assert.equal(standard.migratedFromLegacySchedule, false);
  standard.effectiveFromUtc = future();
  const rebuilt = buildPricingV3Payload(standard, "COUNT_TOKENS", NOW);
  assert.equal(rebuilt.ok, true);
  assert.deepEqual(rebuilt.pricing.standard, old.pricing.standard);

  standard.mode = "SCHEDULED";
  assert.equal(buildPricingV3Payload(standard, "COUNT_TOKENS", NOW).ok, false, "a missing schedule must not silently downgrade to standard");
  priceAll(standard, "3", "1");
  standard.scheduleId = 700;
  const scheduled = buildPricingV3Payload(standard, "COUNT_TOKENS", NOW);
  assert.equal(scheduled.ok, true);
  const reused = hydratePricingV3Editor(oldVersion(scheduled.pricing, 3));
  assert.equal(reused.scheduleId, 700);
  assert.equal(reused.migratedFromLegacySchedule, false);
  reused.effectiveFromUtc = future();
  assert.deepEqual(buildPricingV3Payload(reused, "COUNT_TOKENS", NOW).pricing, scheduled.pricing);

  reused.mode = "STANDARD";
  const explicitStandard = buildPricingV3Payload(reused, "COUNT_TOKENS", NOW);
  assert.equal(explicitStandard.ok, true);
  assert.equal(explicitStandard.pricing.scheduled, null);
  assert.deepEqual(explicitStandard.pricing.standard, scheduled.pricing.scheduled.default_profile);
});
