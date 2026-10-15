import { buildPricingPayload, createEmptyPricingEditor, hydratePricingEditor, splitCrossMidnightWindow } from "./fixtures/legacyPricingEditor.ts";
import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import {
  addSelector,
  addSpecRow,
  addTier,
  createPriceItem,
  selectorOptionsForScene,
  TOTAL_INPUT_TOKENS_TIER_BASIS,
} from "../src/pages/rate-card/composables/pricingProfileEditor.ts";
import {
  buildRateCardLifecycleCapabilities,
  rateCardVersionProjections,
} from "../src/pages/rate-card/composables/rateCardEditState.ts";
import {
  billingScenesForCapabilities,
  compatibleRateCards,
} from "../src/pages/model-edit/composables/modelRateCardState.ts";
import {
  formatFactorPpm,
  parseFactorPpm,
} from "../src/pages/rate-card/composables/rateCardNumbers.ts";

const NOW = Date.UTC(2030, 0, 1);
const read = (path) => readFile(new URL(path, import.meta.url), "utf8");
function priceAll(editor, primary = "0", alternate = "0") {
  for (const band of [editor.base, ...editor.tiers])
    for (const item of band.items) {
      item.flatPrimaryAmount = primary;
      item.flatAlternateAmount = alternate;
    }
}
function version(overrides = {}) {
  const editor = createEmptyPricingEditor("CONVERSATION");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  priceAll(editor);
  const built = buildPricingPayload(editor, "CONVERSATION", NOW);
  return {
    id: 10,
    version_no: 1,
    effective_from: NOW,
    pricing_schema_version: 2,
    pricing: built.pricing,
    payload_hash: "00".repeat(32),
    cancelled_at: null,
    cancellation_reason: null,
    created_at: NOW,
    ...overrides,
  };
}
function detail(overrides = {}) {
  return {
    id: 1,
    name: "Shared",
    description: null,
    scene: "CONVERSATION",
    currency_code: "USD",
    revision: 3,
    archived_at: null,
    versions: [],
    ...overrides,
  };
}

test("Pricing V2 keeps explicit zero distinct from empty and emits typed selectors", () => {
  const editor = createEmptyPricingEditor("CONVERSATION");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  assert.equal(buildPricingPayload(editor, "CONVERSATION", NOW).ok, false);
  priceAll(editor);
  editor.base.items[0].flatPrimaryAmount = "1.234567890123";
  const built = buildPricingPayload(editor, "CONVERSATION", NOW);
  assert.equal(built.ok, true);
  assert.equal(
    built.pricing.standard.base.items[0].unit_price.amount_picos,
    1_234_567_890_123,
  );
  assert.equal(built.pricing.standard.base.items[1].unit_price.amount_picos, 0);
  assert.deepEqual(built.pricing.standard.base.items[0].selector, {
    kind: "REQUEST_COUNT",
  });
});

test("SPEC_TABLE validates dimensions, complete rows, duplicates, and explicit default semantics", () => {
  const editor = createEmptyPricingEditor("IMAGE_GENERATION");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  priceAll(editor);
  const image = editor.base.items.find(
    (item) => item.selectorId === "image_final",
  );
  image.mode = "SPEC_TABLE";
  image.specDimensions = {
    pixel_size: true,
    resolution_tier: true,
    quality: true,
  };
  Object.assign(image.specRows[0], {
    width: "1024",
    height: "1024",
    resolutionNamespace: "openai",
    resolutionValue: "square",
    qualityNamespace: "openai",
    qualityValue: "hd",
    primaryAmount: "0",
    alternateAmount: "0",
  });
  let built = buildPricingPayload(editor, "IMAGE_GENERATION", NOW);
  assert.equal(built.ok, true);
  const table = built.pricing.standard.base.items.find(
    (item) => item.selector.kind === "USAGE",
  ).unit_price;
  assert.equal(table.mode, "SPEC_TABLE");
  assert.equal(
    table.unmatched_spec_default_price,
    null,
    "disabled default must remain absent",
  );
  image.specDefaultEnabled = true;
  image.specPrimaryDefaultAmount = "0";
  built = buildPricingPayload(editor, "IMAGE_GENERATION", NOW);
  assert.equal(built.ok, true);
  assert.equal(
    built.pricing.standard.base.items[1].unit_price
      .unmatched_spec_default_price,
    0,
  );
  addSpecRow(image);
  Object.assign(image.specRows[1], image.specRows[0]);
  built = buildPricingPayload(editor, "IMAGE_GENERATION", NOW);
  assert.equal(built.ok, false);
  assert.ok(built.issues.some((issue) => issue.code === "duplicate_spec"));
  image.specRows.pop();
  image.specDimensions = {
    pixel_size: false,
    resolution_tier: false,
    quality: false,
  };
  built = buildPricingPayload(editor, "IMAGE_GENERATION", NOW);
  assert.ok(built.issues.some((issue) => issue.code === "missing_dimensions"));
});

test("FLAT and SPEC_TABLE switches retain both drafts without auto-filling", () => {
  const editor = createEmptyPricingEditor("IMAGE_GENERATION");
  const image = editor.base.items.find(
    (item) => item.selectorId === "image_final",
  );
  image.flatPrimaryAmount = "2";
  Object.assign(image.specRows[0], {
    width: "512",
    height: "512",
    primaryAmount: "3",
  });
  image.mode = "SPEC_TABLE";
  image.mode = "FLAT";
  image.mode = "SPEC_TABLE";
  assert.equal(image.flatPrimaryAmount, "2");
  assert.deepEqual(
    [
      image.specRows[0].width,
      image.specRows[0].height,
      image.specRows[0].primaryAmount,
    ],
    ["512", "512", "3"],
  );
});

test("overlapping token partitions and illegal tier state are rejected", () => {
  const editor = createEmptyPricingEditor("EMBEDDING");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  priceAll(editor);
  assert.equal(addSelector(editor, "token_input_aggregate"), false);
  editor.base.items.push(createPriceItem("token_input_aggregate"));
  priceAll(editor);
  let built = buildPricingPayload(editor, "EMBEDDING", NOW);
  assert.equal(built.ok, false);
  assert.ok(
    built.issues.some((issue) => issue.code === "overlapping_selector"),
  );
  editor.base.items = editor.base.items.filter(
    (item) => item.selectorId !== "token_input_aggregate",
  );
  addTier(editor);
  priceAll(editor);
  editor.tiers[0].threshold = "100";
  editor.tierBasis = null;
  built = buildPricingPayload(editor, "EMBEDDING", NOW);
  assert.ok(built.issues.some((issue) => issue.code === "invalid_tier_basis"));
});

test("new tiers use all input tokens independently from chargeable price rows", () => {
  const editor = createEmptyPricingEditor("CONVERSATION");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  assert.equal(
    selectorOptionsForScene("CONVERSATION").some(
      (option) => option.id === "token_input_aggregate",
    ),
    false,
  );
  assert.equal(
    selectorOptionsForScene("CONVERSATION").some(
      (option) => option.id === "image_final",
    ),
    true,
  );
  addTier(editor);
  priceAll(editor);
  editor.tiers[0].threshold = "100000";
  assert.deepEqual(editor.tierBasis, TOTAL_INPUT_TOKENS_TIER_BASIS);
  const built = buildPricingPayload(editor, "CONVERSATION", NOW);
  assert.equal(built.ok, true);
  assert.deepEqual(
    built.pricing.standard.tier_basis,
    TOTAL_INPUT_TOKENS_TIER_BASIS,
  );
  assert.deepEqual(
    built.pricing.standard.base.items
      .filter((item) => item.selector.kind === "USAGE")
      .map((item) => item.selector.key.cache),
    ["UNCACHED", "READ", "WRITE", "NOT_APPLICABLE"],
  );
});

test("scheduled profiles preserve shape, require explicit alternate amounts, and reject overlaps", () => {
  const editor = createEmptyPricingEditor("COUNT_TOKENS");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  editor.mode = "SCHEDULED";
  editor.timezone = "Asia/Shanghai";
  priceAll(editor, "1", "0.5");
  editor.windows.push({
    selectorKind: "WEEKDAYS",
    weekdays: [],
    start: "22:00",
    end: "02:00",
  });
  assert.equal(splitCrossMidnightWindow(editor, 0), true);
  let built = buildPricingPayload(editor, "COUNT_TOKENS", NOW);
  assert.equal(built.ok, true);
  assert.equal(
    built.pricing.scheduled.alternate_profile.base.items[0].unit_price
      .amount_picos,
    500_000_000_000,
  );
  editor.windows.push({
    selectorKind: "EXPLICIT_DAYS",
    weekdays: [2],
    start: "01:00",
    end: "03:00",
  });
  built = buildPricingPayload(editor, "COUNT_TOKENS", NOW);
  assert.equal(built.ok, false);
  assert.ok(built.issues.some((issue) => issue.code === "invalid_window"));
});

test("hydration round-trips an immutable pricing payload without changing price shape", () => {
  const original = version({ effective_from: NOW + 60_000 });
  const hydrated = hydratePricingEditor(original);
  hydrated.effectiveFromUtc = new Date(NOW + 120_000).toISOString();
  const rebuilt = buildPricingPayload(hydrated, "CONVERSATION", NOW);
  assert.equal(rebuilt.ok, true);
  assert.deepEqual(rebuilt.pricing, original.pricing);
});

test("conversation final-image pricing remains editable after API hydration", () => {
  const editor = createEmptyPricingEditor("CONVERSATION");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  editor.base.items.push(createPriceItem("image_final"));
  priceAll(editor);
  const built = buildPricingPayload(editor, "CONVERSATION", NOW);
  assert.equal(built.ok, true);

  const hydrated = hydratePricingEditor(
    version({ effective_from: NOW + 60_000, pricing: built.pricing }),
  );
  hydrated.effectiveFromUtc = new Date(NOW + 120_000).toISOString();
  const rebuilt = buildPricingPayload(hydrated, "CONVERSATION", NOW);
  assert.equal(rebuilt.ok, true);
  assert.deepEqual(rebuilt.pricing, built.pricing);
});

test("hydration preserves an existing custom token tier basis", () => {
  const editor = createEmptyPricingEditor("CONVERSATION");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  addTier(editor);
  editor.tiers[0].threshold = "100";
  editor.tierBasis = {
    measure: "TOKEN",
    direction: "OUTPUT",
    modality: "TEXT",
    cache: "NOT_APPLICABLE",
    purpose: "STANDARD",
    scope: "COMPONENT",
  };
  priceAll(editor);
  const built = buildPricingPayload(editor, "CONVERSATION", NOW);
  assert.equal(built.ok, true);
  const original = version({
    effective_from: NOW + 60_000,
    pricing: built.pricing,
  });
  const hydrated = hydratePricingEditor(original);
  hydrated.effectiveFromUtc = new Date(NOW + 120_000).toISOString();
  const rebuilt = buildPricingPayload(hydrated, "CONVERSATION", NOW);
  assert.equal(rebuilt.ok, true);
  assert.deepEqual(rebuilt.pricing, built.pricing);
});

test("timeline derives current, future, historical, and cancelled phases and enforces one future slot", () => {
  const versions = [
    version({ id: 1, version_no: 1, effective_from: NOW - 20_000 }),
    version({ id: 2, version_no: 2, effective_from: NOW - 10_000 }),
    version({ id: 3, version_no: 3, effective_from: NOW + 10_000 }),
    version({
      id: 4,
      version_no: 4,
      effective_from: NOW + 20_000,
      cancelled_at: NOW,
      cancellation_reason: "replaced",
    }),
  ];
  const card = detail({ versions });
  assert.deepEqual(
    rateCardVersionProjections(card, NOW).map((entry) => [
      entry.version.id,
      entry.phase,
    ]),
    [
      [4, "CANCELLED"],
      [3, "FUTURE"],
      [2, "CURRENT"],
      [1, "HISTORICAL"],
    ],
  );
  const capabilities = buildRateCardLifecycleCapabilities(card, NOW);
  assert.equal(capabilities.canCreateVersion, false);
  assert.deepEqual(capabilities.cancellableVersionIds, [3]);
  assert.deepEqual(buildRateCardLifecycleCapabilities(detail({ versions, archived_at: NOW }), NOW).cancellableVersionIds, [3]);
  assert.equal(
    buildRateCardLifecycleCapabilities(detail({ versions: [versions[3]] }), NOW)
      .canCreateVersion,
    true,
  );
  assert.equal(
    buildRateCardLifecycleCapabilities(detail({ archived_at: NOW }), NOW)
      .canCreateVersion,
    false,
  );
});

test("billing scenes are capability-owned and Rate Card search is scene exact", () => {
  assert.deepEqual(
    billingScenesForCapabilities([
      "CONVERSATION_IMAGE_OUTPUT",
      "CONVERSATION",
      "HOSTED_IMAGE_TOOL",
      "IMAGE_GENERATION",
    ]),
    ["CONVERSATION", "HOSTED_IMAGE_TOOL", "IMAGE_GENERATION"],
  );
  const cards = [
    detail({ id: 1, name: "Image primary", scene: "IMAGE_GENERATION" }),
    detail({ id: 2, name: "Tool image", scene: "HOSTED_IMAGE_TOOL" }),
    detail({
      id: 3,
      name: "Archived image",
      scene: "IMAGE_GENERATION",
      archived_at: NOW,
    }),
  ];
  assert.deepEqual(
    compatibleRateCards(cards, "IMAGE_GENERATION", "image").map(
      (card) => card.id,
    ),
    [1],
  );
});

test("Pricing Adjustment factors remain exact and current phases match the backend", async () => {
  assert.equal(parseFactorPpm("0.875"), 875_000);
  assert.equal(formatFactorPpm(875_000), "0.875");
  assert.throws(() => parseFactorPpm("10.000001"));
  const types = await read("../src/services/types/pricingAdjustments.ts");
  assert.match(types, /"SCHEDULED" \| "ACTIVE" \| "STOPPED" \| "EXPIRED"/);
  assert.doesNotMatch(types, /model_public_name|can_stop|can_delete/);
});

test("frontend sends only current Rate Card and scene binding contracts", async () => {
  const [service, types, modelService, modelPanel, modelSheet, edit, create, drawer] =
    await Promise.all([
      read("../src/services/rateCards.ts"),
      read("../src/services/types/rateCards.ts"),
      read("../src/services/models.ts"),
      read("../src/pages/model-edit/components/ModelRateCardPanel.vue"),
      read("../src/pages/model-edit/components/ModelEditSheet.vue"),
      read("../src/pages/rate-card/RateCardEditPage.vue"),
      read("../src/pages/rate-card/RateCardNewPage.vue"),
      read(
        "../src/pages/model-edit/components/ModelPricingAdjustmentDrawer.vue",
      ),
    ]);
  assert.match(service, /post\(RATE_CARD_BASE, payload\)/);
  assert.match(service, /\/version/);
  assert.doesNotMatch(
    service,
    /with-version|preview|archive|deleteRateCard|updateRateCard/,
  );
  assert.match(types, /PricingPayload/);
  assert.match(types, /SPEC_TABLE/);
  assert.doesNotMatch(types, /rate_card_version_id/);
  assert.doesNotMatch(types, /model_kind|name_key|binding_count/);
  assert.match(modelService, /billing-profile\/\$\{scene\}/);
  assert.doesNotMatch(modelPanel, /rate_card_version_id|versionId|selectVersion/);
  assert.match(modelPanel, /effectiveVersionAutomatic/);
  assert.match(modelPanel, /requiresWallet\(draft.accountingMode\)/);
  assert.match(modelPanel, /withWallet\(draft.accountingMode, enabled\)/);
  assert.match(modelPanel, /withCost\(draft.accountingMode, enabled\)/);
  assert.match(modelPanel, /<Switch/);
  assert.match(modelSheet, /ModelRateCardPanel/);
  assert.match(modelSheet, /@refresh="refreshRateCard"/);
  assert.match(edit, /createRateCardVersion/);
  assert.match(edit, /onBeforeRouteLeave/);
  assert.match(create, /createRateCard/);
  assert.match(drawer, /model_id: props\.modelId/);
  assert.match(drawer, /direction="isDesktop \? 'right' : 'bottom'"/);
});
