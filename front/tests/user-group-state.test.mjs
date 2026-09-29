import test from "node:test";
import assert from "node:assert/strict";
import {
  addGroupRule, draftFromGroup, emptyGroupDraft, isRevisionConflict,
  normalizedGroupDraft, parseKeyLimit, selectedGroupIds,
} from "../src/pages/user-group/groupState.ts";

test("group drafts default to DENY and preserve independent ALLOW/DENY rules", () => {
  const draft = emptyGroupDraft();
  assert.equal(draft.default_action, "DENY");
  draft.name = "  Research  ";
  const allow = { effect: "ALLOW", target: { target_kind: "MODEL", target_id: 7 } };
  const deny = { effect: "DENY", target: { target_kind: "MODEL", target_id: 7 } };
  assert.equal(addGroupRule(draft, allow), true);
  assert.equal(addGroupRule(draft, allow), false);
  assert.equal(addGroupRule(draft, deny), true);
  const normalized = normalizedGroupDraft(draft);
  assert.equal(normalized.name, "Research");
  assert.deepEqual(normalized.rules, [allow, deny]);
  assert.notEqual(normalized.rules[0], draft.rules[0]);
  assert.equal(normalizedGroupDraft({ ...draft, name: "  " }), null);
});

test("CAS edits copy the loaded group and membership selection stays stable", () => {
  const loaded = {
    state: { id: 1, name: "A", description: null, default_action: "DENY", is_enabled: false,
      revision: 5, created_at: 1, updated_at: 2, deleted_at: null },
    rules: [{ effect: "DENY", target: { target_kind: "PROVIDER", target_id: 8 } }],
  };
  const draft = draftFromGroup(loaded);
  draft.rules[0].target.target_id = 9;
  assert.equal(loaded.rules[0].target.target_id, 8);
  assert.deepEqual(selectedGroupIds([3, 1], 2, true), [1, 2, 3]);
  assert.deepEqual(selectedGroupIds([3, 1], 3, false), [1]);
  assert.equal(isRevisionConflict({ response: { status: 409 } }), true);
  assert.equal(isRevisionConflict({ response: { status: 503 } }), false);
});

test("Key limit accepts only positive exact int32 values", () => {
  assert.equal(parseKeyLimit(" 5 "), 5);
  for (const invalid of ["", "0", "-1", "1.5", "abc", "2147483648"]) {
    assert.equal(parseKeyLimit(invalid), null);
  }
});
