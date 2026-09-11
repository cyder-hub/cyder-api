import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  LifecycleContractError,
  parseQuickPublishResult,
} from "../src/services/lifecycleContract.ts";
import { normalizeLifecycleError } from "../src/composables/lifecycleErrors.ts";
import { useLifecycleMutation } from "../src/composables/useLifecycleMutation.ts";
import { expectedTargetSwitchRevision } from "../src/composables/lifecycleTargetSwitch.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

function lifecyclePreview(operation = "DELETE_MODEL") {
  return {
    projection: {
      contract_version: 1,
      operation,
      root: { kind: "MODEL", id: 7 },
      target_transition: null,
      providers: [],
      physical_models: [],
      logical_models: [],
      api_keys: [],
      acl_rules: [],
      dependents: [],
      public_names: [],
    },
    state_fingerprint: "a".repeat(64),
    requires_expanded_confirmation: false,
  };
}

test("R5.2 lifecycle services use frozen POST paths and remove root deletes", async () => {
  const [models, providers, logicalModels, types, modelEdit, providerModels] =
    await Promise.all([
      readSource("src/services/models.ts"),
      readSource("src/services/providers.ts"),
      readSource("src/services/logicalModels.ts"),
      readSource("src/services/types/models.ts"),
      readSource("src/pages/model-edit/composables/useModelEdit.ts"),
      readSource("src/pages/provider-edit/components/ProviderModelList.vue"),
    ]);

  assert.match(models, /logical-model\/quick-publish/);
  assert.match(models, /model\/\$\{id\}\/deletion\/preview/);
  assert.match(models, /model\/\$\{id\}\/deletion\/apply/);
  assert.doesNotMatch(models, /request\.delete\(`\/ai\/manager\/api\/model\/\$\{id\}`/);

  assert.match(providers, /provider\/\$\{id\}\/deletion\/preview/);
  assert.match(providers, /provider\/\$\{id\}\/deletion\/apply/);
  assert.doesNotMatch(
    providers,
    /request\.delete\(`\/ai\/manager\/api\/provider\/\$\{id\}`/,
  );

  for (const path of [
    "target-switch/preview",
    "target-switch/apply",
    "deletion/preview",
    "deletion/apply",
  ]) {
    assert.match(logicalModels, new RegExp(path.replace("/", "\\/")));
  }

  assert.match(types, /direct_access_enabled: boolean/g);
  assert.match(types, /interface UpdateModelPayload[\s\S]*direct_access_enabled/);
  assert.match(modelEdit, /direct_access_enabled: detail\.model\.direct_access_enabled/);
  assert.match(providerModels, /<ModelEditSheet/);
  assert.doesNotMatch(providerModels, /handleSaveSingleModel/);
});

test("quick publish parser exhausts known outcomes and fails closed on drift", () => {
  const logicalModel = { id: 41 };
  assert.equal(
    parseQuickPublishResult({ outcome: "CREATED", logical_model: logicalModel })
      .outcome,
    "CREATED",
  );
  assert.equal(
    parseQuickPublishResult({ outcome: "UNCHANGED", logical_model: logicalModel })
      .outcome,
    "UNCHANGED",
  );
  assert.equal(
    parseQuickPublishResult({
      outcome: "SWITCH_REQUIRES_CONFIRMATION",
      logical_model: logicalModel,
      preview: lifecyclePreview("TARGET_SWITCH"),
    }).outcome,
    "SWITCH_REQUIRES_CONFIRMATION",
  );
  assert.throws(
    () =>
      parseQuickPublishResult({
        outcome: "SERVER_ADDED_OUTCOME",
        logical_model: logicalModel,
      }),
    LifecycleContractError,
  );
});

test("target switch apply revision is taken from the accepted preview", () => {
  const preview = lifecyclePreview("TARGET_SWITCH");
  preview.projection.target_transition = {
    logical_model_id: 41,
    current_target_model_id: 7,
    requested_target_model_id: 8,
    expected_revision: 6,
  };
  assert.equal(expectedTargetSwitchRevision(preview, 41), 6);
  assert.throws(
    () => expectedTargetSwitchRevision(preview, 42),
    /does not describe Logical Model 42/,
  );
});

test("lifecycle error normalization preserves stale and committed facts", () => {
  const stale = normalizeLifecycleError({
    response: {
      status: 409,
      data: {
        code: 1213,
        symbol: "LIFECYCLE_STATE_CONFLICT",
        reason: "STATE_CHANGED",
        operation: "DELETE_MODEL",
        root: { type: "MODEL", id: 7 },
      },
    },
  });
  assert.deepEqual(stale.stateConflict, {
    operation: "DELETE_MODEL",
    root: { type: "MODEL", id: 7 },
  });

  const committed = normalizeLifecycleError({
    response: {
      status: 503,
      data: {
        code: 1202,
        committed: true,
        resource: {
          type: "LIFECYCLE",
          receipt: {
            kind: "LIFECYCLE",
            operation: "DELETE_MODEL",
            root: { kind: "MODEL", id: 7 },
          },
          failures: [{ component: "MODELS_CATALOG", stage: "PUBLISH" }],
        },
      },
    },
  });
  assert.equal(committed.committedRuntimeFailure?.type, "LIFECYCLE");
  assert.equal(committed.committedRuntimeFailure?.failures[0].component, "MODELS_CATALOG");
});

test("mutation state blocks double apply and cancel never invokes apply", async () => {
  const applyGate = deferred();
  let applyCalls = 0;
  const mutation = useLifecycleMutation({
    preview: async () => lifecyclePreview(),
    apply: async () => {
      applyCalls += 1;
      return applyGate.promise;
    },
  });

  await mutation.loadPreview();
  assert.equal(mutation.canApply.value, true);
  const firstApply = mutation.applyPreview();
  const duplicateApply = await mutation.applyPreview();
  assert.equal(duplicateApply, null);
  assert.equal(applyCalls, 1);
  applyGate.resolve({ changed: true });
  await firstApply;
  assert.equal(mutation.phase.value, "APPLIED");
  assert.equal(mutation.pending.value, false);

  const cancelled = useLifecycleMutation({
    preview: async () => lifecyclePreview(),
    apply: async () => {
      throw new Error("apply must not run after cancel");
    },
  });
  await cancelled.loadPreview();
  assert.equal(cancelled.cancel(), true);
  assert.equal(await cancelled.applyPreview(), null);
  assert.equal(cancelled.phase.value, "IDLE");
});

test("1213 invalidates preview while 1202 refreshes without replay", async () => {
  let refreshCalls = 0;
  let staleApplyCalls = 0;
  const stale = useLifecycleMutation({
    preview: async () => lifecyclePreview(),
    apply: async () => {
      staleApplyCalls += 1;
      throw {
        response: {
          status: 409,
          data: {
            code: 1213,
            symbol: "LIFECYCLE_STATE_CONFLICT",
            reason: "STATE_CHANGED",
            operation: "DELETE_MODEL",
            root: { type: "MODEL", id: 7 },
          },
        },
      };
    },
    refresh: async () => {
      refreshCalls += 1;
    },
  });
  await stale.loadPreview();
  await stale.applyPreview();
  assert.equal(stale.phase.value, "STALE");
  assert.equal(stale.needsRepreview.value, true);
  assert.equal(stale.preview.value, null);
  assert.equal(staleApplyCalls, 1);
  assert.equal(refreshCalls, 1);

  let committedApplyCalls = 0;
  const committed = useLifecycleMutation({
    preview: async () => lifecyclePreview(),
    apply: async () => {
      committedApplyCalls += 1;
      throw {
        response: {
          status: 503,
          data: {
            code: 1202,
            committed: true,
            resource: {
              type: "LIFECYCLE",
              receipt: { kind: "LIFECYCLE" },
              failures: [{ component: "MODELS_CATALOG", stage: "PUBLISH" }],
            },
          },
        },
      };
    },
    refresh: async () => {
      refreshCalls += 1;
    },
  });
  await committed.loadPreview();
  await committed.applyPreview();
  assert.equal(committed.phase.value, "COMMITTED");
  assert.equal(committed.committedRuntimeFailure.value?.type, "LIFECYCLE");
  assert.equal(committedApplyCalls, 1);
  assert.equal(refreshCalls, 2);
  assert.equal(await committed.applyPreview(), null);
  assert.equal(committedApplyCalls, 1);
});

test("network failure and route disposal always settle pending state", async () => {
  const failed = useLifecycleMutation({
    preview: async () => {
      throw new Error("offline");
    },
    apply: async () => ({ changed: true }),
  });
  await failed.loadPreview();
  assert.equal(failed.phase.value, "FAILED");
  assert.equal(failed.pending.value, false);

  const previewGate = deferred();
  const disposed = useLifecycleMutation({
    preview: () => previewGate.promise,
    apply: async () => ({ changed: true }),
  });
  const pendingPreview = disposed.loadPreview();
  assert.equal(disposed.pending.value, true);
  disposed.dispose();
  previewGate.resolve(lifecyclePreview());
  assert.equal(await pendingPreview, null);
  assert.equal(disposed.phase.value, "IDLE");
  assert.equal(disposed.pending.value, false);
  assert.equal(disposed.preview.value, null);
});

test("successful apply keeps refresh failure visible", async () => {
  const mutation = useLifecycleMutation({
    preview: async () => lifecyclePreview(),
    apply: async () => ({ changed: true }),
    refresh: async () => {
      throw new Error("list reload failed");
    },
  });

  await mutation.loadPreview();
  assert.deepEqual(await mutation.applyPreview(), { changed: true });
  assert.equal(mutation.phase.value, "APPLIED");
  assert.match(mutation.refreshError.value, /list reload failed/);
});
