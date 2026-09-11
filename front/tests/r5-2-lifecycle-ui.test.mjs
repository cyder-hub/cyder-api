import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("shared lifecycle dialog renders only server preview facts with responsive controls", async () => {
  const [dialog, dialogState, storeRefresh] = await Promise.all([
    readSource("src/components/lifecycle/LifecycleImpactDialog.vue"),
    readSource("src/composables/useLifecycleDialog.ts"),
    readSource("src/composables/useLifecycleStoreRefresh.ts"),
  ]);

  assert.match(dialog, /preview\.projection|projection = computed/);
  assert.match(dialog, /requires_expanded_confirmation/);
  assert.match(dialog, /physical_models/);
  assert.match(dialog, /logical_models/);
  assert.match(dialog, /acl_rules/);
  assert.match(dialog, /public_name_impact/);
  assert.match(dialog, /dependents/);
  assert.match(dialog, /api_key_id/);
  assert.match(dialog, /path: '\/api_key'/);
  assert.doesNotMatch(dialog, /path: '\/api-key'/);
  assert.match(dialog, /sm:max-w-3xl/);
  assert.match(dialog, /overflow-y-auto/);
  assert.match(dialog, /flex-col gap-2[^"]*sm:flex-row/);
  assert.match(dialog, /sm:w-auto sm:justify-end/);
  assert.doesNotMatch(dialog, /crypto|subtle|digest|JSON\.stringify/);

  assert.match(dialogState, /useLifecycleMutation/);
  assert.match(dialogState, /mutation\.applyPreview/);
  assert.match(dialogState, /mutation\.dispose/);
  assert.match(dialogState, /mutation\.refreshError\.value/);
  assert.match(dialogState, /onCommitted/);
  assert.match(dialog, /phase === 'APPLIED' && refreshError/);
  assert.match(dialog, /appliedRefreshDescription/);
  assert.doesNotMatch(dialogState, /applyPreview\(\)[\s\S]*applyPreview\(\)/);

  for (const storeMethod of [
    "apiKeyStore.fetchApiKeys",
    "logicalModelStore.fetchList",
    "modelStore.fetchModels",
    "providerStore.fetchProviders",
  ]) {
    assert.match(storeRefresh, new RegExp(storeMethod.replace(".", "\\.")));
  }
});

test("Model direct access and quick publish are reachable without changing Logical semantics", async () => {
  const [baseForm, modelEdit, providerModels, quickDialog] = await Promise.all([
    readSource("src/pages/model-edit/components/ModelBaseInfoForm.vue"),
    readSource("src/pages/model-edit/composables/useModelEdit.ts"),
    readSource("src/pages/provider-edit/components/ProviderModelList.vue"),
    readSource("src/components/lifecycle/QuickPublishDialog.vue"),
  ]);

  assert.match(baseForm, /id="is_direct_access_enabled"/);
  assert.match(baseForm, /v-model="editingData\.direct_access_enabled"/);
  assert.match(modelEdit, /direct_access_enabled: editingData\.value\.direct_access_enabled/);
  assert.match(providerModels, /quickPublishLogicalModel/);
  assert.match(providerModels, /CREATED/);
  assert.match(providerModels, /UNCHANGED/);
  assert.match(providerModels, /SWITCH_REQUIRES_CONFIRMATION|outcome\.outcome/);
  assert.match(providerModels, /previewCurrentLogicalModelTargetSwitch/);
  assert.match(providerModels, /LifecycleImpactDialog/);
  assert.match(quickDialog, /name\.value\.trim\(\)/);
  assert.match(quickDialog, /if \(props\.pending\) return/);
});

test("Logical switch/delete and Provider/Model deletion share preview/apply UI", async () => {
  const [logicalPage, logicalService, logicalTable, logicalCards, targetDialog, providerPage, providerModels] =
    await Promise.all([
      readSource("src/pages/logical-model/LogicalModelPage.vue"),
      readSource("src/services/logicalModels.ts"),
      readSource("src/pages/logical-model/components/LogicalModelTable.vue"),
      readSource("src/pages/logical-model/components/LogicalModelCards.vue"),
      readSource("src/components/lifecycle/LogicalTargetSwitchDialog.vue"),
      readSource("src/pages/provider/ProviderPage.vue"),
      readSource("src/pages/provider-edit/components/ProviderModelList.vue"),
    ]);

  assert.match(logicalPage, /previewCurrentLogicalModelTargetSwitch/);
  assert.match(logicalPage, /applyPreviewedLogicalModelTargetSwitch/);
  assert.match(logicalService, /const current = await getLogicalModel\(id\)/);
  assert.match(logicalService, /expectedTargetSwitchRevision\(preview, id\)/);
  assert.match(logicalPage, /previewLogicalModelDeletion/);
  assert.match(logicalPage, /applyLogicalModelDeletion/);
  assert.match(logicalPage, /LifecycleImpactDialog/);
  assert.match(logicalTable, /emit\('switch'|\$emit\('switch'/);
  assert.match(logicalTable, /emit\('delete'|\$emit\('delete'/);
  assert.match(logicalCards, /emit\('switch'|\$emit\('switch'/);
  assert.match(logicalCards, /emit\('delete'|\$emit\('delete'/);
  assert.match(targetDialog, /model_kind === props\.detail/);
  assert.match(targetDialog, /providerState/);
  assert.doesNotMatch(targetDialog, /availability|suffix/i);

  assert.match(providerPage, /LifecycleImpactDialog/);
  assert.match(providerModels, /previewModelDeletion/);
  assert.match(providerModels, /applyModelDeletion/);
  assert.match(providerModels, /onCommitted: reconcileCommittedDelete/);
});

test("lifecycle operator copy is bilingual and names conflict recovery semantics", async () => {
  const [en, zh] = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);

  for (const messages of [en, zh]) {
    assert.ok(messages.lifecycle.quickPublish.created);
    assert.ok(messages.lifecycle.quickPublish.unchanged);
    assert.ok(messages.lifecycle.switch.disabledBindingHelp);
    assert.ok(messages.lifecycle.deleteLogical.description);
    assert.ok(messages.lifecycle.deleteModel.description);
    assert.ok(messages.lifecycle.deleteProvider.description);
    assert.ok(messages.lifecycle.staleDescription);
    assert.ok(messages.lifecycle.committedDescription);
    assert.ok(messages.lifecycle.appliedRefreshDescription);
    assert.ok(messages.modelEditPage.directAccessHelp);
  }
});
