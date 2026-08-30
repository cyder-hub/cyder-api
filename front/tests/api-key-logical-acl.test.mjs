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
    scope: "PROVIDER",
    priority: "10",
    provider_id: 11,
    model_id: null,
    logical_model_id: null,
    is_enabled: true,
    description: "  operator note  ",
    ...overrides,
  };
}

function logicalModel(name = "reasoning", id = 31) {
  return {
    logical_model: {
      id,
      name,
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
      model_name: "gpt-5",
      real_model_name: null,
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
        id: 2,
        scope: "MODEL",
        model_id: 22,
      }),
      rule({
        id: 3,
        effect: "DENY",
        scope: "LOGICAL_MODEL",
        provider_id: 11,
        model_id: 22,
        logical_model_id: 31,
        description: " ",
      }),
    ],
    t,
  );

  assert.deepEqual(payloads, [
    {
      effect: "ALLOW",
      scope: "PROVIDER",
      priority: 10,
      provider_id: 11,
      model_id: null,
      logical_model_id: null,
      is_enabled: true,
      description: "operator note",
    },
    {
      id: 2,
      effect: "ALLOW",
      scope: "MODEL",
      priority: 10,
      provider_id: 11,
      model_id: 22,
      logical_model_id: null,
      is_enabled: true,
      description: "operator note",
    },
    {
      id: 3,
      effect: "DENY",
      scope: "LOGICAL_MODEL",
      priority: 10,
      provider_id: null,
      model_id: null,
      logical_model_id: 31,
      is_enabled: true,
      description: null,
    },
  ]);

  assert.throws(
    () =>
      buildApiKeyAclRulePayloads(
        [rule({ scope: "LOGICAL_MODEL", provider_id: null })],
        t,
      ),
    /ruleLogicalModelRequired/,
  );
});

test("switching ACL scope immediately clears identities that no longer apply", () => {
  const editable = rule({
    scope: "MODEL",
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
    id: 8,
    effect: "ALLOW",
    priority: 1,
    scope: "LOGICAL_MODEL",
    provider_id: null,
    model_id: null,
    logical_model_id: 31,
    is_enabled: true,
    description: null,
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
  assert.match(editDialog, /rule\.scope === 'LOGICAL_MODEL'/);
  assert.match(editDialog, /logicalModelOptions/);
  assert.match(page, /:logical-models="logicalModels"/);
  assert.match(governance, /getApiKeyDetail\(id\)/);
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
