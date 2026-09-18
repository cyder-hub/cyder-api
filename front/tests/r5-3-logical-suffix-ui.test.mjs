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
  assert.match(registry, /diagnostic\.key\.provider_ids/);
  assert.match(registry, /declared_request_contracts/);
  assert.match(registry, /item\.request_contract/);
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
  assert.match(dialog, /diagnostic\.key\.provider_ids/);
  assert.match(dialog, /item\.request_contract/);
  assert.doesNotMatch(dialog, /diagnostic\.reason|JSON\.stringify|value_json|api_key|credential/i);
  assert.match(state, /phase\.value = "STALE"/);
  assert.match(state, /phase\.value = "COMMITTED"/);
  assert.match(state, /const acceptedPreview = preview\.value/);
  assert.match(publicState, /useLifecycleMutation/);
  assert.match(publicState, /mutation\.applyPreview/);
});

test("Provider/request-contract Patch mutations have no Source or stale-fingerprint bypass", async () => {
  const [modelService, providerService, patchService, modelEdit, patchManager, patchTypes] =
    await Promise.all([
      readSource("src/services/models.ts"),
      readSource("src/services/providers.ts"),
      readSource("src/services/requestPatch.ts"),
      readSource("src/pages/model-edit/composables/useModelEdit.ts"),
      readSource("src/components/request-patch/RequestPatchVariantManager.vue"),
      readSource("src/services/types/requestPatch.ts"),
    ]);

  assert.doesNotMatch(modelService, /source-config|sources/);
  assert.doesNotMatch(modelEdit, /sourceConfig|UpstreamSource/);

  assert.match(providerService, /deletion\/preview/);
  assert.match(providerService, /deletion\/apply/);
  assert.doesNotMatch(providerService, /\/sources\//);

  assert.match(patchService, /providerBase\(providerId\)\}\/preview/);
  assert.match(patchService, /modelBase\(providerId, modelId\)\}\/apply/);
  assert.doesNotMatch(patchService, /sources|request_patch/);
  assert.match(patchManager, /previewProviderRequestPatchMutation/);
  assert.match(patchManager, /applyModelRequestPatchMutation/);
  assert.match(patchManager, /preview\.classification === "DESTRUCTIVE"/);
  assert.match(patchManager, /state_fingerprint: preview\.state_fingerprint/);
  assert.match(patchManager, /accepted\.state_fingerprint/);
  assert.match(patchManager, /@repreview="publicNameMutation\.repreview"/);
  assert.match(patchTypes, /"CREATE" \| "REPLACE" \| "DELETE"/);
  assert.match(patchTypes, /"FAMILY_UNCHANGED"[\s\S]*"PURE_ADDITION"[\s\S]*"DESTRUCTIVE"/);
  assert.match(patchTypes, /request_contract: ApiRequestContractId/);
  assert.doesNotMatch(patchTypes, /source_id|SourceBase|SourceSuffix|expected_revision/);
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
    assert.ok(messages.requestPatchVariant.impact.title);
    assert.ok(messages.requestPatchVariant.contracts.RESPONSES);
    assert.ok(messages.requestPatchVariant.applicability.UNSUPPORTED_REQUEST_CONTRACT);
    assert.ok(messages.providerEditPage.tabs.patch);
  }
});
