import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { modelRateCardDisplayState } from "../src/pages/model/composables/modelRateCardViewModel.ts";
import {
  buildQuickRateCardPayload,
  createCompatibleRateCardSearchController,
  createModelRateCardSearchState,
  createQuickRateCardForm,
  expectedModelRateCardBinding,
  preferredModelCopyVersionId,
} from "../src/pages/model-edit/composables/modelRateCardState.ts";

function version(id, phase = "CURRENT") {
  return {
    id,
    version_number: id,
    state: "PUBLISHED",
    phase,
    revision: 0,
    effective_from: 1,
  };
}

function binding(overrides = {}) {
  return {
    rate_card_id: 7,
    binding_revision: 3,
    name: "Shared USD",
    currency_code: "USD",
    state: "ACTIVE",
    current_version: version(1),
    next_future_version: null,
    warnings: [],
    ...overrides,
  };
}

function summary(id) {
  return {
    id,
    name: `Card ${id}`,
    description: null,
    model_kind: "CHAT",
    currency_code: "USD",
    state: "ACTIVE",
    revision: 0,
    created_at: 1,
    updated_at: 1,
    binding_count: 0,
    current_version: version(id),
    next_future_version: null,
    draft: null,
    warnings: [],
  };
}

function deferred() {
  let resolve;
  const promise = new Promise((resolvePromise) => {
    resolve = resolvePromise;
  });
  return { promise, resolve };
}

test("Model compact status distinguishes unbound, current, future-only, missing, and archived bindings", () => {
  assert.equal(modelRateCardDisplayState(null), "UNBOUND");
  assert.equal(modelRateCardDisplayState(binding()), "CURRENT");
  assert.equal(
    modelRateCardDisplayState(binding({ current_version: null, next_future_version: version(2, "FUTURE") })),
    "FUTURE_ONLY",
  );
  assert.equal(
    modelRateCardDisplayState(binding({ current_version: null })),
    "NO_EFFECTIVE_VERSION",
  );
  assert.equal(
    modelRateCardDisplayState(binding({ state: "ARCHIVED" })),
    "ARCHIVED_BOUND",
  );
});

test("binding expectations and copy source always reflect the visible Model summary", () => {
  assert.deepEqual(expectedModelRateCardBinding(null), { kind: "UNBOUND" });
  assert.deepEqual(expectedModelRateCardBinding(binding()), {
    kind: "BOUND",
    revision: 3,
  });
  assert.equal(preferredModelCopyVersionId(binding()), 1);
  assert.equal(
    preferredModelCopyVersionId(binding({ current_version: null, next_future_version: version(9, "FUTURE") })),
    9,
  );
  assert.equal(preferredModelCopyVersionId(binding({ current_version: null })), null);
});

test("CHAT quick create parses exact per-1M amounts and keeps cache prices optional", () => {
  const form = createQuickRateCardForm("gpt-shared");
  form.currency = "CNY";
  form.uncachedInput = "1.234567890123";
  form.output = "0";
  const built = buildQuickRateCardPayload(form, { kind: "BOUND", revision: 4 });
  assert.equal(built.ok, true);
  assert.deepEqual(built.payload, {
    expected_binding: { kind: "BOUND", revision: 4 },
    name: "gpt-shared pricing",
    description: null,
    currency_code: "CNY",
    uncached_input_amount_picos: 1_234_567_890_123,
    output_amount_picos: 0,
    cache_write_amount_picos: null,
    cache_read_amount_picos: null,
  });
  form.cacheWrite = "0.1";
  form.cacheRead = "0";
  const cached = buildQuickRateCardPayload(form, { kind: "UNBOUND" });
  assert.equal(cached.ok, true);
  assert.equal(cached.payload.cache_write_amount_picos, 100_000_000_000);
  assert.equal(cached.payload.cache_read_amount_picos, 0);
});

test("quick create rejects missing, fractional-overflow, exponent, and unsafe amounts before mutation", () => {
  const form = createQuickRateCardForm("chat");
  assert.deepEqual(buildQuickRateCardPayload(form, { kind: "UNBOUND" }), {
    ok: false,
    field: "uncachedInput",
    message: "Amount is required",
  });
  form.uncachedInput = "1e3";
  assert.equal(buildQuickRateCardPayload(form, { kind: "UNBOUND" }).field, "uncachedInput");
  form.uncachedInput = "1";
  form.output = "9007.199254740992";
  assert.equal(buildQuickRateCardPayload(form, { kind: "UNBOUND" }).field, "output");
});

test("compatible search always sends ModelKind plus ACTIVE and rejects stale pages", async () => {
  const first = deferred();
  const second = deferred();
  const calls = [];
  const state = createModelRateCardSearchState();
  const controller = createCompatibleRateCardSearchController(
    async (query, signal) => {
      calls.push({ query, signal });
      return calls.length === 1 ? first.promise : second.promise;
    },
    () => "EMBEDDING",
    state,
    5,
  );
  const stale = controller.run("old");
  const latest = controller.run(" new ");
  second.resolve({ page: 1, page_size: 20, total: 1, items: [summary(2)] });
  assert.deepEqual(await latest, [summary(2)]);
  first.resolve({ page: 1, page_size: 20, total: 1, items: [summary(1)] });
  assert.equal(await stale, null);
  assert.equal(calls[0].signal.aborted, true);
  assert.deepEqual(calls[1].query, {
    name: "new",
    model_kind: "EMBEDDING",
    state: "ACTIVE",
    page: 1,
    page_size: 20,
  });
  assert.equal(state.items[0].id, 2);
  controller.stop();
});

test("Model service and compact views expose only the four atomic operations and shared list selector", async () => {
  const [service, panel, editPage, editState, searchState, table, cards] = await Promise.all([
    readFile(new URL("../src/services/models.ts", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/model-edit/components/ModelRateCardPanel.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/model-edit/ModelEditPage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/model-edit/composables/useModelEdit.ts", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/model-edit/composables/modelRateCardState.ts", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/model/components/ModelTable.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/model/components/ModelCards.vue", import.meta.url), "utf8"),
  ]);
  assert.match(service, /rate-card-binding/);
  assert.match(service, /rate-card\/quick-create/);
  assert.match(service, /rate-card\/publish-and-bind/);
  assert.match(service, /request\.delete\([^;]*\{\s*data: payload/s);
  assert.match(panel, /getRateCardList/);
  assert.match(searchState, /model_kind: modelKind\(\)/);
  assert.match(searchState, /state: "ACTIVE"/);
  assert.match(panel, /allow_no_effective_version: allowNoEffectiveVersion/);
  assert.match(panel, /quickCreateModelRateCard/);
  assert.doesNotMatch(panel, /createRateCard\(/);
  assert.match(editPage, /@refresh="refreshRateCard"/);
  assert.match(editState, /rate_card: detail\.rate_card/);
  assert.doesNotMatch(editPage, /@refresh="fetchData"/);
  assert.match(table, /ModelRateCardStatus/);
  assert.match(cards, /ModelRateCardStatus/);
});

test("copy return context uses one atomic publish-and-bind command with all revisions", async () => {
  const [modelPanel, rateCardPage] = await Promise.all([
    readFile(new URL("../src/pages/model-edit/components/ModelRateCardPanel.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/RateCardEditPage.vue", import.meta.url), "utf8"),
  ]);
  assert.match(modelPanel, /bindModelId: String\(props\.modelId\)/);
  assert.match(modelPanel, /returnTo: `\/model\/edit\/\$\{props\.modelId\}`/);
  assert.match(rateCardPage, /publishModelRateCardDraftAndBind/);
  assert.match(rateCardPage, /expected_card_revision: current\.revision/);
  assert.match(rateCardPage, /expected_draft_revision: draft\.revision/);
  assert.match(rateCardPage, /expected_binding: expectedBinding/);
  assert.match(rateCardPage, /effectiveFromUtc\.trim\(\)/);
  assert.doesNotMatch(rateCardPage, /createRateCard\([^)]*publish/s);
});
