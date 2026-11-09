import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildRequestPatchVariantPayload,
  variantEditorStateFromAggregate,
} from "../src/utils/requestPatch.ts";

const ROOT = new URL("../", import.meta.url);
const read = (path) => readFile(new URL(path, ROOT), "utf8");

function aggregate(overrides = {}) {
  return {
    variant: {
      id: 44,
      provider_id: 7,
      request_contract: "RESPONSES",
      model_id: 9,
      current_version_id: 440,
      current_suffix: "reasoning",
      revision: 6,
      is_enabled: true,
      expose_in_models: false,
      applicability: "UNSUPPORTED_REQUEST_CONTRACT",
      parameter_violations: [],
      deleted_at: null,
      created_at: 1,
      updated_at: 2,
      ...overrides,
    },
    rules: [{
      version_id: 440,
      ordinal: 1,
      placement: "BODY",
      target: "/reasoning/effort",
      operation: "SET",
      value_json: '"high"',
      description: "keep across channel switches",
    }],
  };
}

test("unsupported channel state preserves scope, enabled flag, suffix, and original rules", () => {
  const stored = aggregate();
  const state = variantEditorStateFromAggregate(stored);
  assert.equal(stored.variant.current_version_id, 440);
  assert.equal(stored.variant.applicability, "UNSUPPORTED_REQUEST_CONTRACT");
  assert.deepEqual(state, {
    provider_id: 7,
    request_contract: "RESPONSES",
    model_id: 9,
    suffix: "reasoning",
    enabled: true,
    expose_in_models: false,
    rules: [{
      placement: "BODY",
      target: "/reasoning/effort",
      operation: "SET",
      value_json_text: '"high"',
      description: "keep across channel switches",
    }],
  });
  assert.deepEqual(buildRequestPatchVariantPayload(state).payload, {
    provider_id: 7,
    request_contract: "RESPONSES",
    model_id: 9,
    suffix: "reasoning",
    enabled: true,
    expose_in_models: false,
    rules: [{
      placement: "BODY",
      target: "/reasoning/effort",
      operation: "SET",
      value_json: "high",
      description: "keep across channel switches",
    }],
  });
});

test("disabled zero-rule Model Variant remains an explicit tombstone", () => {
  const stored = aggregate({ is_enabled: false, current_suffix: "hidden" });
  stored.rules = [];
  const state = variantEditorStateFromAggregate(stored);
  assert.equal(state.enabled, false);
  assert.equal(state.suffix, "hidden");
  assert.deepEqual(state.rules, []);
});

test("UI retains exact contracts and saves native configurations without a preview handshake", async () => {
  const [manager, editor, service, types, publicNames, providerPage, modelPage, sheet] = await Promise.all([
    read("src/components/request-patch/RequestPatchVariantManager.vue"),
    read("src/components/request-patch/RequestPatchVariantEditor.vue"),
    read("src/services/requestPatch.ts"),
    read("src/services/types/requestPatch.ts"),
    read("src/services/types/publicNames.ts"),
    read("src/pages/provider-edit/ProviderEditPage.vue"),
    read("src/pages/model-edit/ModelEditPage.vue"),
    read("src/pages/model-edit/components/ModelEditSheet.vue"),
  ]);

  assert.match(manager, /contracts\.add\(item\.variant\.request_contract\)/);
  assert.match(manager, /applicability_violations/);
  assert.match(manager, /layer\.enabled/);
  assert.match(manager, /contractDormantDescription/);
  assert.match(manager, /reservedNotExposed/);
  assert.match(manager, /supportedPatchContracts/);
  assert.match(manager, /replaceModelRequestPatchVariant/);
  assert.match(manager, /deleteProviderRequestPatchVariant/);
  assert.doesNotMatch(manager + editor + service, /state_fingerprint|previewMutation|PublicNameImpactDialog|\/apply|\/preview/);
  assert.doesNotMatch(manager, /translate|copy.*contract|source_id|UpstreamSource/i);
  assert.match(editor, /requestContract/);
  assert.match(editor, /provider_id: props\.providerId/);
  assert.match(service, /request-patches/);
  assert.doesNotMatch(service, /sources|request_patch/);
  assert.doesNotMatch(types, /contract_version|state_fingerprint|MutationPreview|historical_snapshot/);
  assert.doesNotMatch(types, /expected_revision|source_id|SourceBase|SourceSuffix/);
  assert.match(publicNames, /LogicalPublicNameRegistry/);
  assert.doesNotMatch(publicNames, /PUBLIC_NAME_CONTRACT_VERSION|LogicalPublicNameImpact/);
  assert.match(publicNames, /provider_id: number/);
  assert.match(publicNames, /request_contract: ApiRequestContractId/);
  assert.doesNotMatch(publicNames, /\bsource_id|declared_source|affected_source|MODEL_SOURCE/);
  assert.match(providerPage, /ProviderRequestPatchPanel/);
  assert.match(modelPage, /ModelRequestPatchPanel/);
  assert.match(sheet, /ModelRequestPatchPanel/);
  for (const source of [manager, editor, providerPage, sheet]) {
    assert.match(source, /sm:|md:|lg:/);
  }
});
