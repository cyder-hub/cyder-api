import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { aggregateProviderRuntimeLevels } from "../src/pages/provider/composables/providerRuntimeAggregation.ts";
import {
  buildRecordListParams,
  parseRecordRouteState,
} from "../src/pages/record/composables/useRecordQuery.ts";

const ROOT = new URL("../", import.meta.url);

const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("provider checks use one dialog, enabled automatic candidates, and impact previews", async () => {
  const [page, check, model, key, source, service, dialog, impact, sourceState] = await Promise.all([
    readSource("src/pages/provider-edit/ProviderEditPage.vue"),
    readSource("src/pages/provider-edit/composables/useProviderCheck.ts"),
    readSource("src/pages/provider-edit/components/ProviderModelList.vue"),
    readSource("src/pages/provider-edit/components/ProviderCredentialList.vue"),
    readSource("src/pages/provider-edit/components/ProviderSourceList.vue"),
    readSource("src/services/providers.ts"),
    readSource("src/pages/provider-edit/components/ProviderCheckDialog.vue"),
    readSource("src/pages/provider-edit/composables/sourceImpactViewModel.ts"),
    readSource("src/pages/provider-edit/composables/useProviderSources.ts"),
  ]);

  assert.match(page, /ProviderCheckDialog/);
  assert.match(page, /@check-source="handleSourceCheck"/);
  assert.doesNotMatch(page, /ProviderSourceSelector|checkBatch/);

  assert.match(check, /resolveAutomaticSource/);
  assert.match(check, /buildEnabledSourceOptions/);
  assert.match(check, /buildEnabledApiKeyOptions/);
  assert.doesNotMatch(check, /performBatch|selectedSourceId|sourceRequiredForCheck/);
  assert.match(check, /kind === "source"[\s\S]*indexOrId/);
  assert.match(check, /targetModelIndex\.value = kind === "model" \? indexOrId : null/);
  assert.match(check, /targetApiKeyIndex\.value = kind === "apiKey" \? indexOrId : null/);

  assert.doesNotMatch(model, /remote|batch|checkBatch/i);
  assert.doesNotMatch(key, /sourceId|checkBatch/);
  assert.match(source, /emit\('checkSource', source\.id\)/);

  assert.match(service, /\/provider\/\$\{providerId\}\/sources\/\$\{sourceId\}\/check/);
  assert.match(service, /\/provider\/\$\{providerId\}\/sources\/\$\{sourceId\}\/model-impact/);
  assert.doesNotMatch(service, /remote_models/);
  assert.doesNotMatch(service, /\/provider\/\$\{providerId\}\/check/);
  assert.match(dialog, /providerEditPage\.checkDialog\.description/);
  assert.match(impact, /summarizeSourceImpact/);
  assert.match(sourceState, /confirmSourceAction/);
  for (const action of ["DISABLE", "SET_DEFAULT", "UNSET_DEFAULT"]) {
    assert.match(sourceState, new RegExp(`"${action}"`));
  }
  assert.match(sourceState, /previewProviderSourceDeletion/);
  assert.match(sourceState, /applyProviderSourceDeletion/);
  assert.match(sourceState, /deletePreviewInvalid/);
  assert.match(sourceState, /impactUnavailable/);
});

test("Provider Credential rows and Record Detail show masked names without durable IDs", async () => {
  const [keys, detail] = await Promise.all([
    readSource("src/pages/provider-edit/components/ProviderCredentialList.vue"),
    readSource("src/pages/record/components/RecordOverviewPanel.vue"),
  ]);

  assert.match(keys, /keyItem\.id/);
  assert.doesNotMatch(keys, /providerEditPage\.credentials\.keyId/);
  assert.match(keys, /font-mono/);
  assert.doesNotMatch(detail, /provider_credential|providerCredentialId|providerCredentialMask/);
});

test("credential secrets are opaque text while dialog cleanup and reveal governance remain", async () => {
  const [form, key, secretState, security] = await Promise.all([
    readSource("src/pages/provider-edit/components/ProviderBaseInfoForm.vue"),
    readSource("src/pages/provider-edit/components/ProviderCredentialList.vue"),
    readSource("src/pages/provider-edit/composables/useProviderCredentialSecretState.ts"),
    readSource("tests/sensitive-command-totp.test.mjs"),
  ]);

  assert.match(form, /v-model="quickStart\.api_key"[\s\S]*type="password"/);
  assert.match(key, /v-model="secretInput"[\s\S]*type="password"/);
  assert.match(key, /:model-value="revealedSecret\.api_key"/);
  assert.doesNotMatch(key, /:value="revealedSecret\.api_key"/);
  assert.doesNotMatch(form, /vertexPlaceholder|vertexHelp/);
  assert.doesNotMatch(key, /isVertex|vertexInvalid|JSON\.parse/);
  assert.match(secretState, /clearDialog/);
  assert.match(security, /ProviderCredentialList\.vue/);
  assert.doesNotMatch(key, /replaceProviderCredential|openReplace|\/replace/);
  assert.match(security, /runWithSecretGovernanceReauth/);
});

test("runtime and dashboard expose Provider and Source counts without provider-row collisions", async () => {
  const [runtimePage, runtimeTable, runtimeCards, dashboard] = await Promise.all([
    readSource("src/pages/provider-runtime/ProviderRuntimePage.vue"),
    readSource("src/pages/provider-runtime/components/ProviderRuntimeTable.vue"),
    readSource("src/pages/provider-runtime/components/ProviderRuntimeCards.vue"),
    readSource("src/pages/dashboard/composables/useDashboardData.ts"),
  ]);

  assert.match(runtimePage, /total_source_count/);
  assert.match(runtimePage, /enabled_source_count/);
  assert.match(runtimeTable, /:key="item\.source_id"/);
  assert.match(runtimeCards, /:key="item\.source_id"/);
  assert.doesNotMatch(runtimeTable, /\$\{item\.provider_id\}:\$\{item\.source_id\}/);
  assert.match(dashboard, /total_source_count/);
  assert.match(dashboard, /enabled_source_count/);
});

test("runtime provider badges aggregate the worst Source state instead of overwriting it", () => {
  assert.deepEqual(
    aggregateProviderRuntimeLevels([
      { provider_id: 7, runtime_level: "healthy" },
      { provider_id: 7, runtime_level: "degraded" },
      { provider_id: 8, runtime_level: "degraded" },
      { provider_id: 8, runtime_level: "healthy" },
    ]),
    { 7: "degraded", 8: "degraded" },
  );
});

test("retired Source deep links remain selectable in the historical record filter", () => {
  const parsed = parseRecordRouteState({ source_id: "999" });
  assert.equal(parsed.filters.source_id, "999");
  assert.equal(buildRecordListParams(parsed.filters).source_id, 999);
});

test("Source editing embeds Source-bound Request Patch management", async () => {
  const panel = await readSource("src/pages/provider-edit/components/ProviderSourceList.vue");
  assert.match(panel, /RequestPatchVariantManager/);
  assert.match(panel, /:source-id="editingSourceId"/);
  assert.doesNotMatch(panel, /emit\('requestPatch'/);
});

test("Source mutations reconcile direct failures and governed deletion commits", async () => {
  const [sources, sourceList] = await Promise.all([
    readSource("src/pages/provider-edit/composables/useProviderSources.ts"),
    readSource("src/pages/provider-edit/components/ProviderSourceList.vue"),
  ]);
  assert.match(sources, /const recoverAfterMutationFailure = \(\) => refreshSources\(\)\.catch/);
  assert.equal((sources.match(/await recoverAfterMutationFailure\(\)/g) || []).length, 2);
  assert.match(sources, /usePublicNameDialog\(refreshSources\)/);
  assert.match(sources, /onCommitted/);
  assert.match(sourceList, /sourceDeletionMutation\.mutation\.committedRuntimeFailure/);
  assert.match(sourceList, /getProviderRuntimeSnapshot/);
  assert.match(sourceList, /sourceRuntime\(source\.id\)/);
  assert.doesNotMatch(sourceList, /circuitUnavailable/);
});
