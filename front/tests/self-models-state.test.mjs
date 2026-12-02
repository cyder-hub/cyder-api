import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { accountViewPreferenceKey, callableNames, hasPriceDetails, priceState } from "../src/pages/account-model/modelState.ts";
import { selectorId } from "../src/pages/rate-card/composables/pricingProfileEditor.ts";

const row = (overrides = {}) => ({
  provider_id: 3, provider_key: "channel", provider_name: "Channel", model_id: 9, model_name: "real",
  direct_name: "channel/real", direct_names: ["channel/real", "channel/real-fast"],
  logical_names: ["friendly"], billing: "PAID", scenes: [], ...overrides,
});

test("callable names copy exact authorized direct and logical identities", () => {
  assert.deepEqual(callableNames(row()), [
    { kind: "direct", name: "channel/real" },
    { kind: "direct", name: "channel/real-fast" },
    { kind: "logical", name: "friendly" },
  ]);
  assert.deepEqual(callableNames(row({ direct_name: null, direct_names: [] })), [
    { kind: "logical", name: "friendly" },
  ]);
});

test("free models retain the main-call/tool explanation, and missing price stays distinct from zero", () => {
  assert.equal(priceState([{ status: "FREE" }]), "FREE");
  assert.equal(priceState([{ status: "METERED" }]), "METERED");
  assert.equal(priceState([{ status: "METERED" }, { status: "PRICE_UNAVAILABLE" }]), "PRICE_UNAVAILABLE");
  assert.notEqual(accountViewPreferenceKey(11), accountViewPreferenceKey(12));
  assert.equal(selectorId({ kind: "REQUEST_COUNT" }), "request");
  assert.equal(selectorId({
    key: { scope: "COMPONENT", purpose: "STANDARD", cache: "READ", modality: "TEXT", direction: "INPUT", measure: "TOKEN" },
    kind: "USAGE",
  }), "token_input_cache_read");
});

test("price details are offered only when there is a metered wallet price", () => {
  assert.equal(hasPriceDetails(row({ billing: "FREE", scenes: [{ status: "FREE" }] })), false);
  assert.equal(hasPriceDetails(row({ billing: "UNKNOWN", scenes: [{ status: "PRICE_UNAVAILABLE" }] })), false);
  assert.equal(hasPriceDetails(row({ scenes: [{ status: "METERED" }, { status: "PRICE_UNAVAILABLE" }] })), true);
});

test("personal model view filters self catalog and clears stale quote content", async () => {
  const [service, page, price, matrix, router] = await Promise.all([
    readFile(new URL("../src/services/selfModels.ts", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/account-model/SelfModelPage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/account-model/SelfPricePopover.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/pages/account-model/SelfPriceMatrix.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/router/index.ts", import.meta.url), "utf8"),
  ]);
  assert.match(service, /\/api\/me\/models/);
  assert.doesNotMatch(service + page + price, /\/api\/admin|@\/services\/models|includes_cost/);
  assert.match(page, /provider_ids: providerIds\.value\.length \? providerIds\.value\.join\(","\)/);
  assert.match(page, /only_logical: onlyLogical\.value/);
  assert.match(page, /onAccountScopeChange\(clearScope\)/);
  assert.match(page, /priceEpoch\.value \+= 1/);
  assert.match(page, /<SelfPricePopover/);
  assert.match(page, /v-if="hasPriceDetails\(row\)"/);
  assert.doesNotMatch(price, /selfModels\.priceNote|effectiveFrom|validUntil|quotedAt/);
  assert.doesNotMatch(price, /v-if="data.scenes.some/);
  assert.match(price, /result\.access_state_id !== props\.accessStateId/);
  assert.match(price, /<SelfPriceMatrix\b[^>]*:scene=/);
  assert.match(matrix, /props\.scene\.profiles/);
  assert.match(price, /data-self-price-period-info/);
  assert.doesNotMatch(matrix, /perQuantity|usePricingQuantityText|triggerLabel|dimensionText/);
  assert.doesNotMatch(price + matrix, /JSON\.stringify|describePriceObject/);
  assert.match(price, /@mouseenter="openPrice"/);
  assert.match(price, /@focusin="openOnFocus"/);
  assert.match(price, /@click="openPrice"/);
  assert.match(price, /@mouseleave="scheduleClose"/);
  assert.match(router, /path: "models"[\s\S]*account-model\/SelfModelPage\.vue/);
});
