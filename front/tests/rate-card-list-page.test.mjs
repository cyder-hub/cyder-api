import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import {
  buildRateCardRouteQuery,
  parseRateCardRouteQuery,
} from "../src/pages/rate-card/composables/rateCardListState.ts";
import {
  createRateCardCreateState,
  validateRateCardIdentity,
} from "../src/pages/rate-card/composables/rateCardCreateState.ts";

const read = (path) => readFile(new URL(path, import.meta.url), "utf8");

test("Rate Card list query round-trips only backend-owned scene, name, and currency filters", () => {
  const filters = parseRateCardRouteQuery({
    name: " shared ",
    scene: "IMAGE_GENERATION",
    currency: "usd",
    model_kind: "CHAT",
    page: "9",
  });
  assert.deepEqual(filters, {
    name: "shared",
    scene: "IMAGE_GENERATION",
    currency: "USD",
  });
  assert.deepEqual(buildRateCardRouteQuery(filters), {
    name: "shared",
    scene: "IMAGE_GENERATION",
    currency: "USD",
  });
  assert.deepEqual(
    parseRateCardRouteQuery({ scene: "UNKNOWN", currency: " " }),
    {},
  );
});

test("Rate Card create identity validation uses the immutable scene form", () => {
  const form = createRateCardCreateState();
  assert.deepEqual(form, {
    name: "",
    description: "",
    scene: "CONVERSATION",
    currency: "USD",
  });
  assert.deepEqual(validateRateCardIdentity(form), {
    name: "required",
    description: null,
    valid: false,
  });
  form.name = "a".repeat(121);
  assert.equal(validateRateCardIdentity(form).name, "tooLong");
  form.name = "bad\u0000name";
  assert.equal(validateRateCardIdentity(form).name, "control");
  form.name = "Image generation";
  form.description = "x".repeat(1001);
  assert.equal(validateRateCardIdentity(form).description, "tooLong");
});

test("Rate Card pages use the current list/create/version API and responsive list views", async () => {
  const [router, page, cards, table, create, service] = await Promise.all([
    read("../src/router/index.ts"),
    read("../src/pages/rate-card/RateCardPage.vue"),
    read("../src/pages/rate-card/components/RateCardCards.vue"),
    read("../src/pages/rate-card/components/RateCardTable.vue"),
    read("../src/pages/rate-card/RateCardNewPage.vue"),
    read("../src/services/rateCards.ts"),
  ]);
  for (const name of ["RateCard", "RateCardNew", "RateCardEdit"])
    assert.match(router, new RegExp(`name:\\s*RouteName\\.${name}`));
  assert.match(page, /<RateCardCards[\s\S]*?class="md:hidden"/);
  assert.match(page, /<RateCardTable[\s\S]*?class="hidden md:block"/);
  assert.match(page, /rate-card-scene-filter/);
  assert.match(page, /buildRateCardRouteQuery/);
  assert.match(page, /data-rate-card-apply/);
  assert.doesNotMatch(
    page,
    /modelKind|model_kind|versionFeatures|bindingState|modelIdInput/,
  );
  assert.match(cards, /card\.scene/);
  assert.match(table, /<Table scroll/);
  assert.match(table, /<TableHeader sticky/);
  assert.match(table, /effectiveFrom\(card\)/);
  assert.match(table, /version\.effective_from/);
  assert.match(table, /rateCardPage\.table\.effectiveFrom/);
  assert.doesNotMatch(table, /card\.versions\.length/);
  assert.doesNotMatch(table, /min-w-\[/);
  assert.match(create, /createRateCard\(/);
  assert.match(create, /buildPricingV4Payload/);
  assert.match(create, /rate-card-scene/);
  assert.equal((service.match(/\/list/g) ?? []).length, 2);
  assert.doesNotMatch(service, /with-version|preview/);
});
