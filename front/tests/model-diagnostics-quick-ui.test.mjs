import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import {
  LatestDiagnosticTargetBindings,
  diagnosticPlanTargetId,
} from "../src/pages/provider-edit/composables/diagnosticTargetBindings.ts";
import { quickDiagnosticNeedsDialog } from "../src/pages/provider-edit/composables/diagnosticViewModel.ts";

const ROOT = new URL("../", import.meta.url);
const source = (path) => readFile(new URL(path, ROOT), "utf8");

test("single diagnostics start directly when no choice is needed; bulk and ambiguous choices open the dialog", () => {
  assert.equal(quickDiagnosticNeedsDialog("MODEL_QUICK", false, 0, false, 0), false);
  assert.equal(quickDiagnosticNeedsDialog("MODEL_QUICK", false, 0, true, 1), false);
  assert.equal(quickDiagnosticNeedsDialog("MODEL_QUICK", false, 0, true, 2), true);
  assert.equal(quickDiagnosticNeedsDialog("CREDENTIAL_QUICK", true, 1, false, 0), false);
  assert.equal(quickDiagnosticNeedsDialog("CREDENTIAL_QUICK", true, 2, false, 0), true);
  assert.equal(quickDiagnosticNeedsDialog("ALL_MODELS", false, 0, false, 0), true);
  assert.equal(quickDiagnosticNeedsDialog("ALL_CREDENTIALS", true, 1, false, 0), true);
});

test("model and credential desktop/mobile views share stable-id diagnostic controls", async () => {
  const [models, credentials, status] = await Promise.all([
    source("src/pages/provider-edit/components/ProviderModelList.vue"),
    source("src/pages/provider-edit/components/ProviderCredentialList.vue"),
    source("src/pages/provider-edit/components/DiagnosticStatusButton.vue"),
  ]);
  assert.match(models, /diagnosticStates\[model\.id/);
  assert.match(credentials, /diagnosticStates\[keyItem\.id/);
  assert.equal((models.match(/<DiagnosticStatusButton/g) ?? []).length, 2);
  assert.equal((credentials.match(/<DiagnosticStatusButton/g) ?? []).length, 2);
  assert.match(status, /PopoverAnchor as-child/);
  assert.match(status, /@click="emit\('run'\)"/);
  assert.doesNotMatch(status, /<Button[^>]*@click="emit\('run'\)"[^>]*>\s*\{\{/);
  assert.match(status, /aria-label="label"/);
  for (const state of ["unchecked", "queued", "checking", "success", "error", "skipped"]) {
    assert.match(status, new RegExp(state));
  }
});

test("model library keeps quick and advanced diagnostics on the list page", async () => {
  const [page, table, cards] = await Promise.all([
    source("src/pages/model/ModelPage.vue"),
    source("src/pages/model/components/ModelTable.vue"),
    source("src/pages/model/components/ModelCards.vue"),
  ]);
  assert.match(page, /useLibraryModelDiagnostics/);
  assert.match(page, /<ProviderDiagnosticDialog/);
  assert.match(page, /<ProviderQuickDiagnosticDialog/);
  assert.doesNotMatch(page, /name: RouteName.ProviderEdit/);
  assert.match(table, /<DiagnosticStatusButton/);
  assert.match(cards, /<DiagnosticStatusButton/);
});

test("quick and bulk diagnostics use preview then prepare with page-scoped selections", async () => {
  const [page, runner, dialog] = await Promise.all([
    source("src/pages/provider-edit/composables/useProviderDiagnostics.ts"),
    source("src/pages/provider-edit/composables/useModelDiagnostics.ts"),
    source("src/pages/provider-edit/components/ProviderQuickDiagnosticDialog.vue"),
  ]);
  for (const entry of ["MODEL_QUICK", "ALL_MODELS", "CREDENTIAL_QUICK", "ALL_CREDENTIALS"]) {
    assert.match(page, new RegExp(entry));
  }
  assert.match(page, /referenceModelId = ref/);
  assert.match(page, /hostModelId = ref/);
  assert.match(page, /quickNeedsHostModel/);
  assert.match(page, /capabilities\.includes\("HOSTED_IMAGE_TOOL"\)/);
  assert.match(page, /candidates\.length === 1[\s\S]*hostModelId\.value = candidates\[0\]\.value/);
  assert.match(page, /model\.is_enabled[\s\S]*status: "skipped"/);
  assert.match(page, /credential\.is_enabled[\s\S]*status: "skipped"/);
  assert.match(runner, /intent: "PREVIEW"/);
  assert.match(runner, /intent: "PREPARE"/);
  assert.match(runner, /preview_fingerprint: preview\.fingerprint/);
  assert.match(runner, /options\.preview \?\?/);
  assert.match(runner, /const isRunning = computed\(\(\) => activeRunCount\.value > 0\)/);
  assert.match(runner, /return \{ itemStates, isRunning,/);
  assert.match(runner, /onBeforeUnmount\(dispose\)/);
  assert.match(page, /\{ preview, onPrepared:/);
  assert.match(page, /if \(!diagnostics\.isRunning\.value\) return true/);
  assert.match(page, /beforeUnload[\s\S]*diagnostics\.isRunning\.value/);
  assert.match(dialog, /v-if="needsHostModel"/);
  assert.match(dialog, /preview\.max_requests/);
  assert.match(dialog, /preview\.involved_images/);
});

test("bulk completion emits one summary and formal diagnostics do not reuse the legacy check route", async () => {
  const [page, service] = await Promise.all([
    source("src/pages/provider-edit/composables/useProviderDiagnostics.ts"),
    source("src/services/modelDiagnostics.ts"),
  ]);
  assert.equal((page.match(/batchSummary/g) ?? []).length, 1);
  assert.doesNotMatch(page, /checkProviderConnection|useProviderCheck\(/);
  assert.match(service, /\/diagnostics\/plan/);
  assert.match(service, /\/diagnostics\/execute/);
});

test("hosted-tool rows use the selected tool target and newer groups supersede older row bindings", () => {
  const hostedItem = {
    case_id: "HOSTED_IMAGE_TOOL",
    model_id: 10,
    model_version_id: 100,
    model_name: "host",
    hosted_tool_model_id: 20,
    hosted_tool_model_version_id: 200,
    provider_credential_id: 30,
    api: { channel_type: "CLIPROXYAPI", api_id: "responses" },
    executable: true,
    max_requests: 1,
    involved_images: 1,
  };
  assert.equal(diagnosticPlanTargetId(hostedItem, "MODEL_QUICK"), 20);
  assert.equal(diagnosticPlanTargetId(hostedItem, "CREDENTIAL_QUICK"), 30);

  const bindings = new LatestDiagnosticTargetBindings();
  bindings.bind("quick-old:item", { kind: "model", id: 20, api: "responses", credential: "old" });
  bindings.bind("bulk:item", { kind: "model", id: 20, api: "responses", credential: "bulk" });
  bindings.bind("quick-new:item", { kind: "model", id: 20, api: "responses", credential: "new" });
  assert.equal(bindings.current("quick-old:item"), undefined);
  assert.equal(bindings.current("bulk:item"), undefined);
  assert.equal(bindings.current("quick-new:item")?.credential, "new");
});

test("the edit page uses the shared saved-target orchestrator and retains its dialogs",async()=>{
 const page=await source("src/pages/provider-edit/ProviderEditPage.vue");
 assert.match(page,/useProviderDiagnostics\(editingData/);
 assert.match(page,/<ProviderQuickDiagnosticDialog/);assert.match(page,/<ProviderDiagnosticDialog/);
 assert.doesNotMatch(page,/new DiagnosticRunner|prepareAndStart\(|planModelDiagnostics\(/);
 const targets=await source("src/pages/provider-edit/composables/providerDiagnosticTargets.ts");assert.doesNotMatch(targets,/EditingProviderData|v-model|api_key:/);
});

test("detail diagnostics share the orchestrator and full saved targets rather than the 50-row slice",async()=>{
 const detail=await source("src/pages/provider-detail/ProviderDetailPage.vue");
 assert.match(detail,/useProviderDiagnostics\(targets, \{ onSettled: balances.markStale \}/);
 for(const action of ['openModelQuick','openCredentialQuick','openAllModels','openAllCredentials','openAdvanced'])assert.match(detail,new RegExp(action));
 assert.match(detail,/:models="detail.models"/);assert.match(detail,/:credentials="detail.provider_credentials"/);
 assert.match(detail,/<ProviderDiagnosticDialog/);assert.match(detail,/<ProviderQuickDiagnosticDialog/);
 assert.doesNotMatch(detail,/new DiagnosticRunner|prepareAndStart\(|planModelDiagnostics\(|queryBalances.*onSettled/);
});
