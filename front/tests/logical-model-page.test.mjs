import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { normalizeLogicalModelError } from "../src/pages/logical-model/composables/logicalModelErrors.ts";
import {
  buildLogicalModelPayload,
  createLogicalModelFormDraft,
  validateLogicalModelForm,
} from "../src/pages/logical-model/composables/logicalModelForm.ts";
import { buildLogicalModelPageState, buildLogicalTargetGroups } from "../src/pages/logical-model/composables/logicalModelViewModel.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

function detail(overrides = {}) {
  return {
    id: 41,
    version_id: 410,
    revision: 3,
    public_name: "public-chat",
    description: "operator note",
    target_model_id: 7,
    is_enabled: true,
    capability_policy: { mode: "ALLOW_ONLY", capabilities: ["CONVERSATION"] },
    effective_capabilities: ["CONVERSATION"],
    operations: [{ operation: "CONVERSATION", executable: true }],
    ...overrides,
  };
}

test("physical targets group only matching models by Provider and preserve disabled choices", () => {
  const models = [
    { id: 7, provider_id: 1, provider_name: "North", public_name: "Chat Alpha", upstream_model_name: "vendor/alpha", is_enabled: true },
    { id: 8, provider_id: 2, provider_name: "South", public_name: "Image Beta", upstream_model_name: "vendor/beta", is_enabled: true },
    { id: 9, provider_id: 1, provider_name: "North", public_name: "Chat Zeta", upstream_model_name: "vendor/zeta", is_enabled: false },
  ];
  assert.deepEqual(buildLogicalTargetGroups(models).map(group => [group.providerId, group.providerName, group.models.map(model => model.id)]), [[1, "North", [7, 9]], [2, "South", [8]]]);
  assert.deepEqual(buildLogicalTargetGroups(models, "  NORTH   zeta ").map(group => group.models.map(model => model.id)), [[9]]);
  assert.deepEqual(buildLogicalTargetGroups(models, "chat").map(group => group.providerId), [1]);
  assert.deepEqual(buildLogicalTargetGroups(models, "vendor/beta").map(group => group.providerId), [2]);
  assert.deepEqual(buildLogicalTargetGroups(models, "absent"), []);
  assert.deepEqual(buildLogicalTargetGroups([], "North"), []);
  assert.equal(models.length, 3);
});

test("Logical form emits complete current create and edit contracts", () => {
  const createDraft = {
    ...createLogicalModelFormDraft(),
    name: " public-chat ",
    description: " operator note ",
    target_model_id: "7",
    is_enabled: false,
    policy_mode: "ALLOW_ONLY",
    allowed_capabilities: [],
  };
  assert.deepEqual(buildLogicalModelPayload(createDraft, "create"), {
    public_name: "public-chat",
    description: "operator note",
    target_model_id: 7,
    is_enabled: false,
    capability_policy: { mode: "ALLOW_ONLY", capabilities: [] },
  });

  const editDraft = createLogicalModelFormDraft(detail());
  editDraft.name = "renamed-chat";
  editDraft.target_model_id = "999";
  editDraft.policy_mode = "FOLLOW_TARGET";
  assert.deepEqual(buildLogicalModelPayload(editDraft, "edit"), {
    public_name: "renamed-chat",
    description: "operator note",
    target_model_id: 999,
    is_enabled: true,
    capability_policy: { mode: "FOLLOW_TARGET" },
    expected_revision: 3,
  });
});

test("Logical form validates names, descriptions, and targets in both modes", () => {
  assert.deepEqual(
    validateLogicalModelForm(
      { ...createLogicalModelFormDraft(), name: "public-chat", target_model_id: "7" },
      "create",
    ),
    {},
  );
  assert.deepEqual(
    validateLogicalModelForm(
      {
        ...createLogicalModelFormDraft(),
        name: "bad/name",
        description: "line\nbreak",
        target_model_id: "0",
      },
      "edit",
    ),
    {
      name: "INVALID_NAME",
      description: "CONTROL_CHARACTER",
      target_model_id: "INVALID_TARGET",
    },
  );
});

test("Logical conflicts preserve typed 409 facts", () => {
  const revision = normalizeLogicalModelError({
    response: {
      status: 409,
      data: {
        code: 1211,
        logical_model_id: 41,
        expected_revision: 2,
        actual_revision: 3,
      },
    },
  });
  assert.deepEqual(revision.revisionConflict, {
    logicalModelId: 41,
    expected: 2,
    actual: 3,
  });
});

test("Logical page state distinguishes initial and searched empty results", () => {
  assert.deepEqual(buildLogicalModelPageState([], ""), {
    items: [],
    isPageEmpty: true,
    isSearchEmpty: false,
  });
  assert.deepEqual(buildLogicalModelPageState([], "public"), {
    items: [],
    isPageEmpty: false,
    isSearchEmpty: true,
  });
  assert.equal(buildLogicalModelPageState([detail()], "public").items.length, 1);
});

test("Logical management uses current flat APIs, explicit policy controls, and responsive views", async () => {
  const [service, page, drawer] = await Promise.all([
    readSource("src/services/logicalModels.ts"),
    readSource("src/pages/logical-model/LogicalModelPage.vue"),
    readSource("src/pages/logical-model/components/LogicalModelFormDrawer.vue"),
  ]);
  assert.match(service, /\/api\/admin\/logical_model/);
  assert.match(page, /class="md:hidden"/);
  assert.match(page, /class="hidden md:block"/);
  assert.match(page, /handleRevisionConflict|revisionConflict/);
  assert.match(drawer, /isDesktop \? 'right' : 'bottom'/);
  assert.match(drawer, /FOLLOW_TARGET/);
  assert.match(drawer, /ALLOW_ONLY/);
  assert.match(drawer, /effectiveCapabilities/);
  assert.match(drawer, /draft\.allowed_capabilities/);
  assert.match(drawer, /<Checkbox/);
  assert.doesNotMatch(drawer, /model_kind|targetReadonly/);
});
