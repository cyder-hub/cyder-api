import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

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
