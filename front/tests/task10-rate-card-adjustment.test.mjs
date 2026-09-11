import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildPricingPayload,
  createEmptyPricingEditor,
  splitCrossMidnightWindow,
} from "../src/pages/rate-card/composables/pricingProfileEditor.ts";
import {
  buildRateCardLifecycleCapabilities,
  buildPreviewUsage,
  createPreviewUsageInputs,
  rateCardPreviewPresets,
} from "../src/pages/rate-card/composables/rateCardEditState.ts";
import {
  formatFactorPpm,
  parseFactorPpm,
} from "../src/pages/rate-card/composables/rateCardNumbers.ts";

const read = (path) => readFile(new URL(path, import.meta.url), "utf8");
const NOW = Date.UTC(2030, 0, 1);

function version(overrides = {}) {
  return {
    id: 10,
    version_no: 1,
    phase: "CURRENT",
    effective_from: NOW,
    pricing_schema_version: 1,
    payload_hash: "00".repeat(32),
    cancelled_at: null,
    cancellation_reason: null,
    created_at: NOW,
    pricing: {
      standard: {
        base: { min_total_input_tokens: 0, items: [] },
        tiers: [],
      },
      scheduled: null,
    },
    ...overrides,
  };
}

function detail(overrides = {}) {
  return {
    id: 1,
    name_key: "shared",
    name: "Shared",
    description: null,
    model_kind: "CHAT",
    currency_code: "USD",
    state: "ACTIVE",
    revision: 3,
    created_at: 1,
    updated_at: 1,
    binding_count: 0,
    current_version: null,
    next_future_version: null,
    warnings: [],
    versions: [],
    bindings: [],
    ...overrides,
  };
}

test("standard pricing produces exactly one profile with exact integer amounts", () => {
  const editor = createEmptyPricingEditor("CHAT");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  editor.base.items[0].primaryAmount = "1.234567890123";
  const built = buildPricingPayload(editor, "CHAT", NOW);
  assert.equal(built.ok, true);
  assert.equal(built.pricing.scheduled, null);
  assert.equal(built.pricing.standard.base.items[0].amount_picos, 1_234_567_890_123);
});

test("blank prices are omitted while an explicit zero remains a priced Meter", () => {
  const editor = createEmptyPricingEditor("CHAT");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  assert.ok(editor.base.items.every((item) => item.primaryAmount === ""));
  editor.base.items[0].primaryAmount = "0";

  const built = buildPricingPayload(editor, "CHAT", NOW);
  assert.equal(built.ok, true);
  assert.deepEqual(
    built.pricing.standard.base.items.map((item) => [item.meter, item.amount_picos]),
    [["token.uncached_input", 0]],
  );
});

test("scheduled pricing constructs two same-shape profiles whose amounts may differ", () => {
  const editor = createEmptyPricingEditor("EMBEDDING");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  editor.mode = "SCHEDULED";
  editor.timezone = "Asia/Shanghai";
  editor.base.items[0].primaryAmount = "1";
  editor.base.items[0].alternateAmount = "0.5";
  editor.windows.push({ selectorKind: "WEEKDAYS", weekdays: [], start: "09:00", end: "17:00" });
  const built = buildPricingPayload(editor, "EMBEDDING", NOW);
  assert.equal(built.ok, true);
  const scheduled = built.pricing.scheduled;
  assert.equal(scheduled.default_profile.base.items[0].amount_picos, 1_000_000_000_000);
  assert.equal(scheduled.alternate_profile.base.items[0].amount_picos, 500_000_000_000);
  assert.deepEqual(
    scheduled.default_profile.base.items.map(({ amount_picos, ...shape }) => shape),
    scheduled.alternate_profile.base.items.map(({ amount_picos, ...shape }) => shape),
  );
});

test("cross-midnight schedules split into explicit half-open weekday rows and overlap is rejected", () => {
  const editor = createEmptyPricingEditor("CHAT");
  editor.effectiveFromUtc = new Date(NOW + 60_000).toISOString();
  editor.base.items[0].primaryAmount = "0";
  editor.mode = "SCHEDULED";
  editor.windows.push({ selectorKind: "WEEKDAYS", weekdays: [], start: "22:00", end: "02:00" });
  assert.equal(splitCrossMidnightWindow(editor, 0), true);
  assert.deepEqual(editor.windows.map((window) => [window.weekdays, window.start, window.end]), [
    [[1, 2, 3, 4, 5], "22:00", "24:00"],
    [[2, 3, 4, 5, 6], "00:00", "02:00"],
  ]);
  assert.equal(buildPricingPayload(editor, "CHAT", NOW).ok, true);
  editor.windows.push({ selectorKind: "EXPLICIT_DAYS", weekdays: [2], start: "01:00", end: "03:00" });
  assert.equal(buildPricingPayload(editor, "CHAT", NOW).ok, false);
});

test("invalid IANA timezone and past-effective creation fail before a request", () => {
  const editor = createEmptyPricingEditor("CHAT");
  editor.base.items[0].primaryAmount = "0";
  editor.mode = "SCHEDULED";
  editor.timezone = "Mars/Olympus";
  editor.windows.push({ selectorKind: "EVERY_DAY", weekdays: [], start: "01:00", end: "02:00" });
  editor.effectiveFromUtc = new Date(NOW - 1).toISOString();
  const built = buildPricingPayload(editor, "CHAT", NOW);
  assert.equal(built.ok, false);
  assert.deepEqual(new Set(built.issues.map((issue) => issue.code)), new Set(["invalid_time", "iana_timezone"]));
});

test("timeline capabilities allow one future slot, cancellation, slot reuse, and never-effective deletion", () => {
  const future = version({ id: 20, phase: "FUTURE", effective_from: NOW + 10_000 });
  const scheduled = buildRateCardLifecycleCapabilities(
    detail({ versions: [future], next_future_version: future }),
  );
  assert.equal(scheduled.canCreateVersion, false);
  assert.deepEqual(scheduled.cancellableVersionIds, [20]);
  assert.equal(scheduled.canDelete, false);

  const cancelled = version({ id: 20, phase: "CANCELLED", cancelled_at: NOW + 1, cancellation_reason: "rescheduled" });
  const reusable = buildRateCardLifecycleCapabilities(detail({ versions: [cancelled] }));
  assert.equal(reusable.canCreateVersion, true);
  assert.equal(reusable.canDelete, true);

  const archivedBound = buildRateCardLifecycleCapabilities(
    detail({ state: "ARCHIVED", binding_count: 1, versions: [version()] }),
  );
  assert.equal(archivedBound.canCreateVersion, false);
  assert.equal(archivedBound.canDelete, false);
});

test("preview keeps known zero distinct from unavailable and factors stay exact", () => {
  const inputs = createPreviewUsageInputs();
  inputs["token.uncached_input"].value = "0";
  inputs["token.output"].unavailable = true;
  assert.deepEqual(buildPreviewUsage(inputs, ["token.uncached_input", "token.output", "request.count"]), {
    ok: true,
    usage: { "token.uncached_input": 0, "token.output": null, "request.count": 1 },
  });
  assert.equal(parseFactorPpm("0.875"), 875_000);
  assert.equal(formatFactorPpm(875_000), "0.875");
  assert.throws(() => parseFactorPpm("10.000001"));
});

test("preview presets send only positive meters applicable to the selected model kind", () => {
  for (const preset of rateCardPreviewPresets("CHAT")) {
    assert.ok(Object.values(preset.usage).every((value) => value > 0));
  }
  for (const kind of ["EMBEDDING", "RERANK"]) {
    for (const preset of rateCardPreviewPresets(kind)) {
      assert.deepEqual(
        Object.keys(preset.usage).every((meter) =>
          ["token.uncached_input", "request.count"].includes(meter),
        ),
        true,
      );
    }
  }
});

test("frontend routes expose direct Version and in-context Model-only Adjustment operations", async () => {
  const [rateCards, rateCardTypes, adjustments, router, nav, modelPanel, editPage, modelEdit, adjustmentPage, adjustmentDrawer] = await Promise.all([
    read("../src/services/rateCards.ts"),
    read("../src/services/types/rateCards.ts"),
    read("../src/services/pricingAdjustments.ts"),
    read("../src/router/index.ts"),
    read("../src/router/nav-items.ts"),
    read("../src/pages/model-edit/components/ModelRateCardPanel.vue"),
    read("../src/pages/rate-card/RateCardEditPage.vue"),
    read("../src/pages/model-edit/ModelEditPage.vue"),
    read("../src/pages/pricing-adjustment/PricingAdjustmentPage.vue"),
    read("../src/pages/model-edit/components/ModelPricingAdjustmentDrawer.vue"),
  ]);
  assert.match(rateCards, /\/version`/);
  assert.match(rateCardTypes, /INLINE_PRICING/);
  assert.doesNotMatch(rateCards, /draft|publish|restore/i);
  assert.match(adjustments, /pricing-adjustment/);
  assert.match(adjustments, /\/stop/);
  assert.doesNotMatch(adjustments, /provider_id|scope|permanent/i);
  assert.match(router, /path: "pricing-adjustment"/);
  assert.doesNotMatch(nav, /navKey: "pricingAdjustment"/);
  assert.match(adjustmentPage, /PricingTabs model-value="adjustments"/);
  assert.match(modelEdit, /<ModelPricingAdjustmentDrawer/);
  assert.doesNotMatch(modelEdit, /name: "PricingAdjustment"/);
  assert.match(adjustmentDrawer, /model_id: props\.modelId/);
  assert.match(adjustmentDrawer, /direction="isDesktop \? 'right' : 'bottom'"/);
  assert.match(modelPanel, /current_rate_card_id/);
  assert.match(modelPanel, /missingMeteredBinding/);
  assert.match(modelPanel, /freePrebindingHint/);
  assert.doesNotMatch(editPage, /draft|publish/i);
});
