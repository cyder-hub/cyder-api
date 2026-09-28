import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { collectUserKeyOptions } from "../src/services/userKeyOptions.ts";

test("Key selectors load every User and Key page with owner labels", async () => {
  const users = Array.from({ length: 101 }, (_, index) => ({
    id: index + 1,
    username: `user_${index + 1}`,
    nickname: `Owner ${index + 1}`,
    is_enabled: true,
  }));
  const keys = Array.from({ length: 101 }, (_, index) => ({ id: index + 1, name: `key_${index + 1}` }));
  const userOffsets = [];
  const keyOffsets = [];
  const options = await collectUserKeyOptions(
    async (limit, offset) => {
      userOffsets.push(offset);
      return { items: users.slice(offset, offset + limit), total: users.length };
    },
    async (userId, limit, offset) => {
      if (userId === 1) {
        keyOffsets.push(offset);
        return { items: keys.slice(offset, offset + limit), total: keys.length };
      }
      return { items: [], total: 0 };
    },
  );
  assert.deepEqual(userOffsets, [0, 100]);
  assert.deepEqual(keyOffsets, [0, 100]);
  assert.equal(options.length, 101);
  assert.deepEqual(options.at(-1), {
    key: keys[100],
    owner: { id: 1, username: "user_1", nickname: "Owner 1", is_enabled: true },
  });
});

test("Key selector loading stops after cancellation", async () => {
  const controller = new AbortController();
  let keyReads = 0;
  await assert.rejects(
    collectUserKeyOptions(
      async () => {
        controller.abort();
        return { items: [{ id: 1, username: "owner", nickname: "Owner", is_enabled: true }], total: 1 };
      },
      async () => { keyReads++; return { items: [], total: 0 }; },
      controller.signal,
    ),
    { name: "AbortError" },
  );
  assert.equal(keyReads, 0);
});

test("active Key selectors and catalog refresh use User-scoped reads", async () => {
  const read = (path) => readFile(new URL(path, import.meta.url), "utf8");
  const [settings, logical, refresh, service] = await Promise.all([
    read("../src/pages/settings/components/SettingsModelDiagnosticsSection.vue"),
    read("../src/pages/logical-model/LogicalModelPage.vue"),
    read("../src/composables/useCatalogStoreRefresh.ts"),
    read("../src/services/users.ts"),
  ]);
  assert.match(settings, /listUserKeyOptions/);
  assert.match(logical, /listUserKeyOptions/);
  assert.match(service, /collectUserKeyOptions/);
  assert.doesNotMatch(settings + logical + refresh, /getApiKeyList|fetchApiKeys|\/api_key\/list/);
});
