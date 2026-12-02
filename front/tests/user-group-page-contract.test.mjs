import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const root = new URL("../", import.meta.url);
const source = (path) => readFile(new URL(path, root), "utf8");

test("group, membership, and Key policy screens use dedicated CAS commands and confirm impact", async () => {
  const [api, policyApi, page, editor, membership, policy, detail, settings] = await Promise.all([
    source("src/services/userGroups.ts"),
    source("src/services/userKeyPolicy.ts"),
    source("src/pages/user-group/UserGroupPage.vue"),
    source("src/pages/user-group/UserGroupEditor.vue"),
    source("src/pages/user-group/UserGroupMembershipSection.vue"),
    source("src/pages/settings/components/SettingsUserKeyPolicySection.vue"),
    source("src/pages/user/UserDetailPage.vue"),
    source("src/pages/settings/SettingsPage.vue"),
  ]);
  assert.match(api, /expected_revision: revision/);
  assert.match(api, /request\.patch/);
  assert.match(api, /add_group_ids: addGroupIds, remove_group_ids: removeGroupIds/);
  assert.doesNotMatch(api, /expected_access_revision/);
  assert.match(policyApi, /"\/api\/admin\/user-key-policy"/);
  assert.match(page, /if \(!accepted \|\| !isCurrent\(\)\) return;/);
  assert.match(page, /disableDefaultImpact|deleteDefaultImpact/);
  assert.match(page, /isRevisionConflict\(cause\)/);
  assert.match(editor, /targetLabel\(/);
  assert.match(editor, /denyPrecedence/);
  assert.match(editor, /<Select v-model="newTarget"/);
  assert.match(membership, /selectedGroupIds/);
  assert.match(membership, /createGroupMembershipState/);
  const state = await source("src/pages/user-group/membershipState.ts");
  assert.match(state, /if \(!\(await deps\.confirm\(\)\) \|\| !current\(\)\) return;/);
  assert.match(detail, /<UserGroupMembershipSection/);
  assert.match(policy, /parseKeyLimit/);
  assert.match(policy, /if \(!accepted\) return;/);
  assert.match(settings, /<SettingsUserKeyPolicySection/);
  assert.doesNotMatch(page + editor + membership + policy, /acl_rules|api_key_acl/);
});
