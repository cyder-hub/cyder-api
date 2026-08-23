import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { buildFilteredQueryString } from "../src/services/query.ts";
import {
  formatMinuteOfDay,
  formatMultiplierPpm,
  formatPercentPpm,
  formatPicoAmount,
  parseMinuteOfDay,
  parseMultiplierPpm,
  parsePercentPpm,
  parsePicoAmount,
  parseSafeInteger,
  RateCardNumberError,
  requireSafeApiInteger,
  validateEditableRateCardConfig,
} from "../src/pages/rate-card/composables/rateCardNumbers.ts";
import {
  createRateCardStateController,
  createRateCardStoreState,
} from "../src/pages/rate-card/composables/rateCardState.ts";
import {
  CREATE_RATE_CARD_CURRENCIES,
  displayCurrencyCode,
  isCreateRateCardCurrency,
} from "../src/pages/rate-card/types.ts";

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

function summary(id, name = `card-${id}`) {
  return {
    id,
    name,
    description: null,
    model_kind: "CHAT",
    currency_code: "USD",
    state: "ACTIVE",
    revision: 0,
    created_at: 1,
    updated_at: 1,
    binding_count: 0,
    current_version: null,
    next_future_version: null,
    draft: null,
    warnings: [],
  };
}

function detail(id, revision = 0) {
  return {
    ...summary(id),
    revision,
    versions: [],
    bindings: [],
  };
}

function preview(versionId) {
  return {
    source: "PERSISTED_VERSION",
    version_state: "PUBLISHED",
    rate_card_id: 1,
    version_id: versionId,
    version_number: 1,
    currency: "USD",
    pricing_at: 1,
    coverage: "USAGE_AWARE",
    complete: true,
    tier_basis_total_input_tokens: null,
    selected_band: { min_total_input_tokens: 0, is_tier: false },
    matched_tou: null,
    tou_multiplier_ppm: 1_000_000,
    promotion_multiplier_ppm: 1_000_000,
    lines: [],
    total_amount_picos: 0,
    issues: [],
  };
}

function baseApi(overrides = {}) {
  return {
    list: async () => ({ page: 1, page_size: 20, total: 0, items: [] }),
    detail: async (id) => detail(id),
    replaceDraft: async (id) => detail(id, 1),
    preview: async (payload) => preview(payload.version_id),
    ...overrides,
  };
}

function expectNumberError(action, code) {
  assert.throws(action, (error) => {
    assert.ok(error instanceof RateCardNumberError);
    assert.equal(error.code, code);
    return true;
  });
}

test("Rate Card decimal parsers produce exact safe pico and ppm integers without exponent input", () => {
  assert.equal(parsePicoAmount("0"), 0);
  assert.equal(parsePicoAmount("1"), 1_000_000_000_000);
  assert.equal(parsePicoAmount("1.234567890123"), 1_234_567_890_123);
  assert.equal(
    parsePicoAmount("9007.199254740991"),
    Number.MAX_SAFE_INTEGER,
  );
  assert.equal(formatPicoAmount(1_234_567_890_123), "1.234567890123");
  assert.equal(formatPicoAmount(1_000_000_000_000), "1");
  expectNumberError(() => parsePicoAmount("1e3"), "INVALID_FORMAT");
  expectNumberError(() => parsePicoAmount("-1"), "NEGATIVE");
  expectNumberError(() => parsePicoAmount("0.0000000000001"), "TOO_PRECISE");
  expectNumberError(() => parsePicoAmount("9007.199254740992"), "UNSAFE_INTEGER");

  assert.equal(parseMultiplierPpm("1.25"), 1_250_000);
  assert.equal(formatMultiplierPpm(1_250_000), "1.25");
  assert.equal(parsePercentPpm("125.5"), 1_255_000);
  assert.equal(formatPercentPpm(1_255_000), "125.5");
  expectNumberError(() => parseMultiplierPpm("10.000001"), "OUT_OF_RANGE");
  expectNumberError(() => parsePercentPpm("0.00001"), "TOO_PRECISE");
});

test("Rate Card integer and UTC minute helpers reject unsafe or ambiguous values", () => {
  assert.equal(parseSafeInteger("9007199254740991"), Number.MAX_SAFE_INTEGER);
  assert.equal(parseSafeInteger("32", { min: 0, max: 32 }), 32);
  expectNumberError(() => parseSafeInteger("9007199254740992"), "UNSAFE_INTEGER");
  expectNumberError(() => parseSafeInteger("+1"), "INVALID_FORMAT");
  expectNumberError(() => parseSafeInteger("1e2"), "INVALID_FORMAT");
  expectNumberError(() => parseSafeInteger("-1"), "NEGATIVE");
  assert.equal(parseMinuteOfDay("00:00"), 0);
  assert.equal(parseMinuteOfDay("23:59"), 1_439);
  assert.equal(parseMinuteOfDay("24:00", true), 1_440);
  assert.equal(formatMinuteOfDay(1_439), "23:59");
  assert.equal(formatMinuteOfDay(1_440, true), "24:00");
  expectNumberError(() => parseMinuteOfDay("24:00"), "OUT_OF_RANGE");
  expectNumberError(() => parseMinuteOfDay("9:5"), "INVALID_FORMAT");
});

test("backend integers are checked before edit and unsupported create currencies remain read-only text", () => {
  assert.deepEqual(CREATE_RATE_CARD_CURRENCIES, [
    { value: "CNY", label: "CNY" },
    { value: "USD", label: "USD" },
  ]);
  assert.equal(isCreateRateCardCurrency("USD"), true);
  assert.equal(isCreateRateCardCurrency("XAU"), false);
  assert.equal(displayCurrencyCode("XAU"), "XAU");
  assert.equal(displayCurrencyCode("XDR"), "XDR");
  expectNumberError(
    () => requireSafeApiInteger(Number.MAX_SAFE_INTEGER + 1, "amount_picos"),
    "UNSAFE_INTEGER",
  );

  const config = {
    effective_from: 1,
    base: {
      min_total_input_tokens: 0,
      items: [
        {
          meter: "token.uncached_input",
          amount_picos: Number.MAX_SAFE_INTEGER + 1,
          pricing_quantity: 1_000_000,
          charge_trigger: null,
        },
      ],
    },
    tiers: [],
    tou_windows: [],
  };
  assert.deepEqual(
    validateEditableRateCardConfig(config).map((issue) => issue.path),
    ["base.items[0].amount_picos"],
  );
});

test("Rate Card query keeps repeated version features and arbitrary backend currency filters", () => {
  assert.equal(
    buildFilteredQueryString({
      name: "shared",
      currency: "XAU",
      version_feature: ["HAS_CURRENT", "HAS_FUTURE"],
      page: 2,
      page_size: 100,
    }),
    "name=shared&currency=XAU&version_feature=HAS_CURRENT&version_feature=HAS_FUTURE&page=2&page_size=100",
  );
});

test("Rate Card service owns all lifecycle routes and body-bearing DELETE calls", async () => {
  const source = await readFile(
    new URL("../src/services/rateCards.ts", import.meta.url),
    "utf8",
  );
  for (const route of [
    "/list",
    "/archive",
    "/restore",
    "/draft/from-version",
    "/draft/publish",
    "/copy",
    "/preview",
  ]) {
    assert.match(source, new RegExp(route.replaceAll("/", "\\/")));
  }
  assert.match(source, /request\.delete\(`\$\{RATE_CARD_BASE\}\/\$\{id\}`, \{ data: payload \}\)/);
  assert.match(source, /request\.delete\(`\$\{RATE_CARD_BASE\}\/\$\{id\}\/draft`, \{ data: payload \}\)/);
});

test("Rate Card state accepts only the latest list and detail responses", async () => {
  const firstList = deferred();
  const secondList = deferred();
  const firstDetail = deferred();
  const secondDetail = deferred();
  let listCall = 0;
  const state = createRateCardStoreState();
  const controller = createRateCardStateController(
    baseApi({
      list: async () => (++listCall === 1 ? firstList.promise : secondList.promise),
      detail: async (id) => (id === 1 ? firstDetail.promise : secondDetail.promise),
    }),
    state,
  );

  const staleList = controller.loadList({ name: "old" });
  const latestList = controller.loadList({ name: "new" });
  secondList.resolve({ page: 2, page_size: 20, total: 1, items: [summary(2)] });
  await latestList;
  firstList.resolve({ page: 1, page_size: 20, total: 1, items: [summary(1)] });
  assert.equal(await staleList, null);
  assert.equal(state.items[0].id, 2);
  assert.equal(state.filters.name, "new");
  assert.equal(state.listLoading, false);

  const staleDetail = controller.loadDetail(1);
  const latestDetail = controller.loadDetail(2);
  secondDetail.resolve(detail(2));
  await latestDetail;
  firstDetail.resolve(detail(1));
  assert.equal(await staleDetail, null);
  assert.equal(state.detail.id, 2);
  assert.equal(state.detailId, 2);
});

test("Rate Card state preserves dirty Draft on 409 and clears it after a successful save", async () => {
  let shouldConflict = true;
  const state = createRateCardStoreState();
  state.detailId = 7;
  state.detail = detail(7);
  state.draftDirty = true;
  const controller = createRateCardStateController(
    baseApi({
      replaceDraft: async () => {
        if (shouldConflict) {
          throw {
            response: {
              status: 409,
              data: { code: 1505, msg: "Draft revision conflict" },
            },
          };
        }
        return detail(7, 2);
      },
    }),
    state,
  );
  const payload = {
    expected_draft_revision: 0,
    effective_from: null,
    base: null,
    tiers: [],
    tou_windows: [],
  };

  await assert.rejects(controller.saveDraft(7, payload), (error) => {
    assert.equal(error.code, 1505);
    assert.equal(error.conflict, true);
    return true;
  });
  assert.equal(state.draftDirty, true);
  assert.equal(state.conflict.code, 1505);
  assert.equal(state.detail.revision, 0);

  shouldConflict = false;
  await controller.saveDraft(7, payload);
  assert.equal(state.draftDirty, false);
  assert.equal(state.detail.revision, 2);
  assert.equal(state.saveError, null);
});

test("Rate Card sibling mutations preserve an unsaved Draft when requested", async () => {
  const state = createRateCardStoreState();
  state.detailId = 7;
  state.detail = detail(7);
  state.draftDirty = true;
  const controller = createRateCardStateController(baseApi(), state);

  await controller.runDetailMutation(
    async () => detail(7, 1),
    { preserveDraftDirty: true },
  );
  assert.equal(state.draftDirty, true);
  assert.equal(state.detail.revision, 1);

  await controller.runDetailMutation(async () => detail(7, 2));
  assert.equal(state.draftDirty, false);
  assert.equal(state.detail.revision, 2);
});

test("Rate Card preview abort and error cannot overwrite a newer result", async () => {
  let call = 0;
  const state = createRateCardStoreState();
  const controller = createRateCardStateController(
    baseApi({
      preview: async (payload, signal) => {
        call += 1;
        if (call === 1) {
          return new Promise((resolve, reject) => {
            signal.addEventListener("abort", () => reject({ name: "CanceledError" }));
          });
        }
        if (call === 3) {
          throw {
            response: {
              status: 500,
              data: { code: 1100, msg: "preview unavailable" },
            },
          };
        }
        return preview(payload.version_id);
      },
    }),
    state,
  );
  const request = {
    source: "PERSISTED_VERSION",
    version_id: 1,
    request_outcome: "UPSTREAM_SUCCESS",
  };

  const aborted = controller.runPreview(request);
  const latest = controller.runPreview({ ...request, version_id: 2 });
  assert.equal(await aborted, null);
  await latest;
  assert.equal(state.preview.version_id, 2);
  assert.equal(state.previewError, null);
  assert.equal(state.previewLoading, false);

  await assert.rejects(
    controller.runPreview({ ...request, version_id: 3 }),
    (error) => {
      assert.equal(error.code, 1100);
      return true;
    },
  );
  assert.equal(state.preview.version_id, 2);
  assert.equal(state.previewError.message, "preview unavailable");
});
