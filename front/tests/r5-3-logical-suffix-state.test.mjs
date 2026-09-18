import test from "node:test";
import assert from "node:assert/strict";

import { normalizeLifecycleError } from "../src/composables/lifecycleErrors.ts";
import {
  classifyPublicNameImpact,
  publicNameDiagnosticIdentity,
  summarizePublicNameImpact,
} from "../src/composables/publicNameImpactViewModel.ts";

function entry(publicName, suffix = null) {
  return {
    public_name: publicName,
    logical_model_id: 41,
    base_name: "stable-chat",
    suffix,
    provenance: suffix
      ? [{ provider_id: 7, request_contract: "RESPONSES", variant_id: 19, kind: "provider_suffix" }]
      : [],
  };
}

function impact({ added = [], removed = [], retained = [entry("stable-chat")] } = {}) {
  return {
    contract_version: 2,
    operation: "PATCH_VARIANT_UPDATE",
    root: {
      kind: "PATCH_VARIANT",
      id: 19,
      affected_logical_model_ids: [41],
      affected_provider_ids: [7],
      affected_variant_ids: [19],
    },
    preconditions: [],
    before_families: [],
    after_families: [],
    added_entries: added,
    removed_entries: removed,
    retained_entries: retained,
    diagnostics_before: [],
    diagnostics_after: [],
  };
}

test("public-name impact classification is derived only from authoritative deltas", () => {
  const unchanged = impact();
  const addition = impact({ added: [entry("stable-chat-fast", "fast")] });
  const destructive = impact({ removed: [entry("stable-chat-old", "old")] });

  assert.equal(classifyPublicNameImpact(unchanged), "FAMILY_UNCHANGED");
  assert.equal(classifyPublicNameImpact(addition), "PURE_ADDITION");
  assert.equal(classifyPublicNameImpact(destructive), "DESTRUCTIVE");
  assert.deepEqual(summarizePublicNameImpact(addition), {
    classification: "PURE_ADDITION",
    addedCount: 1,
    removedCount: 0,
    retainedCount: 1,
    affectedLogicalModelCount: 1,
    affectedProviderCount: 1,
    affectedVariantCount: 1,
    diagnosticCount: 0,
  });
});

test("diagnostic identity is stable without serializing diagnostic reasons", () => {
  assert.equal(
    publicNameDiagnosticIdentity({
      key: {
        kind: "public_name_conflict",
        public_name: "stable-chat-fast",
        logical_model_ids: [41, 42],
        suffixes: ["fast"],
        provider_ids: [7],
        variant_ids: [19],
      },
      reason: { value_json: "must-not-be-rendered" },
    }),
    "public_name_conflict:stable-chat-fast:41,42:fast:7:19",
  );
});

test("public-name stale and committed errors enter the shared lifecycle states", () => {
  const stale = normalizeLifecycleError({
    response: {
      status: 409,
      data: {
        code: 1214,
        symbol: "PUBLIC_NAME_STATE_CONFLICT",
        reason: "STATE_CHANGED",
        root: { type: "PATCH_VARIANT", id: 19 },
      },
    },
  });
  assert.deepEqual(stale.stateConflict, {
    operation: null,
    root: { type: "PATCH_VARIANT", id: 19 },
  });

  const committed = normalizeLifecycleError({
    response: {
      status: 503,
      data: {
        code: 1202,
        committed: true,
        resource: {
          type: "REQUEST_PATCH",
          receipt: {
            resource_kind: "REQUEST_PATCH",
            resource_id: 19,
            revision: 4,
          },
        },
      },
    },
  });
  assert.equal(committed.committedRuntimeFailure?.type, "REQUEST_PATCH");
});

test("derived-name conflicts retain every server-reported base owner", () => {
  const normalized = normalizeLifecycleError({
    response: {
      status: 409,
      data: {
        code: 1210,
        symbol: "LOGICAL_PUBLIC_NAME_CONFLICT",
        public_name: "stable-chat-fast",
        owners: [
          { logical_model_id: 41, base_name: "stable-chat" },
          { logical_model_id: 42, base_name: "other-chat" },
        ],
      },
    },
  });
  assert.deepEqual(normalized.publicNameConflict, {
    publicName: "stable-chat-fast",
    owners: [
      { logical_model_id: 41, base_name: "stable-chat" },
      { logical_model_id: 42, base_name: "other-chat" },
    ],
  });
});
