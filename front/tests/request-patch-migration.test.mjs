import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);

async function readSource(path) {
  return readFile(new URL(path, ROOT), "utf8");
}

async function readMessages(locale) {
  const source = await readSource(`src/i18n/locales/${locale}/messages.json`);
  return JSON.parse(source);
}

test("legacy custom fields and global Request Patch products are absent", async () => {
  const [routerSource, navSource, providerEditSource, modelEditSource] = await Promise.all([
    readSource("src/router/index.ts"),
    readSource("src/router/nav-items.ts"),
    readSource("src/pages/provider-edit/ProviderEditPage.vue"),
    readSource("src/pages/model-edit/ModelEditPage.vue"),
  ]);

  assert.equal(routerSource.includes("custom_fields"), false);
  assert.equal(navSource.includes("/custom_fields"), false);
  assert.match(providerEditSource, /ProviderRequestPatchPanel/);
  assert.doesNotMatch(providerEditSource, /ProviderSourceList|source_id|sources/);
  assert.match(modelEditSource, /ModelRequestPatchPanel/);
  assert.equal(providerEditSource.includes("ReasoningConfigPanel"), false);
  assert.equal(modelEditSource.includes("ReasoningConfigPanel"), false);
  assert.equal(providerEditSource.includes("RuntimeFeatureConfigPanel"), false);
  assert.equal(modelEditSource.includes("RuntimeFeatureConfigPanel"), false);
});

test("Provider and Model Request Patch services expose contract-scoped governed mutations", async () => {
  const [serviceSource, typesSource, managerSource, modelPanelSource] = await Promise.all([
    readSource("src/services/requestPatch.ts"),
    readSource("src/services/types/requestPatch.ts"),
    readSource("src/components/request-patch/RequestPatchVariantManager.vue"),
    readSource("src/pages/model-edit/components/ModelRequestPatchPanel.vue"),
  ]);

  assert.match(serviceSource, /listProviderRequestPatchVariants/);
  assert.match(serviceSource, /listModelRequestPatchVariants/);
  assert.match(serviceSource, /previewProviderRequestPatchMutation/);
  assert.match(serviceSource, /applyProviderRequestPatchMutation/);
  assert.match(serviceSource, /previewModelRequestPatchMutation/);
  assert.match(serviceSource, /applyModelRequestPatchMutation/);
  assert.match(serviceSource, /providerBase\(providerId\)\}\/explain/);
  assert.doesNotMatch(serviceSource, /sources|request_patch/);
  assert.equal(serviceSource.includes("reasoning_config"), false);
  assert.match(typesSource, /provider_id: number;/);
  assert.match(typesSource, /request_contract: ApiRequestContractId;/);
  assert.match(typesSource, /current_version_id: number;/);
  assert.match(typesSource, /current_suffix: string \| null;/);
  assert.match(typesSource, /revision: number;/);
  assert.match(typesSource, /version_id: number;/);
  assert.match(typesSource, /ordinal: number;/);
  assert.doesNotMatch(typesSource, /expected_revision|source_id|SourceBase|SourceSuffix/);
  assert.doesNotMatch(typesSource, /source_rule_id: number|effective_rule_id: number/);
  assert.match(typesSource, /export interface RequestPatchVariantInput/);
  assert.match(typesSource, /"CREATE" \| "REPLACE" \| "DELETE"/);
  assert.match(typesSource, /\{ operation: "DELETE"; variant_id: number \};/);
  assert.doesNotMatch(
    typesSource,
    /operation: "DELETE"; variant_id: number; expected_revision: number \};\n\nexport type RequestPatchMutationApplyPayload/,
  );
  assert.equal(typesSource.includes("RequestPatchScopeKind"), false);
  assert.match(managerSource, /RequestPatchVariantEditor/);
  assert.match(managerSource, /supportedContracts/);
  assert.match(managerSource, /applicability_violations/);
  assert.match(managerSource, /accepted\.state_fingerprint/);
  assert.match(managerSource, /@repreview="publicNameMutation\.repreview"/);
  assert.match(managerSource, /md:|sm:|lg:/);
  assert.doesNotMatch(managerSource, /sourceId|source_id|UpstreamSource/);
  assert.match(modelPanelSource, /RequestPatchVariantManager/);
  assert.match(modelPanelSource, /:model-id="modelId"/);
});

test("reasoning and runtime repair configuration modules are removed", async () => {
  const [indexSource, dynamicCandidates, enMessages, zhMessages] = await Promise.all([
    readSource("src/services/types/index.ts"),
    readSource("src/i18n/dynamic-key-candidates.ts"),
    readMessages("en"),
    readMessages("zh"),
  ]);

  assert.equal(indexSource.includes("runtimeFeatureConfig"), false);
  assert.equal(dynamicCandidates.includes("ReasoningConfigPanel"), false);
  assert.equal(dynamicCandidates.includes("RuntimeFeatureConfigPanel"), false);
  assert.equal("reasoningConfigPanel" in enMessages, false);
  assert.equal("runtimeFeatureConfigPanel" in enMessages, false);
  assert.equal("reasoningConfigPanel" in zhMessages, false);
  assert.equal("runtimeFeatureConfigPanel" in zhMessages, false);
  assert.ok("requestPatchVariant" in enMessages);
  assert.ok("requestPatchVariant" in zhMessages);
});
