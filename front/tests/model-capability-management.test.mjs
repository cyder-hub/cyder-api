import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  MODEL_CAPABILITIES,
  effectiveLogicalCapabilities,
  normalizeModelCapabilities,
  setModelCapability,
} from "../src/pages/model-edit/composables/modelCapabilities.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("physical capability state preserves the closed order and conversation dependency", () => {
  assert.equal(MODEL_CAPABILITIES.length, 8);
  assert.deepEqual(
    setModelCapability([], "CONVERSATION_IMAGE_OUTPUT", true),
    ["CONVERSATION", "CONVERSATION_IMAGE_OUTPUT"],
  );
  assert.deepEqual(
    setModelCapability(
      ["CONVERSATION", "CONVERSATION_IMAGE_OUTPUT", "HOSTED_IMAGE_TOOL"],
      "CONVERSATION",
      false,
    ),
    ["HOSTED_IMAGE_TOOL"],
  );
  assert.deepEqual(
    normalizeModelCapabilities(["RERANK", "EMBEDDING", "RERANK"]),
    ["EMBEDDING", "RERANK"],
  );
});

test("Logical FOLLOW_TARGET and empty or non-containing ALLOW_ONLY stay distinct", () => {
  const target = ["CONVERSATION", "IMAGE_GENERATION", "HOSTED_IMAGE_TOOL"];
  assert.deepEqual(
    effectiveLogicalCapabilities(target, "FOLLOW_TARGET", []),
    target,
  );
  assert.deepEqual(
    effectiveLogicalCapabilities(target, "ALLOW_ONLY", []),
    [],
  );
  assert.deepEqual(
    effectiveLogicalCapabilities(target, "ALLOW_ONLY", ["IMAGE_EDIT", "HOSTED_IMAGE_TOOL"]),
    ["HOSTED_IMAGE_TOOL"],
  );
});

test("model create and edit submit capability sets and stable default-tool IDs", async () => {
  const [create, form, edit, service] = await Promise.all([
    readSource("src/pages/model-edit/components/ModelCreateSheet.vue"),
    readSource("src/pages/model-edit/components/ModelBaseInfoForm.vue"),
    readSource("src/pages/model-edit/composables/useModelEdit.ts"),
    readSource("src/services/models.ts"),
  ]);
  assert.match(create, /capabilities: draft\.value\.capabilities/);
  assert.match(create, /default_image_tool_model_id/);
  assert.match(create, /billingScenesForCapabilities\(draft\.value\.capabilities\)/);
  assert.match(create, /mode: "COST_ONLY"/);
  assert.match(create, /accounting_mode: policy\(scene\)\.mode/);
  assert.match(form, /MODEL_CAPABILITIES/);
  assert.match(form, /model\.provider_id === editingData\.value\.provider_id/);
  assert.match(form, /model\.capabilities\.includes\("HOSTED_IMAGE_TOOL"\)/);
  assert.match(form, /model\.public_name/);
  assert.doesNotMatch(form, /model_kind|\['CHAT', 'EMBEDDING', 'RERANK'\]/);
  assert.match(edit, /capabilities: draft\.capabilities/);
  assert.match(edit, /default_image_tool_model_id: draft\.default_image_tool_model_id/);
  assert.match(service, /manager\/api\/model\/list/);
  assert.match(service, /manager\/api\/model\/\$\{id\}/);
});

test("Provider model management reuses capability drawers and bootstrap has no model-kind shortcut", async () => {
  const [base, list, state] = await Promise.all([
    readSource("src/pages/provider-edit/components/ProviderBaseInfoForm.vue"),
    readSource("src/pages/provider-edit/components/ProviderModelList.vue"),
    readSource("src/pages/provider-edit/composables/providerEditState.ts"),
  ]);
  assert.doesNotMatch(base, /quickStart\.model_kind|quickStart\.billing_mode/);
  assert.doesNotMatch(state, /model_kind: form\.model_kind|billing_mode: form\.billing_mode/);
  assert.match(list, /<ModelCreateSheet/);
  assert.match(list, /<ModelEditSheet/);
  assert.match(list, /model\.capabilities/);
  assert.match(list, /md:hidden/);
});

test("capability and operation labels are complete in both locales", async () => {
  const locales = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);
  for (const messages of locales) {
    assert.deepEqual(Object.keys(messages.modelCapabilities.items), [...MODEL_CAPABILITIES]);
    for (const capability of MODEL_CAPABILITIES) {
      assert.ok(messages.modelCapabilities.items[capability].label);
      assert.ok(messages.modelCapabilities.items[capability].help);
    }
    assert.equal(Object.keys(messages.modelOperations).length, 6);
  }
});
