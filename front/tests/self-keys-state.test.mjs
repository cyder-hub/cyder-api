import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { buildSelfKeyCreate, canCreateKey, canRotateKey, createEphemeralKeySecret, keyCapacity } from "../src/pages/account-key/keyState.ts";
import { createProtectedManagerRequestRecovery } from "../src/services/httpAuthRefresh.ts";

const page = (total, max, canCreate = total < max) => ({ items: [], total,
  max_keys_per_user: max, policy_revision: 1, can_create: canCreate });
const key = { id: 1, name: "k", description: null, revision: 2,
  key_mask: "cyder****1234", is_enabled: true,
  created_at: 1790000000000, expires_at: null, status: "ACTIVE", can_rotate: true };

test("Key capacity distinguishes at-limit creation from over-limit rotation", () => {
  assert.equal(keyCapacity(page(4, 5)), "AVAILABLE");
  assert.equal(canCreateKey(page(4, 5)), true);
  assert.equal(keyCapacity(page(5, 5)), "AT_LIMIT");
  assert.equal(canCreateKey(page(5, 5)), false);
  assert.equal(canRotateKey(page(5, 5), key), true);
  assert.equal(keyCapacity(page(6, 5)), "OVER_LIMIT");
  assert.equal(canCreateKey(page(6, 5)), false);
  assert.equal(canRotateKey(page(6, 5), key), false);
  assert.equal(canRotateKey(page(4, 5), { ...key, can_rotate: false }), false);
});

test("Key creation leaves expiry empty until explicitly chosen and validates future time", () => {
  assert.deepEqual(buildSelfKeyCreate("  label  ", "  note  ", "", 1_000),
    { name: "label", description: "note", expires_at: null });
  assert.equal(buildSelfKeyCreate("label", "", "1970-01-01T00:00", 1_000), null);
  assert.equal(buildSelfKeyCreate(" ", "", "", 1_000), null);
});

test("Key dates expire at local 23:59:59 and reject past or invalid dates", () => {
  const now = new Date(2026, 9, 27, 12, 0, 0).getTime();
  for (const [date, end] of [
    ["2026-10-27", new Date(2026, 9, 27, 23, 59, 59, 0)],
    ["2026-10-28", new Date(2026, 9, 28, 23, 59, 59, 0)],
    ["2028-02-29", new Date(2028, 1, 29, 23, 59, 59, 0)],
  ]) {
    assert.equal(buildSelfKeyCreate("label", "", date, now)?.expires_at, end.getTime());
  }
  for (const date of ["2026-10-26", "2027-02-29", "2026-02-30", "2026-13-01", "2026-00-01", "2026-10-00", "2026-10-27T12:00", "not-a-date"])
    assert.equal(buildSelfKeyCreate("label", "", date, now), null, date);
  assert.equal(buildSelfKeyCreate("label", "", "2026-10-27", new Date(2026, 9, 27, 23, 59, 59).getTime()), null);
});

test("clearing the success dialog destroys the secret and ignores a late response", () => {
  const slot = createEphemeralKeySecret();
  const started = slot.epoch();
  const result = { key, api_key: "test-secret" };
  assert.equal(slot.accept(result, started), true);
  assert.equal(slot.issued.value?.api_key, "test-secret");
  slot.clear();
  assert.equal(slot.issued.value, null);
  assert.equal(slot.accept(result, started), false);
  assert.equal(slot.issued.value, null);
});

test("self credential commands opt out of automatic auth replay", async () => {
  const service = await readFile(new URL("../src/services/selfKeys.ts", import.meta.url), "utf8");
  assert.match(service, /_skipAuthRetry: true/);
  for (const name of ["createSelfKey", "rotateSelfKey", "revokeSelfKey"]) {
    assert.match(service, new RegExp(`${name}[\\s\\S]*noCredentialReplay`));
  }
  let recovered = false;
  const recovery = createProtectedManagerRequestRecovery({
    recoverAccess: async () => { recovered = true; return "new-token"; },
    revokeSession: () => undefined,
  });
  const error = { response: { status: 401 }, config: { url: "/api/me/keys", _skipAuthRetry: true } };
  await assert.rejects(recovery(error), (caught) => caught === error);
  assert.equal(recovered, false);
});

test("the self Key page keeps plaintext in a live dialog and clears it on navigation or verification", async () => {
  const [page, router] = await Promise.all([
    readFile(new URL("../src/pages/account-key/SelfKeyPage.vue", import.meta.url), "utf8"),
    readFile(new URL("../src/router/index.ts", import.meta.url), "utf8"),
  ]);
  assert.match(router, /name: RouteName.SelfKeys[\s\S]*account-key\/SelfKeyPage\.vue/);
  assert.match(page, /onAccountScopeChange\(clearSensitive\)/);
  assert.match(page, /if \(state\.pending\)[\s\S]*secret\.clear\(\)/);
  assert.match(page, /onBeforeRouteLeave\(\(\) => \{ clearSensitive\(\)/);
  assert.match(page, /const secret = createEphemeralKeySecret\(\)/);
  assert.match(page, /<Dialog :open="issued !== null"/);
  assert.match(page, /secret\.clear\(\)/);
  assert.match(page, /await load\(\)/);
  assert.doesNotMatch(page, /localStorage|sessionStorage|console\.|revealSelfKey|setSelfKeySecret|updateSelfKey|acl_rules/);
});
