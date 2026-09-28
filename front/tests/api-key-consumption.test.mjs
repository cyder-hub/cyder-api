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

test("active User Key management omits per-Key consumption panels", async () => {
  const [router, detail, service] = await Promise.all([
    readSource("src/router/index.ts"),
    readSource("src/pages/user/UserDetailPage.vue"),
    readSource("src/services/users.ts"),
  ]);
  assert.match(router, /@\/pages\/user\/UserDetailPage\.vue/);
  assert.match(detail, /listUserKeys/);
  assert.doesNotMatch(detail, /ApiKeyConsumptionPanel|queryCreditAccountConsumption|api_key_ids/);
  assert.doesNotMatch(service, /credit-accounts\/consumption\/query/);
});
