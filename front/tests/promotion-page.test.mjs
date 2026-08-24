import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildPromotionPayload,
  createPromotionFormDraft,
  formatUtcInput,
  formatUtcTimestamp,
  parseUtcInput,
  validatePromotionForm,
} from "../src/pages/promotion/composables/promotionForm.ts";
import {
  buildPromotionRouteQuery,
  createPromotionListController,
  createPromotionListState,
  parsePromotionRouteQuery,
} from "../src/pages/promotion/composables/promotionListState.ts";
import {
  createEffectivePromotionController,
  createEffectivePromotionState,
} from "../src/pages/promotion/composables/effectivePromotionState.ts";
import { normalizePromotionError } from "../src/pages/promotion/composables/promotionErrors.ts";

const FRONT_ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, FRONT_ROOT), "utf8");

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

function promotion(id, phase = "FUTURE") {
  return {
    id,
    name: `promotion-${id}`,
    description: null,
    target: { scope: "PROVIDER", provider_id: 7 },
    multiplier: "0.75",
    starts_at: 1_800_000_000_000,
    ends_at: 1_800_003_600_000,
    revision: 0,
    cancelled_at: null,
    terminated_at: null,
    created_at: 1,
    updated_at: 1,
    phase_evaluated_at: 1,
    phase,
    capabilities: {
      can_update: phase === "FUTURE",
      can_cancel: phase === "FUTURE",
      can_terminate: phase === "CURRENT",
    },
    target_summary: {
      scope: "PROVIDER",
      provider_id: 7,
      target_exists: true,
      provider_key: "provider-7",
      provider_name: "Provider 7",
    },
  };
}

test("Promotion form emits exact XOR targets, UTC milliseconds, and string multipliers", () => {
  const now = 1_700_000_000_000;
  const providerDraft = {
    ...createPromotionFormDraft(),
    name: " Summer ",
    description: "operator note",
    scope: "PROVIDER",
    target_id: "7",
    discount_percent: "25.125",
    starts_at_utc: "2027-01-02T03:04:05",
    ends_at_utc: "2027-01-02T04:04:05",
  };
  assert.deepEqual(buildPromotionPayload(providerDraft, "create", now), {
    name: "Summer",
    description: "operator note",
    target: { scope: "PROVIDER", provider_id: 7 },
    multiplier: "0.74875",
    starts_at: Date.UTC(2027, 0, 2, 3, 4, 5),
    ends_at: Date.UTC(2027, 0, 2, 4, 4, 5),
  });

  const modelDraft = {
    ...providerDraft,
    scope: "MODEL",
    target_id: "11",
    expected_revision: 4,
  };
  assert.deepEqual(buildPromotionPayload(modelDraft, "edit", now), {
    expected_revision: 4,
    name: "Summer",
    description: "operator note",
    multiplier: "0.74875",
    starts_at: Date.UTC(2027, 0, 2, 3, 4, 5),
    ends_at: Date.UTC(2027, 0, 2, 4, 4, 5),
  });
  assert.equal("target" in buildPromotionPayload(modelDraft, "edit", now), false);
  assert.equal("force" in buildPromotionPayload(modelDraft, "edit", now), false);
});

test("Promotion form validation matches name, target, time, and percentage boundaries", () => {
  const now = Date.UTC(2027, 0, 2, 3, 0, 0);
  const valid = {
    ...createPromotionFormDraft(),
    name: "折扣",
    scope: "MODEL",
    target_id: "9",
    discount_percent: "100.0000",
    starts_at_utc: "2027-01-02T03:00:00",
    ends_at_utc: "2027-01-02T03:00:01",
  };
  assert.deepEqual(validatePromotionForm(valid, "create", now), {});
  assert.deepEqual(
    validatePromotionForm(
      {
        ...valid,
        name: "x".repeat(121),
        description: "line\nbreak",
        target_id: "0",
        discount_percent: "10.00001",
        starts_at_utc: "2027-01-02T02:59:59",
        ends_at_utc: "2027-01-02T02:59:58",
      },
      "create",
      now,
    ),
    {
      name: "TOO_LONG",
      description: "CONTROL_CHARACTER",
      target_id: "INVALID_INTEGER",
      discount_percent: "INVALID_PERCENT",
      starts_at: "BACKDATED_START",
      ends_at: "END_NOT_AFTER_START",
    },
  );
});

test("UTC helpers reject normalized invalid dates and never reinterpret them as local input", () => {
  const timestamp = Date.UTC(2028, 1, 29, 23, 59, 58);
  assert.equal(parseUtcInput("2028-02-29T23:59:58"), timestamp);
  assert.equal(formatUtcInput(timestamp), "2028-02-29T23:59:58");
  assert.equal(formatUtcTimestamp(timestamp), "2028-02-29 23:59:58 UTC");
  assert.equal(parseUtcInput("2027-02-29T00:00:00"), null);
  assert.equal(parseUtcInput("2027-01-01 00:00:00Z"), null);
});

test("Promotion route filters round-trip and target_id is valid only with a scope", () => {
  const filters = parsePromotionRouteQuery({
    scope: "MODEL",
    target_id: "42",
    phase: "CURRENT",
    active_at: "1800000000000",
    page: "3",
    page_size: "100",
  });
  assert.deepEqual(filters, {
    scope: "MODEL",
    target_id: 42,
    phase: "CURRENT",
    active_at: 1_800_000_000_000,
    page: 3,
    page_size: 100,
  });
  assert.deepEqual(buildPromotionRouteQuery(filters), {
    scope: "MODEL",
    target_id: "42",
    phase: "CURRENT",
    active_at: "1800000000000",
    page: "3",
    page_size: "100",
  });
  assert.equal(parsePromotionRouteQuery({ target_id: "42" }).target_id, undefined);
  assert.equal(parsePromotionRouteQuery({ scope: "SOURCE" }).scope, undefined);
  assert.equal(parsePromotionRouteQuery({ page_size: "101" }).page_size, 20);
});

test("Promotion list state covers loading, empty, error, retry, and stale response suppression", async () => {
  const first = deferred();
  const second = deferred();
  let calls = 0;
  const state = createPromotionListState();
  const controller = createPromotionListController(
    {
      list: async () => (++calls === 1 ? first.promise : second.promise),
    },
    state,
  );

  const stale = controller.load({ phase: "FUTURE", page: 1, page_size: 20 });
  const latest = controller.load({ phase: "CURRENT", page: 1, page_size: 20 });
  assert.equal(state.loading, true);
  second.resolve({ page: 1, page_size: 20, total: 0, items: [] });
  assert.deepEqual(await latest, { page: 1, page_size: 20, total: 0, items: [] });
  first.resolve({ page: 1, page_size: 20, total: 1, items: [promotion(1)] });
  assert.equal(await stale, null);
  assert.deepEqual(state.items, []);
  assert.equal(state.loading, false);

  const retry = createPromotionListController(
    {
      list: async () => {
        throw new Error("list unavailable");
      },
    },
    state,
  );
  await retry.load({ page: 1, page_size: 20 });
  assert.equal(state.error, "list unavailable");
  assert.equal(state.loading, false);
});

test("effective preview keeps loading, success, error, and newest-only result explicit", async () => {
  const first = deferred();
  const second = deferred();
  let calls = 0;
  const state = createEffectivePromotionState();
  const controller = createEffectivePromotionController(
    async () => (++calls === 1 ? first.promise : second.promise),
    state,
  );
  const query = { provider_id: 1, model_id: 2, pricing_at: 3 };
  const stale = controller.load(query);
  const latest = controller.load({ ...query, pricing_at: 4 });
  assert.equal(state.loading, true);
  second.resolve({
    ...query,
    pricing_at: 4,
    provider_candidate: null,
    model_candidate: null,
    winner_scope: null,
    winner: null,
    override_reason: "NO_EFFECTIVE_PROMOTION",
  });
  await latest;
  first.resolve({ ...state.result, pricing_at: 3 });
  assert.equal(await stale, null);
  assert.equal(state.result.pricing_at, 4);

  const failedState = createEffectivePromotionState();
  const failed = createEffectivePromotionController(
    async () => {
      throw new Error("preview unavailable");
    },
    failedState,
  );
  await failed.load(query);
  assert.equal(failedState.result, null);
  assert.equal(failedState.error, "preview unavailable");
});

test("Promotion error contract separates revision and overlap conflicts", () => {
  assert.deepEqual(
    normalizePromotionError({ response: { status: 409, data: { code: 1512, msg: "stale" } } }),
    {
      status: 409,
      code: 1512,
      message: "stale",
      revisionConflict: true,
      timelineConflict: false,
    },
  );
  const overlap = normalizePromotionError({
    response: { status: 409, data: { code: 1513, msg: "overlap" } },
  });
  assert.equal(overlap.timelineConflict, true);
  assert.equal(overlap.revisionConflict, false);
});

test("Promotion page uses server capabilities, full confirmation context, and responsive actions", async () => {
  const [page, table, cards, form, preview, services, providerEdit, modelEdit] = await Promise.all([
    readSource("src/pages/promotion/PromotionPage.vue"),
    readSource("src/pages/promotion/components/PromotionTable.vue"),
    readSource("src/pages/promotion/components/PromotionCards.vue"),
    readSource("src/pages/promotion/components/PromotionFormDrawer.vue"),
    readSource("src/pages/promotion/components/EffectivePromotionPanel.vue"),
    readSource("src/services/promotions.ts"),
    readSource("src/pages/provider-edit/ProviderEditPage.vue"),
    readSource("src/pages/model-edit/ModelEditPage.vue"),
  ]);

  for (const capability of ["can_update", "can_cancel", "can_terminate"]) {
    assert.match(`${table}\n${cards}`, new RegExp(`capabilities\\.${capability}`));
  }
  assert.equal(table.includes('phase === "FUTURE"'), false);
  assert.equal(cards.includes('phase === "CURRENT"'), false);
  assert.match(page, /promotionTargetLabel\(promotion\)/);
  assert.match(page, /promotionIntervalLabel\(/);
  assert.match(page, /confirm\(\{/);
  assert.match(page, /getPromotion\(promotionId\)/);
  assert.match(page, /revisionReloaded/);
  assert.match(cards, /class="space-y-3 md:hidden"/);
  assert.match(table, /class="hidden[^"]*md:block"/);
  assert.match(form, /:direction="isDesktop \? 'right' : 'bottom'"/);
  assert.match(form, /Label for="promotion-name"/);
  assert.match(form, /id="promotion-name"/);
  assert.match(form, /aria-describedby/);
  assert.match(form, /autofocus/);
  assert.match(preview, /provider_candidate/);
  assert.match(preview, /model_candidate/);
  assert.match(preview, /state\.result\.winner/);
  assert.match(preview, /override_reason/);
  assert.match(providerEdit, /scope:\s*"PROVIDER"[\s\S]*target_id:/);
  assert.match(modelEdit, /scope:\s*"MODEL"[\s\S]*target_id:/);
  assert.match(`${providerEdit}\n${modelEdit}`, /name:\s*"Promotion"/);
  assert.equal(`${page}\n${services}`.includes("force"), false);
  assert.equal(services.includes("delete"), false);
  assert.equal(services.includes("bulk"), false);
});
