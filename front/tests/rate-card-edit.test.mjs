import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  addMeterToBand,
  applicableRateCardMeters,
  buildRateCardDraftConfig,
  cloneNextTier,
  createEmptyBand,
  createEmptyEditableDraft,
  moveTier,
  splitCrossMidnightWindow,
} from "../src/pages/rate-card/composables/rateCardDraftEditor.ts";
import {
  buildPreviewUsage,
  buildRateCardLifecycleCapabilities,
  createPreviewUsageInputs,
  defaultPreviewSource,
} from "../src/pages/rate-card/composables/rateCardEditState.ts";

function price(meter, amount = "0", quantity = "1000000") {
  return {
    meter,
    amount,
    pricingQuantity: quantity,
    chargeTrigger: meter === "request.count" ? "UPSTREAM_SUCCESS" : null,
  };
}

function version(overrides = {}) {
  return {
    id: 10,
    version_number: 1,
    state: "PUBLISHED",
    phase: "CURRENT",
    revision: 2,
    effective_from: 1,
    config: { effective_from: 1, base: null, tiers: [], tou_windows: [] },
    ...overrides,
  };
}

function detail(overrides = {}) {
  return {
    id: 1,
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
    draft: null,
    warnings: [],
    versions: [],
    bindings: [],
    ...overrides,
  };
}

test("Draft supports an empty save but requires a configured Base to preview or publish", () => {
  const draft = createEmptyEditableDraft(10, 1, 0);
  assert.deepEqual(buildRateCardDraftConfig(draft, "CHAT"), {
    ok: true,
    config: { effective_from: null, base: null, tiers: [], tou_windows: [] },
  });
  assert.equal(buildRateCardDraftConfig(draft, "CHAT", true).ok, false);

  draft.base = createEmptyBand();
  assert.equal(addMeterToBand(draft.base, "token.uncached_input"), true);
  assert.equal(addMeterToBand(draft.base, "token.uncached_input"), false);
  draft.base.items[0].amount = "0";
  const configured = buildRateCardDraftConfig(draft, "CHAT", true);
  assert.equal(configured.ok, true);
  assert.equal(configured.config.base.items[0].amount_picos, 0);
});

test("Meter applicability and request trigger constraints match ModelKind", () => {
  assert.deepEqual(applicableRateCardMeters("EMBEDDING"), [
    "token.uncached_input",
    "request.count",
    "image.input_count",
  ]);
  assert.equal(applicableRateCardMeters("CHAT").length, 7);
  const draft = createEmptyEditableDraft(10, 1, 0);
  draft.base = {
    threshold: "0",
    items: [price("token.output", "1"), { ...price("request.count", "1"), chargeTrigger: null }],
  };
  const built = buildRateCardDraftConfig(draft, "RERANK", true);
  assert.equal(built.ok, false);
  assert.deepEqual(
    built.issues.map((issue) => issue.code),
    ["meter_not_applicable", "missing_trigger"],
  );
});

test("Tier clone preserves full parity while order and thresholds remain explicit", () => {
  const draft = createEmptyEditableDraft(10, 1, 0);
  draft.base = {
    threshold: "0",
    items: [price("token.uncached_input", "1"), price("request.count", "0.01", "1")],
  };
  assert.equal(cloneNextTier(draft), true);
  draft.tiers[0].threshold = "1000";
  draft.tiers[0].items[0].amount = "0.8";
  assert.notEqual(draft.tiers[0].items[0].amount, draft.base.items[0].amount);
  assert.equal(cloneNextTier(draft), true);
  draft.tiers[1].threshold = "500";
  assert.equal(moveTier(draft, 1, -1), true);
  assert.deepEqual(draft.tiers.map((tier) => tier.threshold), ["500", "1000"]);
  assert.equal(buildRateCardDraftConfig(draft, "CHAT", true).ok, true);

  draft.tiers[0].items.pop();
  const parity = buildRateCardDraftConfig(draft, "CHAT", true);
  assert.equal(parity.ok, false);
  assert.ok(parity.issues.some((issue) => issue.code === "tier_parity"));
});

test("Tier parity can be restored after Base meters and request triggers change", () => {
  const draft = createEmptyEditableDraft(10, 1, 0);
  draft.base = {
    threshold: "0",
    items: [price("token.uncached_input", "1"), price("request.count", "0.01", "1")],
  };
  assert.equal(cloneNextTier(draft), true);
  draft.tiers[0].threshold = "1000";

  assert.equal(addMeterToBand(draft.base, "token.output"), true);
  assert.equal(buildRateCardDraftConfig(draft, "CHAT", true).ok, false);
  assert.equal(addMeterToBand(draft.tiers[0], "token.output"), true);
  assert.equal(buildRateCardDraftConfig(draft, "CHAT", true).ok, true);

  draft.base.items.find((item) => item.meter === "request.count").chargeTrigger =
    "UPSTREAM_DISPATCHED";
  assert.equal(buildRateCardDraftConfig(draft, "CHAT", true).ok, false);
  draft.tiers[0].items.find((item) => item.meter === "request.count").chargeTrigger =
    "UPSTREAM_DISPATCHED";
  assert.equal(buildRateCardDraftConfig(draft, "CHAT", true).ok, true);
});

test("TOU cross-midnight split is explicit and overlap/caps are rejected", () => {
  const draft = createEmptyEditableDraft(10, 1, 0);
  draft.base = { threshold: "0", items: [price("request.count", "0")] };
  draft.touWindows.push({ weekday: 7, start: "22:00", end: "02:00", multiplier: "1.5" });
  assert.equal(splitCrossMidnightWindow(draft, 0), true);
  assert.deepEqual(draft.touWindows, [
    { weekday: 7, start: "22:00", end: "24:00", multiplier: "1.5" },
    { weekday: 1, start: "00:00", end: "02:00", multiplier: "1.5" },
  ]);
  assert.equal(buildRateCardDraftConfig(draft, "CHAT", true).ok, true);

  draft.touWindows.push({ weekday: 1, start: "01:00", end: "03:00", multiplier: "1" });
  const overlap = buildRateCardDraftConfig(draft, "CHAT", true);
  assert.equal(overlap.ok, false);
  assert.ok(overlap.issues.some((issue) => issue.code === "tou_overlap"));

  draft.touWindows = Array.from({ length: 65 }, (_, index) => ({
    weekday: (index % 7) + 1,
    start: "00:00",
    end: "00:01",
    multiplier: "1",
  }));
  assert.ok(buildRateCardDraftConfig(draft, "CHAT").issues.some((issue) => issue.code === "too_many_windows"));
  draft.tiers = Array.from({ length: 33 }, (_, index) => ({
    threshold: String(index + 1),
    items: [price("request.count", "0")],
  }));
  assert.ok(buildRateCardDraftConfig(draft, "CHAT").issues.some((issue) => issue.code === "too_many_tiers"));
});

test("Preview input preserves known zero, unavailable, and unsafe-input errors", () => {
  const inputs = createPreviewUsageInputs();
  inputs["token.uncached_input"].value = "0";
  inputs["request.count"].unavailable = true;
  assert.deepEqual(
    buildPreviewUsage(inputs, ["token.uncached_input", "request.count"]),
    {
      ok: true,
      usage: { "token.uncached_input": 0, "request.count": null },
    },
  );
  inputs["token.uncached_input"].value = "9007199254740992";
  const invalid = buildPreviewUsage(inputs, ["token.uncached_input"]);
  assert.equal(invalid.ok, false);
  assert.match(invalid.message, /safe integer/i);
});

test("Preview source falls back to a persisted version when Draft disappears", () => {
  const persisted = [version({ id: 31 }), version({ id: 32 })];
  assert.equal(defaultPreviewSource(true, persisted), "DRAFT");
  assert.equal(defaultPreviewSource(false, persisted), "31");
  assert.equal(defaultPreviewSource(false, []), "");
});

test("Lifecycle actions expose only transitions allowed by Draft, history, future, bindings, and archive state", () => {
  const empty = buildRateCardLifecycleCapabilities(detail());
  assert.equal(empty.canDelete, true);
  assert.equal(empty.canArchive, true);
  assert.equal(empty.canCreateDraft, false);

  const draft = version({ id: 11, state: "DRAFT", phase: "DRAFT", effective_from: null });
  const withDraft = buildRateCardLifecycleCapabilities(detail({ versions: [draft] }));
  assert.equal(withDraft.canArchive, false);
  assert.equal(withDraft.canDelete, false);

  const historical = version({ id: 12, phase: "HISTORICAL" });
  const future = version({ id: 13, phase: "FUTURE" });
  const published = buildRateCardLifecycleCapabilities(detail({ versions: [historical, future] }));
  assert.equal(published.canCreateDraft, true);
  assert.equal(published.canDelete, false);
  assert.deepEqual(published.cancellableVersionIds, [13]);
  assert.deepEqual(published.draftSourceVersions.map((item) => item.id), [12, 13]);

  const archived = buildRateCardLifecycleCapabilities(detail({ state: "ARCHIVED", versions: [historical] }));
  assert.equal(archived.canRestore, true);
  assert.equal(archived.canCreateDraft, false);
});

test("full-page editor keeps server-authoritative preview, revisions, conflict recovery, and responsive controls", async () => {
  const [page, editor, preview, timeline] = await Promise.all([
    readFile(new URL("../src/pages/rate-card/RateCardEditPage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/components/RateCardDraftEditor.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/components/RateCardPreviewPanel.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/components/RateCardTimeline.vue", import.meta.url), "utf8"),
  ]);
  for (const operation of [
    "updateRateCard",
    "archiveRateCard",
    "restoreRateCard",
    "deleteRateCard",
    "createRateCardDraft",
    "discardRateCardDraft",
    "publishRateCardDraft",
    "cancelRateCardVersion",
    "copyRateCard",
  ]) {
    assert.match(page, new RegExp(operation));
  }
  assert.match(page, /expected_card_revision/);
  assert.match(page, /expected_draft_revision/);
  assert.match(page, /source: "INLINE_DRAFT"/);
  assert.match(page, /source: "PERSISTED_VERSION"/);
  assert.match(page, /store\.runPreview\(request\)/);
  assert.match(page, /onBeforeRouteLeave/);
  assert.match(page, /copyText\(JSON\.stringify\(editor\.value/);
  assert.doesNotMatch(page, /total_amount_picos\s*[+*]/);
  assert.doesNotMatch(preview, /\.reduce\(/);
  assert.match(editor, /sm:grid-cols/);
  assert.match(preview, /grid-cols-1.*sm:grid-cols/s);
  assert.match(timeline, /sm:flex-row/);
  assert.match(editor, /splitCrossMidnightWindow/);
  assert.match(editor, /addMeter\(tier, \$event\)/);
  assert.match(editor, /v-model="item\.chargeTrigger"/);
  assert.match(page, /preserveDraftDirty: !options\.rehydrateDraft/);
  assert.doesNotMatch(page, /watch\(\s*detail,/);
});
