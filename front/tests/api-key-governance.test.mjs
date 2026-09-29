import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const read = (path) => readFile(new URL(path, import.meta.url), "utf8");

test("active Key management inherits User identity and retains credential actions", async () => {
  const [types, service, detail, editor] = await Promise.all([
    read("../src/services/types/users.ts"), read("../src/services/users.ts"),
    read("../src/pages/user/UserDetailPage.vue"), read("../src/pages/user/UserKeyDialog.vue"),
  ]);
  assert.match(types, /interface UserKey \{\s*id: number;\s*user_id: number/);
  assert.match(service, /const keyPath = \(userId: number, keyId: number\)/);
  for (const operation of ["rotate", "secret", "reveal", "revoke"]) assert.match(service, new RegExp(`/${operation}`));
  assert.doesNotMatch(types + detail + editor, /acl_rules|default_action/);
  assert.match(editor, /is_enabled: enabled\.value/);
  assert.doesNotMatch(detail + editor, /ApiKeyRuntimeSnapshot|ApiKeyConsumptionPanel|quota_daily|quota_monthly/);
});
