import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildRateCardRouteQuery,
  buildRateCardStatusTokens,
  createDebouncedRateCardSearch,
  parseRateCardRouteQuery,
} from "../src/pages/rate-card/composables/rateCardListState.ts";
import {
  createRateCardCreateController,
  createRateCardCreateState,
  validateRateCardIdentity,
} from "../src/pages/rate-card/composables/rateCardCreateState.ts";

function summary(overrides = {}) {
  return {
    id: 1,
    name: "Shared",
    description: null,
    model_kind: "CHAT",
    currency_code: "XAU",
    state: "ACTIVE",
    revision: 1,
    created_at: 1,
    updated_at: 2,
    binding_count: 2,
    current_version: null,
    next_future_version: null,
    warnings: [],
    ...overrides,
  };
}

test("Rate Card list query round-trips every filter and repeated version features", () => {
  const filters = parseRateCardRouteQuery({
    name: " shared ",
    model_kind: "CHAT",
    currency: "XAU",
    state: "ARCHIVED",
    version_feature: ["HAS_CURRENT", "HAS_FUTURE", "HAS_CURRENT", "invalid"],
    binding_state: "BOUND",
    model_id: "42",
    page: "3",
    page_size: "100",
  });
  assert.deepEqual(filters, {
    name: "shared",
    model_kind: "CHAT",
    currency: "XAU",
    state: "ARCHIVED",
    version_feature: ["HAS_CURRENT", "HAS_FUTURE"],
    binding_state: "BOUND",
    model_id: 42,
    page: 3,
    page_size: 100,
  });
  assert.deepEqual(buildRateCardRouteQuery(filters), {
    name: "shared",
    model_kind: "CHAT",
    currency: "XAU",
    state: "ARCHIVED",
    version_feature: ["HAS_CURRENT", "HAS_FUTURE"],
    binding_state: "BOUND",
    model_id: "42",
    page: "3",
    page_size: "100",
  });
  assert.deepEqual(
    parseRateCardRouteQuery({
      model_kind: "UNKNOWN",
      currency: "usd",
      page: "0",
      page_size: "101",
      model_id: "9007199254740992",
    }),
    { page: 1, page_size: 20 },
  );
});

test("Rate Card status tokens keep archived, current, future, and warnings explicit", () => {
  const version = {
    id: 10,
    version_number: 1,
    state: "PUBLISHED",
    phase: "CURRENT",
    revision: 0,
    effective_from: 1,
  };
  const tokens = buildRateCardStatusTokens(
    summary({
      state: "ARCHIVED",
      current_version: version,
      next_future_version: { ...version, id: 11, phase: "FUTURE" },
      warnings: ["ARCHIVED", "FUTURE_ONLY"],
    }),
  );
  assert.deepEqual(
    tokens.map((token) => token.key),
    [
      "archived",
      "current",
      "future",
      "warning.ARCHIVED",
      "warning.FUTURE_ONLY",
    ],
  );
  assert.equal(tokens.find((token) => token.key === "archived")?.tone, "danger");
});

test("Rate Card search debounce emits only the latest value and supports flush/cancel", async () => {
  const values = [];
  const debounce = createDebouncedRateCardSearch((value) => values.push(value), 10);
  debounce.schedule("s");
  debounce.schedule("sh");
  debounce.schedule("shared");
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(values, ["shared"]);
  debounce.schedule("flush");
  debounce.flush();
  assert.deepEqual(values, ["shared", "flush"]);
  debounce.schedule("cancelled");
  debounce.cancel();
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.deepEqual(values, ["shared", "flush"]);
});

test("Rate Card create validation matches identity limits and a conflict preserves input", async () => {
  const state = createRateCardCreateState();
  assert.deepEqual(validateRateCardIdentity(state.form), {
    name: "required",
    description: null,
    valid: false,
  });
  state.form.name = "a".repeat(121);
  assert.equal(validateRateCardIdentity(state.form).name, "tooLong");
  state.form.name = "bad\u0000name";
  assert.equal(validateRateCardIdentity(state.form).name, "control");
  state.form.name = "Shared XAU";
  state.form.description = "operator policy";
  state.form.currency = "USD";
  let calls = 0;
  let release;
  const pending = new Promise((_, reject) => {
    release = () => reject({
      response: { status: 409, data: { code: 1504, msg: "name exists" } },
    });
  });
  const controller = createRateCardCreateController(
    async () => {
      calls += 1;
      return pending;
    },
    () => assert.fail("conflict must not navigate"),
    state,
  );
  const first = controller.submit();
  const duplicate = await controller.submit();
  assert.equal(duplicate, null);
  assert.equal(calls, 1);
  release();
  assert.equal(await first, null);
  assert.equal(state.form.name, "Shared XAU");
  assert.equal(state.form.description, "operator policy");
  assert.equal(state.error, "name exists");
  assert.equal(state.submitting, false);
});

test("Rate Card create success navigates once to the returned edit identity", async () => {
  const state = createRateCardCreateState();
  state.form.name = "Shared USD";
  const navigated = [];
  const controller = createRateCardCreateController(
    async (payload) => ({ ...summary({ id: 77, name: payload.name }), versions: [], bindings: [] }),
    async (id) => navigated.push(id),
    state,
  );
  const created = await controller.submit();
  assert.equal(created.id, 77);
  assert.deepEqual(navigated, [77]);
  assert.equal(state.error, null);
  assert.equal(state.submitting, false);
});

test("Rate Card list/new/edit pages are route-lazy, responsive, and use one list API", async () => {
  const [router, page, cards, table, createPage, service] = await Promise.all([
    readFile(new URL("../src/router/index.ts", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/RateCardPage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/components/RateCardCards.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/components/RateCardTable.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/rate-card/RateCardNewPage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/services/rateCards.ts", import.meta.url), "utf8"),
  ]);
  for (const name of ["RateCard", "RateCardNew", "RateCardEdit"]) {
    assert.match(router, new RegExp(`name:\\s*"${name}"`));
  }
  assert.match(page, /RateCardCards class="md:hidden"/);
  assert.match(page, /RateCardTable class="hidden md:block"/);
  assert.match(page, /buildRateCardRouteQuery/);
  assert.match(page, /applyTextFilters/);
  assert.match(page, /applyEnumFilters/);
  assert.match(page, /<Collapsible/);
  assert.match(page, /versionFeatures/);
  assert.match(page, /:model-value="versionFeatures\.includes\(feature\)"/);
  assert.match(page, /@update:model-value="toggleVersionFeature\(feature, \$event\)"/);
  assert.doesNotMatch(page, /@update:checked|:checked=/);
  assert.match(page, /modelIdInput/);
  assert.match(page, /data-rate-card-apply/);
  assert.doesNotMatch(page, /createDebouncedRateCardSearch/);
  assert.match(page, /currencyInput/);
  assert.match(page, /cardState/);
  assert.match(page, /bindingState/);
  assert.match(page, /pageSizeInput/);
  assert.match(cards, /MobileCrudCard/);
  assert.match(table, /RateCardStatusBadges/);
  assert.match(createPage, /CREATE_RATE_CARD_CURRENCIES/);
  assert.match(createPage, /createRateCardWithVersion/);
  assert.match(createPage, /previewRateCard/);
  assert.equal((service.match(/\/list/g) ?? []).length, 2);
  assert.equal(service.includes("selector"), false);
});
