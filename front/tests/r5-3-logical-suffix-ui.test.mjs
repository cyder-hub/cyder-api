import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("Logical public-name report and rename use the dedicated governed APIs", async () => {
  const [service, page, form, types, rename, registry, quickPublish] = await Promise.all([
    readSource("src/services/logicalModels.ts"),
    readSource("src/pages/logical-model/LogicalModelPage.vue"),
    readSource("src/pages/logical-model/composables/logicalModelForm.ts"),
    readSource("src/services/types/logicalModels.ts"),
    readSource("src/pages/logical-model/components/LogicalModelRenameDialog.vue"),
    readSource("src/pages/logical-model/components/LogicalPublicNameRegistryPanel.vue"),
    readSource("src/pages/provider-edit/components/ProviderModelList.vue"),
  ]);

  assert.match(service, /public-name-registry/);
  assert.match(service, /rename\/preview/);
  assert.match(service, /rename\/apply/);
  assert.doesNotMatch(page, /LogicalPublicNameRegistryPanel/);
  assert.match(page, /CatalogViewTabs/);
  assert.match(page, /LogicalModelRenameDialog/);
  assert.match(page, /usePublicNameDialog/);
  assert.match(form, /return \{\s+\.\.\.common,\s+expected_revision: draft\.expected_revision/);
  assert.match(types, /interface UpdateLogicalModelPayload \{[\s\S]*expected_revision: number;[\s\S]*\}/);
  assert.doesNotMatch(
    types.match(/interface UpdateLogicalModelPayload \{[\s\S]*?\n\}/)?.[0] ?? "",
    /name:/,
  );
  assert.match(rename, /@submit\.prevent/);
  assert.match(rename, /input\.value\?\.focus\(\)/);
  assert.match(rename, /isDesktop|sm:max-w-lg|sm:flex-row/);
  assert.match(registry, /report\.families/);
  assert.match(registry, /entry\.provenance/);
  assert.match(registry, /diagnostic\.key\.source_ids/);
  assert.doesNotMatch(registry, /diagnostic\.reason|JSON\.stringify|value_json/);
  assert.match(quickPublish, /publicNameConflict\.owners/);
  assert.match(quickPublish, /owner\.base_name/);
});

test("shared impact dialog is responsive, safe, and enforces re-preview", async () => {
  const [dialog, state, publicState] = await Promise.all([
    readSource("src/components/lifecycle/PublicNameImpactDialog.vue"),
    readSource("src/composables/useLifecycleMutation.ts"),
    readSource("src/composables/usePublicNameDialog.ts"),
  ]);

  assert.match(dialog, /max-h-\[92dvh\]/);
  assert.match(dialog, /overflow-y-auto/);
  assert.match(dialog, /sm:max-w-3xl/);
  assert.match(dialog, /flex-col gap-2[^\n]*sm:flex-row/);
  assert.match(dialog, /phase !== 'READY'/);
  assert.match(dialog, /phase === 'STALE' \|\| phase === 'FAILED'/);
  assert.match(dialog, /removed_entries/);
  assert.match(dialog, /entry\.base_name/);
  assert.match(dialog, /entry\.suffix/);
  assert.match(dialog, /entry\.provenance/);
  assert.match(dialog, /diagnostic\.key\.source_ids/);
  assert.doesNotMatch(dialog, /diagnostic\.reason|JSON\.stringify|value_json|api_key|credential/i);
  assert.match(state, /phase\.value = "STALE"/);
  assert.match(state, /phase\.value = "COMMITTED"/);
  assert.match(state, /const acceptedPreview = preview\.value/);
  assert.match(publicState, /useLifecycleMutation/);
  assert.match(publicState, /mutation\.applyPreview/);
});

test("Source Config, Source deletion, and Patch mutations have no legacy bypass", async () => {
  const [modelService, providerService, patchService, modelEdit, providerSources, patchManager, patchTypes] =
    await Promise.all([
      readSource("src/services/models.ts"),
      readSource("src/services/providers.ts"),
      readSource("src/services/requestPatch.ts"),
      readSource("src/pages/model-edit/composables/useModelEdit.ts"),
      readSource("src/pages/provider-edit/composables/useProviderSources.ts"),
      readSource("src/components/request-patch/RequestPatchVariantManager.vue"),
      readSource("src/services/types/requestPatch.ts"),
    ]);

  assert.match(modelService, /source-config\/preview/);
  assert.match(modelService, /source-config\/apply/);
  assert.doesNotMatch(modelService, /request\.put\(`\/ai\/manager\/api\/model\/\$\{id\}\/source-config/);
  assert.match(modelEdit, /classifyPublicNameImpact/);
  assert.match(modelEdit, /classification === "DESTRUCTIVE"/);
  assert.match(modelEdit, /state_fingerprint: accepted\.state_fingerprint/);

  assert.match(providerService, /deletion\/preview/);
  assert.match(providerService, /deletion\/apply/);
  assert.doesNotMatch(providerService, /request\.delete\([\s\S]{0,120}\/sources\/\$\{sourceId\}/);
  assert.match(providerSources, /deletePreviewInvalid/);
  assert.match(providerSources, /state_fingerprint: preview\.state_fingerprint/);
  assert.doesNotMatch(providerSources, /applyProviderSourceDeletion[\s\S]{0,200}catch[\s\S]{0,200}delete/i);

  assert.match(patchService, /request_patch\/preview/);
  assert.match(patchService, /request_patch\/apply/);
  assert.doesNotMatch(patchService, /requestPatch\/variants|request_patch\/variants/);
  assert.match(patchManager, /previewSourceRequestPatchMutation/);
  assert.match(patchManager, /applySourceRequestPatchMutation/);
  assert.match(patchManager, /preview\.classification === "DESTRUCTIVE"/);
  assert.match(patchTypes, /"CREATE" \| "REPLACE" \| "DELETE"/);
  assert.match(patchTypes, /"FAMILY_UNCHANGED"[\s\S]*"PURE_ADDITION"[\s\S]*"DESTRUCTIVE"/);
});

test("new operator copy exists in both locales", async () => {
  const [en, zh] = await Promise.all([
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);

  for (const messages of [en, zh]) {
    assert.ok(messages.publicNameImpact.classification.FAMILY_UNCHANGED);
    assert.ok(messages.publicNameImpact.classification.PURE_ADDITION);
    assert.ok(messages.publicNameImpact.classification.DESTRUCTIVE);
    assert.ok(messages.logicalModelPage.registry.title);
    assert.ok(messages.logicalModelPage.rename.title);
    assert.ok(messages.lifecycle.quickPublish.publicNameConflict);
    assert.ok(messages.modelSourceConfig.impact.title);
    assert.ok(messages.requestPatchVariant.impact.title);
    assert.ok(messages.providerEditPage.sources.deletePreviewInvalid);
  }
});
