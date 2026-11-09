import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
const read = (path) => readFile(new URL(path, import.meta.url), "utf8");

test("shared price simulation exposes labelled presets, quantities, dimensions and mobile footer actions", async () => {
  const dialog=await read("../src/components/pricing/PriceSimulationDialog.vue");
  for(const id of ["simulation-preset","simulation-time","simulation-size"]) {
    assert.match(dialog,new RegExp(`for="${id}"`));
    assert.match(dialog,new RegExp(`id="${id}"`));
  }
  assert.match(dialog,/:for="`simulation-\$\{quantity\.id\}`"/);
  assert.match(dialog,/:for="`simulation-unknown-\$\{quantity\.id\}`"/);
  assert.match(dialog,/:for="`simulation-width-\$\{index\}`"/);
  assert.match(dialog,/:for="`simulation-height-\$\{index\}`"/);
  assert.match(dialog,/:aria-label="\$t\('priceSimulation.removeImage'\)"/);
  assert.match(dialog,/DialogHeader/);assert.match(dialog,/DialogDescription/);assert.match(dialog,/DialogFooter/);
  assert.match(dialog,/sm:max-w-3xl/);assert.match(dialog,/app-scroll-x/);
  assert.doesNotMatch(dialog,/<input\b|<select\b|<button\b|<table\b/);
});

test("Rate Card icon controls expose names and every top-level field is labelled", async () => {
  const [editor, specEditor, list, create, schedulePicker] = await Promise.all([
    read("../src/pages/rate-card/components/RateCardVersionEditor.vue"),
    read("../src/pages/rate-card/components/RateCardSpecPriceEditor.vue"),
    read("../src/pages/rate-card/RateCardPage.vue"),
    read("../src/pages/rate-card/RateCardNewPage.vue"),
    read("../src/pages/rate-card/components/RateCardSchedulePicker.vue"),
  ]);
  const iconButtons =
    `${editor}\n${specEditor}`.match(
      /<Button\b[^>]*size="icon-sm"[^>]*>/g,
    ) ?? [];
  assert.ok(iconButtons.length >= 3);
  for (const button of iconButtons) assert.match(button, /:aria-label=/);
  for (const id of [
    "rate-card-effective-from",
    "rate-card-pricing-mode",
    "rate-card-tier-basis",
  ]) {
    assert.match(editor, new RegExp(`for="${id}"`));
    assert.match(editor, new RegExp(`id="${id}"`));
  }
  for (const id of [
    "rate-card-search",
    "rate-card-scene-filter",
    "rate-card-currency",
  ]) {
    assert.match(list, new RegExp(`for="${id}"`));
    assert.match(list, new RegExp(`id="${id}"`));
  }
  for (const id of [
    "rate-card-name",
    "rate-card-scene",
    "rate-card-currency",
    "rate-card-description",
  ]) {
    assert.match(create, new RegExp(`for="${id}"`));
    assert.match(create, new RegExp(`id="${id}"`));
  }
  assert.match(editor, /RateCardSchedulePicker/);
  assert.doesNotMatch(editor, /splitCrossMidnightWindow|EXPLICIT_DAYS|editor\.windows/);
  assert.match(schedulePicker, /for="rate-card-schedule-search"/);
  assert.match(schedulePicker, /id="rate-card-schedule-search"/);
  assert.match(specEditor, /specRows\.splice/);
});

test("scene pricing, selectors, dimensions, phases, and adjustment phases are localized", async () => {
  const locales = await Promise.all(
    ["en", "zh"].map((locale) =>
      read(`../src/i18n/locales/${locale}/messages.json`).then(JSON.parse),
    ),
  );
  for (const locale of locales) {
    assert.deepEqual(Object.keys(locale.rateCardVersion.phase), [
      "FUTURE",
      "CURRENT",
      "HISTORICAL",
      "CANCELLED",
    ]);
    assert.deepEqual(Object.keys(locale.pricingAdjustmentPage.phases), [
      "SCHEDULED",
      "ACTIVE",
      "STOPPED",
      "EXPIRED",
    ]);
    assert.equal(Object.keys(locale.rateCard.selectors).length, 10);
    for (const key of [
      "scene",
      "currencyAlways",
      "flat",
      "specTable",
      "specDimensions",
      "unmatchedDefaultHint",
      "modelBillingTitle",
      "freeBindingHint",
    ])
      assert.ok(locale.rateCard[key]);
  }
});

test("Rate Card and per-scene Model billing remain reachable on narrow screens", async () => {
  const sources = await Promise.all([
    read("../src/pages/rate-card/RateCardEditPage.vue"),
    read("../src/pages/rate-card/components/RateCardVersionEditor.vue"),
    read("../src/pages/rate-card/components/RateCardSpecPriceEditor.vue"),
    read("../src/pages/rate-card/components/RateCardVersionPreview.vue"),
    read("../src/pages/rate-card/components/RateCardTimeline.vue"),
    read("../src/pages/model-edit/components/ModelRateCardPanel.vue"),
  ]);
  for (const source of sources) {
    assert.match(source, /flex-col|grid-cols-1/);
    assert.match(source, /sm:|md:/);
  }
  const editor = sources[1];
  const specEditor = sources[2];
  assert.match(editor, /data-rate-card-matrix/);
  assert.match(editor, /data-rate-card-mobile-matrix/);
  assert.match(editor, /hidden[^\"]*lg:block/);
  assert.match(editor, /lg:hidden/);
  assert.match(specEditor, /data-rate-card-spec-matrix/);
  assert.match(specEditor, /hidden[^\"]*md:block/);
  assert.match(specEditor, /md:hidden/);

  const matrix = await read(
    "../src/pages/rate-card/components/RateCardPriceMatrix.vue",
  );
  assert.match(matrix, /data-rate-card-price-matrix/);
  assert.match(matrix, /hidden[^\"]*md:block/);
  assert.match(matrix, /md:hidden/);
});

test("preview is read-only and persistence always rebuilds and validates the draft", async () => {
  const [edit, create, preview] = await Promise.all([
    read("../src/pages/rate-card/RateCardEditPage.vue"),
    read("../src/pages/rate-card/RateCardNewPage.vue"),
    read("../src/pages/rate-card/components/RateCardVersionPreview.vue"),
  ]);
  assert.match(edit, /buildPricingPayload/);
  assert.match(edit, /createRateCardVersion/);
  assert.match(create, /buildPricingPayload/);
  assert.match(create, /createRateCard/);
  assert.match(preview, /Read-only|previewExact/);
  assert.doesNotMatch(
    preview,
    /request\.|createRateCard|createRateCardVersion/,
  );
});

test("Rate Card pricing quantity is fixed text and previews render the read-only matrix", async () => {
  const [editor, specEditor, preview, matrix] = await Promise.all([
    read("../src/pages/rate-card/components/RateCardVersionEditor.vue"),
    read("../src/pages/rate-card/components/RateCardSpecPriceEditor.vue"),
    read("../src/pages/rate-card/components/RateCardVersionPreview.vue"),
    read("../src/pages/rate-card/components/RateCardPriceMatrix.vue"),
  ]);
  assert.match(editor, /quantityLabel\(baseItem\)/);
  assert.doesNotMatch(editor, /setSharedQuantity|editor\.quantity/);
  assert.match(
    editor,
    /v-if="selectorOption\(baseItem\.selectorId\)\?\.specTableAllowed"/,
  );
  assert.doesNotMatch(
    editor,
    /expandedAlternate|toggleAlternate|collapseAlternate|expandAlternate/,
  );
  assert.match(
    editor,
    /editor\.mode === 'SCHEDULED' && baseItem\.mode === 'FLAT'/,
  );
  assert.doesNotMatch(specEditor, /alternateExpanded/);
  assert.match(specEditor, /alternateVisible/);
  assert.match(preview, /RateCardPriceMatrix/);
  assert.match(matrix, /quantityText\(row\.id\)/);
  assert.match(matrix, /rateCardEditPage\.editor\.alternateAmount/);
});


test("Current preview shares prices and the separate calendar binding with save", async () => {
  const [create, edit, preview, current, common] = await Promise.all([
    readFile(new URL("../src/pages/rate-card/RateCardNewPage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/RateCardEditPage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/components/RateCardVersionPreview.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/composables/pricingEditor.ts", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/composables/pricingProfileEditor.ts", import.meta.url), "utf8"),
  ]);
  assert.match(create, /:schedule-id="previewPricing.scheduleId"/);
  assert.match(edit, /:schedule-id="editor\?\.mode === 'SCHEDULED' \? editor.scheduleId : null"/);
  assert.match(preview, /pricing\?: PricingPayload/);
  assert.doesNotMatch(create + edit + current + common, /buildPricingV3|migratedFromLegacySchedule|splitCrossMidnightWindow/);
  assert.doesNotMatch(create + edit + common, /function buildPricingPayload\b/);
  assert.match(current, /export function buildPricingPayload\(/);
});
