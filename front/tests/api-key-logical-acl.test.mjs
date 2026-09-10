import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import {
  buildApiKeyAclRulePayloads,
  updateEditableRuleScope,
} from "../src/pages/api-key/composables/apiKeyAclForm.ts";
import { normalizeApiKeyMutationError } from "../src/pages/api-key/composables/apiKeyErrors.ts";
import {
  aclRuleTarget,
  defaultActionExplanation,
  logicalAclRuleSummary,
} from "../src/pages/api-key/composables/apiKeyAclViewModel.ts";

const t = (key, named) =>
  named ? `${key}:${JSON.stringify(named)}` : key;

function rule(overrides = {}) {
  return {
    effect: "ALLOW",
    target_kind: "PROVIDER",
    rule_order: "1",
    provider_id: 11,
    model_id: null,
    logical_model_id: null,
    is_enabled: true,
    note: "  operator note  ",
    ...overrides,
  };
}

function logicalModel(name = "reasoning", id = 31) {
  return {
    logical_model: {
      id,
      public_name: name,
      description: null,
      model_kind: "CHAT",
      target_model_id: 22,
      is_enabled: true,
      revision: 3,
      deleted_at: null,
      created_at: 1,
      updated_at: 2,
    },
    target: {
      id: 22,
      provider_id: 11,
      public_name: "gpt-5",
      upstream_model_name: "gpt-5",
      model_kind: "CHAT",
      is_enabled: true,
      provider: {
        id: 11,
        provider_key: "openai",
        name: "OpenAI",
        is_enabled: true,
      },
    },
  };
}

test("API Key ACL payload builder emits mutually isolated Logical identity", () => {
  const payloads = buildApiKeyAclRulePayloads(
    [
      rule(),
      rule({
        rule_order: "2",
        target_kind: "MODEL",
        model_id: 22,
      }),
      rule({
        rule_order: "3",
        effect: "DENY",
        target_kind: "LOGICAL_MODEL",
        provider_id: 11,
        model_id: 22,
        logical_model_id: 31,
        note: " ",
      }),
    ],
    t,
  );

  assert.deepEqual(payloads, [
    {
      rule_order: 1,
      effect: "ALLOW",
      target_kind: "PROVIDER",
      provider_id: 11,
      model_id: null,
      logical_model_id: null,
      is_enabled: true,
      note: "operator note",
    },
    {
      rule_order: 2,
      effect: "ALLOW",
      target_kind: "MODEL",
      provider_id: null,
      model_id: 22,
      logical_model_id: null,
      is_enabled: true,
      note: "operator note",
    },
    {
      rule_order: 3,
      effect: "DENY",
      target_kind: "LOGICAL_MODEL",
      provider_id: null,
      model_id: null,
      logical_model_id: 31,
      is_enabled: true,
      note: null,
    },
  ]);

  assert.throws(
    () =>
      buildApiKeyAclRulePayloads(
        [rule({ target_kind: "LOGICAL_MODEL", provider_id: null })],
        t,
      ),
    /ruleLogicalModelRequired/,
  );
});

test("switching ACL scope immediately clears identities that no longer apply", () => {
  const editable = rule({
    target_kind: "MODEL",
    model_id: 22,
    logical_model_id: 31,
  });

  updateEditableRuleScope(editable, "LOGICAL_MODEL");
  assert.deepEqual(
    [editable.provider_id, editable.model_id, editable.logical_model_id],
    [null, null, 31],
  );

  updateEditableRuleScope(editable, "PROVIDER");
  assert.deepEqual(
    [editable.provider_id, editable.model_id, editable.logical_model_id],
    [null, null, null],
  );
});

test("Logical ACL detail follows stable ID and displays the latest renamed name", () => {
  const aclRule = {
    rule_order: 1,
    effect: "ALLOW",
    target_kind: "LOGICAL_MODEL",
    provider_id: null,
    model_id: null,
    logical_model_id: 31,
    is_enabled: true,
    note: null,
  };
  const renamed = logicalModel("reasoning-v2");
  const logicalById = new Map([[31, renamed]]);

  assert.equal(
    aclRuleTarget(aclRule, new Map(), new Map(), logicalById, t),
    'apiKeyPage.rule.logicalTarget:{"name":"reasoning-v2","id":31}',
  );
  assert.equal(
    logicalAclRuleSummary(aclRule, logicalById, t),
    'apiKeyPage.rule.logicalSummary:{"target":"openai/gpt-5","status":"apiKeyPage.rule.logicalEnabled"}',
  );
});

test("API Key committed runtime failure is accepted only for the exact typed 503", () => {
  const committed = normalizeApiKeyMutationError({
    response: {
      status: 503,
      data: {
        code: 1202,
        committed: true,
        resource: { type: "API_KEY_ACL", id: 9, updated_at: 1234 },
      },
    },
  });
  assert.deepEqual(committed.committedRuntimeFailure, {
    id: 9,
    updatedAt: 1234,
  });

  for (const data of [
    { code: 1202, committed: false, resource: { type: "API_KEY_ACL", id: 9, updated_at: 1 } },
    { code: 1202, committed: true, resource: { type: "LOGICAL_MODEL", id: 9, updated_at: 1 } },
    { code: 1201, committed: true, resource: { type: "API_KEY_ACL", id: 9, updated_at: 1 } },
  ]) {
    assert.equal(
      normalizeApiKeyMutationError({ response: { status: 503, data } })
        .committedRuntimeFailure,
      null,
    );
  }
});

test("API Key Logical ACL UI explains defaults and has no suffix or reverse-edit controls", () => {
  assert.equal(
    defaultActionExplanation("ALLOW", t),
    "apiKeyEditModal.defaultActionHelp.ALLOW",
  );
  assert.equal(
    defaultActionExplanation("DENY", t),
    "apiKeyEditModal.defaultActionHelp.DENY",
  );

  const editDialog = readFileSync(
    new URL("../src/pages/api-key/components/ApiKeyEditDialog.vue", import.meta.url),
    "utf8",
  );
  const page = readFileSync(
    new URL("../src/pages/api-key/ApiKeyPage.vue", import.meta.url),
    "utf8",
  );
  const governance = readFileSync(
    new URL("../src/pages/api-key/composables/useApiKeyGovernance.ts", import.meta.url),
    "utf8",
  );
  const service = readFileSync(
    new URL("../src/services/apiKeys.ts", import.meta.url),
    "utf8",
  );
  assert.match(editDialog, /rule\.target_kind === 'LOGICAL_MODEL'/);
  assert.match(editDialog, /rule\.rule_order/);
  assert.match(editDialog, /logicalModelOptions/);
  assert.match(page, /:logical-models="logicalModels"/);
  assert.match(governance, /getApiKeyDetail\(id\)/);
  assert.match(governance, /expected_revision:/);
  assert.match(service, /rotateApiKey[\s\S]*ApiKeyRevisionCommand/);
  assert.match(service, /request\.delete[\s\S]*data: payload/);
  assert.doesNotMatch(editDialog, /suffix|migration|switch target/i);

  for (const locale of ["en", "zh"]) {
    const messages = JSON.parse(
      readFileSync(
        new URL(`../src/i18n/locales/${locale}/messages.json`, import.meta.url),
        "utf8",
      ),
    );
    assert.ok(messages.apiKeyEditModal.scope.LOGICAL_MODEL);
    assert.ok(messages.apiKeyEditModal.defaultActionHelp.ALLOW);
    assert.ok(messages.apiKeyEditModal.defaultActionHelp.DENY);
    assert.ok(messages.apiKeyEditModal.alert.committedDescription);
  }
});
