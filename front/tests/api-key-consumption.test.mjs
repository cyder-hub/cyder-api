import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildApiKeyConsumptionRequest,
  buildCustomConsumptionRange,
  formatApiKeyConsumptionPicos,
} from "../src/pages/api-key/composables/apiKeyConsumptionState.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("API key consumption keeps exact account-currency picos and fixed query bounds", () => {
  assert.equal(formatApiKeyConsumptionPicos("1234567890123", "CNY"), "CNY 1.234567890123");
  assert.equal(formatApiKeyConsumptionPicos("0", "USD"), "USD 0");
  assert.equal(formatApiKeyConsumptionPicos("bad", "USD"), null);

  const range = buildCustomConsumptionRange("2026-09-10", "2026-09-10");
  assert.ok(range);
  assert.equal(range.interval, "hour");
  assert.equal(range.end.getDate(), 11);

  const multiDay = buildCustomConsumptionRange("2026-09-10", "2026-09-12");
  assert.equal(multiDay?.interval, "day");
  assert.equal(buildCustomConsumptionRange("2026-09-12", "2026-09-10"), null);

  assert.deepEqual(
    buildApiKeyConsumptionRequest([9, 9, 3], range, "Asia/Shanghai"),
    {
      range: { start_time: range.start.getTime(), end_time: range.end.getTime() },
      timezone: "Asia/Shanghai",
      interval: "HOUR",
      api_key_ids: [9, 3],
    },
  );
});

test("API key UI reads the actual consumption endpoint and keeps compact period controls in detail", async () => {
  const [list, table, drawer, panel, service] = await Promise.all([
    readSource("src/pages/api-key/composables/useApiKeyList.ts"),
    readSource("src/pages/api-key/components/ApiKeyTable.vue"),
    readSource("src/pages/api-key/components/ApiKeyDetailDrawer.vue"),
    readSource("src/pages/api-key/components/ApiKeyConsumptionPanel.vue"),
    readSource("src/services/creditAccounts.ts"),
  ]);

  assert.match(list, /queryCreditAccountConsumption/);
  assert.doesNotMatch(list, /queryCostAnalysis|known_cost_micros/);
  assert.match(table, /amount_picos/);
  assert.doesNotMatch(table, /known_cost_micros|amountMicros/);
  assert.match(service, /credit-accounts\/consumption\/query/);
  assert.match(drawer, /ApiKeyConsumptionPanel/);
  assert.match(panel, /API_KEY_CONSUMPTION_PERIODS/);
  assert.match(panel, /type="date"/);
  assert.match(panel, /data-api-key-consumption-trend/);
  assert.match(panel, /settlement_states/);
});
