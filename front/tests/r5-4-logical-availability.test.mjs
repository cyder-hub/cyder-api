import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildClosedLogicalAvailabilityQuery,
  buildLogicalAvailabilityApiKeyQuery,
  buildOpenLogicalAvailabilityQuery,
  parseAvailabilityQueryId,
  parseLogicalAvailabilityRoute,
} from "../src/pages/logical-model/composables/logicalAvailabilityRoute.ts";
import {
  AVAILABILITY_REASON_PRESENTATION,
  AVAILABILITY_STAGE_LABELS,
  availabilityReasonPresentation,
} from "../src/pages/logical-model/composables/logicalAvailabilityPresentation.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("availability route state survives reload and back/forward while close preserves unrelated query", () => {
  const listQuery = { q: "chat", tab: "registry", cursor: "opaque" };
  const opened = buildOpenLogicalAvailabilityQuery(listQuery, 41);
  assert.deepEqual(opened, {
    ...listQuery,
    logical_model_id: "41",
  });
  assert.deepEqual(parseLogicalAvailabilityRoute({ ...opened }), {
    logicalModelId: 41,
    apiKeyId: null,
  });

  const keyed = buildLogicalAvailabilityApiKeyQuery(opened, 17);
  const reloaded = { ...keyed };
  assert.deepEqual(parseLogicalAvailabilityRoute(reloaded), {
    logicalModelId: 41,
    apiKeyId: 17,
  });

  // A router back restores `opened`; forward restores `keyed` and both parse canonically.
  assert.equal(parseLogicalAvailabilityRoute(opened).apiKeyId, null);
  assert.equal(parseLogicalAvailabilityRoute(keyed).apiKeyId, 17);
  assert.deepEqual(buildClosedLogicalAvailabilityQuery(keyed), listQuery);
});

test("availability route IDs reject arrays, zero, signs, unsafe integers, and mixed strings", () => {
  assert.equal(parseAvailabilityQueryId("1"), 1);
  for (const value of [undefined, null, "", "0", "-1", "+1", "1.0", "1x", ["1"], "9007199254740992"]) {
    assert.equal(parseAvailabilityQueryId(value), null);
  }
});

test("reason and stage presentation is exhaustive and unknown-safe without message inspection", () => {
  assert.equal(Object.keys(AVAILABILITY_REASON_PRESENTATION).length, 34);
  assert.equal(Object.keys(AVAILABILITY_STAGE_LABELS).length, 9);
  assert.deepEqual(
    availabilityReasonPresentation("FUTURE_SERVER_REASON"),
    {
      labelKey: "logicalModelPage.availability.unknownReason",
      tone: "neutral",
      known: false,
    },
  );
  assert.equal(
    availabilityReasonPresentation("LOGICAL_ACL_DENIED_BY_RULE").tone,
    "negative",
  );
});

test("availability UI is URL-backed, responsive, server-evaluated, and renders one selected public name", async () => {
  const [page, drawer, routeState, loader, service, table, cards] = await Promise.all([
    readSource("src/pages/logical-model/LogicalModelPage.vue"),
    readSource("src/pages/logical-model/components/LogicalAvailabilityDrawer.vue"),
    readSource("src/pages/logical-model/composables/logicalAvailabilityRoute.ts"),
    readSource("src/pages/logical-model/composables/useLogicalModelAvailability.ts"),
    readSource("src/services/logicalModels.ts"),
    readSource("src/pages/logical-model/components/LogicalModelTable.vue"),
    readSource("src/pages/logical-model/components/LogicalModelCards.vue"),
  ]);

  assert.match(routeState, /logical_model_id/);
  assert.match(routeState, /api_key_id/);
  assert.match(loader, /watch\(/);
  assert.match(loader, /router\.push/);
  assert.match(loader, /router\.replace/);
  assert.match(loader, /requestSequence/);
  assert.match(service, /\/\$\{id\}\/availability/);
  assert.match(service, /params: apiKeyId === null \? undefined : \{ api_key_id: apiKeyId \}/);
  assert.match(page, /@select-api-key="availability\.selectApiKey"/);
  assert.match(table, /\$emit\('availability'/);
  assert.match(cards, /\$emit\('availability'/);

  assert.match(drawer, /isDesktop \? 'right' : 'bottom'/);
  assert.match(drawer, /selectedFamily/);
  assert.match(drawer, /selectedFamily\.cells/);
  assert.match(drawer, /plan_executable/);
  assert.match(drawer, /directory_visible/);
  assert.match(drawer, /request_usable/);
  assert.match(drawer, /request_directory_visible/);
  assert.match(drawer, /primary_blocker/);
  assert.match(drawer, /cell\.trace/);
  assert.match(drawer, /aria-busy/);
  assert.match(drawer, /role="alert"/);
  assert.doesNotMatch(drawer, /acl_rules|default_action|reason.*message|message.*reason/i);
});

test("availability operator copy is bilingual and every typed reason has a label", async () => {
  const [en, zh] = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);

  for (const messages of [en, zh]) {
    const availability = messages.logicalModelPage.availability;
    assert.ok(availability.title);
    assert.ok(availability.apiKeyNotEvaluated);
    assert.ok(availability.flags.plan);
    assert.ok(availability.flags.directory);
    assert.ok(availability.flags.request);
    assert.ok(availability.unknownReason);
    assert.equal(Object.keys(availability.reasons).length, 34);
  }
});
