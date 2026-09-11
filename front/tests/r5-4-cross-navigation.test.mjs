import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildLogicalAvailabilityLocation,
  buildLogicalRecordLocation,
} from "../src/pages/logical-model/composables/logicalOperationsLinks.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("Logical operation links own exact destination parameters", () => {
  assert.deepEqual(buildLogicalAvailabilityLocation(41), {
    name: "LogicalModel",
    query: { logical_model_id: "41" },
  });
  assert.deepEqual(buildLogicalAvailabilityLocation(41, 91), {
    name: "LogicalModel",
    query: { logical_model_id: "41", api_key_id: "91" },
  });
  assert.deepEqual(buildLogicalRecordLocation(41), {
    name: "Record",
    query: { logical_model_id: "41" },
  });

});

test("Logical desktop and mobile rows keep Record in More without a Cost entry", async () => {
  const [table, cards] = await Promise.all([
    readSource("src/pages/logical-model/components/LogicalModelTable.vue"),
    readSource("src/pages/logical-model/components/LogicalModelCards.vue"),
  ]);
  for (const source of [table, cards]) {
    assert.match(source, /availability/);
    assert.match(source, /buildLogicalRecordLocation\(item\.logical_model\.id\)/);
    assert.doesNotMatch(source, /buildLogicalCostLocation|viewCosts/);
  }
});

test("API Key Logical ACL opens Availability with both stable IDs", async () => {
  const source = await readSource(
    "src/pages/api-key/components/ApiKeyGovernancePanel.vue",
  );
  assert.match(
    source,
    /buildLogicalAvailabilityLocation\(rule\.logical_model_id, detail\.id\)/,
  );
  assert.match(source, /logicalModelById\.has\(rule\.logical_model_id\)/);
  assert.match(source, /logicalUnavailable/);
});

test("Provider Model keeps quick publish and lists every current Logical target", async () => {
  const [list, links] = await Promise.all([
    readSource("src/pages/provider-edit/components/ProviderModelList.vue"),
    readSource("src/pages/provider-edit/components/ProviderModelLogicalLinks.vue"),
  ]);
  assert.match(list, /openQuickPublish\(index\)/);
  assert.match(list, /ProviderModelLogicalLinks/);
  assert.match(list, /logicalModelStore\.fetchList\(\)/);
  assert.match(links, /target_model_id === props\.modelId/);
  assert.match(
    links,
    /buildLogicalAvailabilityLocation\(item\.logical_model\.id\)/,
  );
  assert.match(links, /v-for="item in linked"/);
});

test("compact Record detail shows Logical and physical model names", async () => {
  const record = await readSource("src/pages/record/components/RecordOverviewPanel.vue");
  assert.match(record, /record\.logical_model\.public_name/);
  assert.match(record, /record\.target\.model\.public_name/);
  assert.match(record, /record\.target\.model\.upstream_model_name/);
  assert.doesNotMatch(record, /logical_model\.id|version_no/);
});

test("cross-navigation and read-only history copy is bilingual", async () => {
  const [en, zh] = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);
  for (const messages of [en, zh]) {
    assert.ok(messages.logicalModelPage.actions.viewRecords);
    assert.ok(messages.logicalModelPage.actions.viewCosts);
    assert.ok(messages.apiKeyPage.actions.explainLogicalAcl);
    assert.ok(messages.apiKeyPage.rule.logicalUnavailable);
    assert.ok(messages.recordPage.identity.openLogical);
    assert.ok(messages.recordPage.identity.deletedReadOnly);
    assert.ok(messages.recordPage.identity.unresolvedReadOnly);
    assert.ok(messages.costPage.detail.openLogical);
    assert.ok(messages.costPage.detail.deletedLogicalReadOnly);
    assert.ok(messages.costPage.detail.unresolvedLogicalReadOnly);
    assert.ok(messages.providerEditPage.linkedLogical.title);
    assert.ok(messages.providerEditPage.linkedLogical.empty);
  }
});
