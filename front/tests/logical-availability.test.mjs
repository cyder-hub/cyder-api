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

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("availability route state survives reload and preserves unrelated query fields", () => {
  const listQuery = { q: "chat", cursor: "opaque" };
  const opened = buildOpenLogicalAvailabilityQuery(listQuery, 41);
  const keyed = buildLogicalAvailabilityApiKeyQuery(opened, 17);
  assert.deepEqual(parseLogicalAvailabilityRoute(keyed), {
    logicalModelId: 41,
    apiKeyId: 17,
  });
  assert.deepEqual(buildClosedLogicalAvailabilityQuery(keyed), listQuery);
});

test("availability route IDs reject malformed identifiers", () => {
  assert.equal(parseAvailabilityQueryId("1"), 1);
  for (const value of [undefined, null, "", "0", "-1", "+1", "1.0", "1x", ["1"]]) {
    assert.equal(parseAvailabilityQueryId(value), null);
  }
});

test("availability UI consumes the current server evaluator and remains URL-backed and responsive", async () => {
  const [page, drawer, loader, service] = await Promise.all([
    readSource("src/pages/logical-model/LogicalModelPage.vue"),
    readSource("src/pages/logical-model/components/LogicalAvailabilityDrawer.vue"),
    readSource("src/pages/logical-model/composables/useLogicalModelAvailability.ts"),
    readSource("src/services/logicalModels.ts"),
  ]);
  assert.match(loader, /requestSequence/);
  assert.match(loader, /router\.push/);
  assert.match(service, /\/\$\{id\}\/availability/);
  assert.match(page, /@select-api-key="availability\.selectApiKey"/);
  assert.match(drawer, /isDesktop \? 'right' : 'bottom'/);
  assert.match(drawer, /logical_model\.effective_capabilities/);
  assert.match(drawer, /logical_model\.operations/);
  assert.match(drawer, /api_key_active/);
  assert.match(drawer, /group_access_allowed/);
  assert.match(drawer, /aria-busy/);
  assert.match(drawer, /role="alert"/);
  assert.doesNotMatch(drawer, /acl_rules|default_action|model_kind/);
});

test("availability copy is bilingual", async () => {
  const locales = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);
  for (const messages of locales) {
    const availability = messages.logicalModelPage.availability;
    assert.ok(availability.title);
    assert.ok(availability.apiKeyNotEvaluated);
    assert.ok(availability.apiKeyActive);
    assert.ok(availability.groupAccessAllowed);
    assert.ok(availability.executable);
    assert.ok(availability.blocked);
  }
});
