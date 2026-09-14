import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  PORTABLE_CONFIG_BASE,
  PORTABLE_CONFIG_ERROR_CODES,
  PortableConfigRequestError,
  buildPortableConfigApplyForm,
  buildPortableConfigInspectForm,
  buildPortableConfigPreviewForm,
  createPortableConfigService,
  normalizePortableConfigPassphrase,
  toPortableConfigRequestError,
} from "../src/services/portableConfig.ts";
import {
  parsePortableConfigExportFilename,
  savePortableConfigPackage,
} from "../src/services/portableConfigDownload.ts";
import { ManagerReauthCancelledError } from "../src/services/managerReauth.ts";
import { createPortableConfigState } from "../src/store/portableConfigStore.ts";

const PASSPHRASE = "correct horse battery staple";
const FILE_BYTES = new Uint8Array([67, 89, 68, 69, 82, 80, 67, 49]);
const EXPECTED = {
  preview_contract_version: 2,
  manifest_id: "123e4567-e89b-42d3-a456-426614174000",
  package_digest: "a".repeat(64),
  plan_fingerprint: "b".repeat(64),
};

function file() {
  return new File([FILE_BYTES], "operator-secret-name.cyderpc", {
    type: "application/octet-stream",
  });
}

function formKeys(form) {
  return [...form.keys()];
}

function safeModules() {
  return {
    providers: 1,
    sources: 1,
    provider_credentials: 1,
    physical_models: 1,
    source_bindings: 1,
    logical_models: 1,
    patch_variants: 1,
    patch_rules: 1,
    rate_cards: 1,
    rate_versions: 1,
    price_bands: 1,
    price_items: 1,
    time_windows: 1,
    model_rate_card_bindings: 1,
    pricing_adjustments: 1,
    api_keys: 1,
  };
}

function safeInsert() {
  return {
    ...safeModules(),
    skipped_existing: 0,
    skipped_expired: 0,
  };
}

function previewResponse() {
  return {
    preview_contract_version: 2,
    state: "READY_TO_APPLY",
    manifest_id: EXPECTED.manifest_id,
    package_digest: EXPECTED.package_digest,
    plan_fingerprint: EXPECTED.plan_fingerprint,
    configuration_target_eligibility: "CLEAN",
    modules: safeModules(),
    details: {
      providers: [],
      physical_models: [],
      logical_models: [],
      patch_variants: [],
      rate_cards: [],
      model_rate_card_bindings: [],
      pricing_adjustments: [],
      downstream_api_keys: [],
    },
    key_plan: {
      will_import: 1,
      skipped_existing: 0,
      skipped_expired: 0,
      plaintext_credentials: 1,
      verifier_only_credentials: 0,
    },
    dispositions: [],
    reset_warnings: [],
  };
}

function applyResponse() {
  return {
    outcome: "APPLIED_RESTART_REQUIRED",
    last_import: {
      container_version: 1,
      resource_schema_version: 2,
      exported_at: 1_700_000_000_000,
      applied_at: 1_700_000_001_000,
      modules: safeModules(),
      inserted: safeInsert(),
    },
  };
}

test("Portable Config forms contain only the contract fields and do not forward local filenames", () => {
  const selected = file();
  const inspect = buildPortableConfigInspectForm(selected);
  const preview = buildPortableConfigPreviewForm(selected, `e\u0301 ${PASSPHRASE}`);
  const apply = buildPortableConfigApplyForm(selected, PASSPHRASE, EXPECTED);

  assert.deepEqual(formKeys(inspect), ["file"]);
  assert.deepEqual(formKeys(preview), ["file", "passphrase"]);
  assert.deepEqual(formKeys(apply), [
    "file",
    "passphrase",
    "preview_contract_version",
    "manifest_id",
    "package_digest",
    "plan_fingerprint",
  ]);
  assert.equal(inspect.get("file").name, "portable-config.cyderpc");
  assert.equal(preview.get("passphrase"), `é ${PASSPHRASE}`);
  assert.equal(apply.get("preview_contract_version"), "2");
  assert.equal(normalizePortableConfigPassphrase(`e\u0301 ${PASSPHRASE}`), `é ${PASSPHRASE}`);
});

test("Portable Config service owns the five endpoints, raw package headers, AbortSignal, and scoped reauth", async () => {
  const calls = [];
  let reauthCalls = 0;
  const service = createPortableConfigService({
    client: {
      get: async (url, config) => {
        calls.push({ method: "GET", url, data: undefined, config });
        return {
          activation_state: "NO_IMPORT",
          configuration_target_eligibility: "CLEAN",
          last_import: null,
        };
      },
      post: async (url, data, config) => {
        calls.push({ method: "POST", url, data, config });
        if (url.endsWith("/inspect")) {
          return { structure: "UNTRUSTED_METADATA" };
        }
        if (url.endsWith("/preview")) return previewResponse();
        return applyResponse();
      },
      postRaw: async (url, data, config) => {
        calls.push({ method: "POST_RAW", url, data, config });
        return {
          data: new Blob([FILE_BYTES], { type: "application/vnd.cyder.portable-config" }),
          status: 200,
          statusText: "OK",
          headers: {
            "content-type": "application/vnd.cyder.portable-config",
            "content-disposition":
              'attachment; filename="cyder-portable-config-20260904T010203Z.cyderpc"',
            "content-length": "8",
            "x-cyder-portable-config-exported-keys": "2",
            "x-cyder-portable-config-skipped-expired-keys": "3",
          },
        };
      },
    },
    reauth: async (action) => {
      reauthCalls += 1;
      return action();
    },
  });
  const signal = new AbortController().signal;
  const selected = file();

  await service.inspect(selected, signal);
  await service.getStatus(signal);
  await service.preview(selected, PASSPHRASE, signal);
  await service.apply(selected, PASSPHRASE, EXPECTED, signal);
  const download = await service.exportConfig(PASSPHRASE, signal);

  assert.equal(reauthCalls, 3);
  assert.deepEqual(calls.map((call) => `${call.method} ${call.url}`), [
    `POST ${PORTABLE_CONFIG_BASE}/inspect`,
    `GET ${PORTABLE_CONFIG_BASE}/status`,
    `POST ${PORTABLE_CONFIG_BASE}/import/preview`,
    `POST ${PORTABLE_CONFIG_BASE}/import/apply`,
    `POST_RAW ${PORTABLE_CONFIG_BASE}/export`,
  ]);
  assert.equal(calls[0].config.signal, signal);
  assert.equal(calls[2].config.signal, signal);
  assert.equal(calls[4].config.responseType, "blob");
  for (const call of [calls[0], calls[2], calls[3]]) {
    assert.equal(call.config.headers["Content-Type"], null);
  }
  assert.equal(download.filename, "cyder-portable-config-20260904T010203Z.cyderpc");
  assert.equal(download.content_type, "application/vnd.cyder.portable-config");
  assert.equal(download.content_length, 8);
  assert.equal(download.exported_keys, 2);
  assert.equal(download.skipped_expired_keys, 3);
  assert.equal([...calls[3].data.keys()].length, 6);
});

test("Portable Config error hydration is bounded and keeps only the safe target summary", async () => {
  const error = await toPortableConfigRequestError({
    isAxiosError: true,
    response: {
      status: 409,
      data: new Blob([
        JSON.stringify({
          code: PORTABLE_CONFIG_ERROR_CODES.TARGET_NOT_EMPTY,
          msg: "portable config target is not empty",
          details: {
            provider_connectivity: 1,
            physical_model: 2,
            logical_model: 3,
            request_patch: 4,
            cost_configuration: 5,
          },
          secret: "must not be copied",
        }),
      ], { type: "application/json" }),
    },
  });

  assert.ok(error instanceof PortableConfigRequestError);
  assert.equal(error.code, PORTABLE_CONFIG_ERROR_CODES.TARGET_NOT_EMPTY);
  assert.deepEqual(error.details, {
    provider_connectivity: 1,
    physical_model: 2,
    logical_model: 3,
    request_patch: 4,
    cost_configuration: 5,
  });
  assert.equal("secret" in error, false);
});

test("Portable Config filename saving always revokes the object URL and rejects unsafe names", () => {
  assert.equal(
    parsePortableConfigExportFilename(
      'attachment; filename="cyder-portable-config-20260904T010203Z.cyderpc"',
    ),
    "cyder-portable-config-20260904T010203Z.cyderpc",
  );
  assert.equal(
    parsePortableConfigExportFilename('attachment; filename="../../config.yaml"'),
    "cyder-portable-config.cyderpc",
  );

  const events = [];
  const anchor = {
    href: "",
    download: "",
    rel: "",
    click: () => events.push("click"),
    remove: () => events.push("remove"),
  };
  savePortableConfigPackage(
    {
      blob: new Blob([FILE_BYTES], { type: "application/vnd.cyder.portable-config" }),
      filename: "cyder-portable-config-20260904T010203Z.cyderpc",
    },
    {
      createObjectURL: () => "blob:portable-config",
      revokeObjectURL: (url) => events.push(`revoke:${url}`),
      createAnchor: () => anchor,
      appendAnchor: () => events.push("append"),
    },
  );
  assert.deepEqual(events, ["append", "click", "remove", "revoke:blob:portable-config"]);
  assert.equal(anchor.download, "cyder-portable-config-20260904T010203Z.cyderpc");
});

test("Portable Config Pinia state is memory-only, enforces Inspect to Preview to Apply, and clears secrets", async () => {
  const selected = file();
  const state = createPortableConfigState({
    service: {
      inspect: async () => ({ structure: "UNTRUSTED_METADATA" }),
      exportConfig: async () => ({
        blob: new Blob([FILE_BYTES]),
        filename: "cyder-portable-config.cyderpc",
        content_type: "application/vnd.cyder.portable-config",
        content_length: FILE_BYTES.byteLength,
        exported_keys: 0,
        skipped_disabled_keys: 0,
        skipped_deleted_keys: 0,
        skipped_expired_keys: 0,
        skipped_invalid_credential_keys: 0,
      }),
      getStatus: async () => ({
        activation_state: "NO_IMPORT",
        configuration_target_eligibility: "CLEAN",
        last_import: null,
      }),
      preview: async () => previewResponse(),
      apply: async () => applyResponse(),
    },
  });

  state.setFile(selected);
  state.setPassphrase(PASSPHRASE);
  assert.equal(state.phase.value, "file-selected");
  await assert.rejects(state.previewImport, /Inspect/);
  await state.inspectFile();
  assert.equal(state.canPreview.value, true);
  await state.previewImport();
  assert.equal(state.phase.value, "preview-ready");
  assert.equal(state.canApply.value, false);
  state.setApplyAcknowledged(true);
  assert.equal(state.canApply.value, true);
  const result = await state.applyImport();
  assert.equal(result.outcome, "APPLIED_RESTART_REQUIRED");
  assert.equal(state.phase.value, "restart-required");
  assert.equal(state.file.value, null);
  assert.equal(state.passphrase.value, "");
  assert.equal(state.preview.value, null);
  assert.equal(state.expected.value, null);
  assert.equal(state.applyAcknowledged.value, false);
  assert.equal(state.lastApply.value?.outcome, "APPLIED_RESTART_REQUIRED");

  const changeState = createPortableConfigState({
    service: {
      inspect: async () => ({ structure: "UNTRUSTED_METADATA" }),
      exportConfig: async () => {
        throw new Error("unused");
      },
      getStatus: async () => ({
        activation_state: "NO_IMPORT",
        configuration_target_eligibility: "CLEAN",
        last_import: null,
      }),
      preview: async () => previewResponse(),
      apply: async () => applyResponse(),
    },
  });
  changeState.setFile(selected);
  changeState.setPassphrase(PASSPHRASE);
  await changeState.inspectFile();
  await changeState.previewImport();
  changeState.setApplyAcknowledged(true);
  assert.equal(changeState.canApply.value, true);
  changeState.setFile(new File([FILE_BYTES], "new.cyderpc"));
  assert.equal(changeState.passphrase.value, "");
  assert.equal(changeState.inspection.value, null);
  assert.equal(changeState.preview.value, null);
  assert.equal(changeState.expected.value, null);
  assert.equal(changeState.applyAcknowledged.value, false);

  const source = await readFile(
    new URL("../src/store/portableConfigStore.ts", import.meta.url),
    "utf8",
  );
  const serviceSource = await readFile(
    new URL("../src/services/portableConfig.ts", import.meta.url),
    "utf8",
  );
  assert.doesNotMatch(source, /localStorage|sessionStorage|indexedDB|console\./i);
  assert.doesNotMatch(serviceSource, /[?&]passphrase|headers\s*:\s*\{[^}]*passphrase/i);
});

test("Portable Config state clears the Preview contract for target conflicts and preserves the file for semantic blocks", async () => {
  const selected = file();
  let applyMode = "target";
  const state = createPortableConfigState({
    service: {
      inspect: async () => ({ structure: "UNTRUSTED_METADATA" }),
      exportConfig: async () => {
        throw new Error("unused");
      },
      getStatus: async () => ({
        activation_state: "NO_IMPORT",
        configuration_target_eligibility: "CLEAN",
        last_import: null,
      }),
      preview: async () => previewResponse(),
      apply: async () => {
        const code =
          applyMode === "target"
            ? PORTABLE_CONFIG_ERROR_CODES.TARGET_CHANGED
            : PORTABLE_CONFIG_ERROR_CODES.SEMANTIC_UNSUPPORTED;
        throw new PortableConfigRequestError(
          { code, msg: "safe portable config error" },
          409,
        );
      },
    },
  });

  state.setFile(selected);
  state.setPassphrase(PASSPHRASE);
  await state.inspectFile();
  await state.previewImport();
  state.setApplyAcknowledged(true);
  await assert.rejects(state.applyImport);
  assert.equal(state.phase.value, "inspected");
  assert.equal(state.file.value, selected);
  assert.equal(state.preview.value, null);
  assert.equal(state.expected.value, null);

  applyMode = "semantic";
  await state.previewImport();
  state.setApplyAcknowledged(true);
  await assert.rejects(state.applyImport);
  assert.equal(state.phase.value, "compatibility-blocked");
  assert.equal(state.file.value, selected);
  assert.equal(state.passphrase.value, "");
});

test("Portable Config passphrase changes cancel an in-flight Preview and ignore its late response", async () => {
  const selected = file();
  let resolvePreview;
  let previewSignal;
  const state = createPortableConfigState({
    service: {
      inspect: async () => ({ structure: "UNTRUSTED_METADATA" }),
      exportConfig: async () => { throw new Error("unused"); },
      getStatus: async () => ({
        activation_state: "NO_IMPORT",
        configuration_target_eligibility: "CLEAN",
        last_import: null,
      }),
      preview: (_selected, _passphrase, signal) => {
        previewSignal = signal;
        return new Promise((resolve) => { resolvePreview = resolve; });
      },
      apply: async () => applyResponse(),
    },
  });

  state.setFile(selected);
  state.setPassphrase(PASSPHRASE);
  await state.inspectFile();
  const pendingPreview = state.previewImport();
  assert.equal(state.phase.value, "previewing");

  state.setPassphrase(`${PASSPHRASE} changed`);
  assert.equal(previewSignal.aborted, true);
  assert.equal(state.phase.value, "inspected");
  assert.equal(state.preview.value, null);
  assert.equal(state.expected.value, null);
  assert.equal(state.applyAcknowledged.value, false);

  resolvePreview(previewResponse());
  await pendingPreview;
  assert.equal(state.phase.value, "inspected");
  assert.equal(state.preview.value, null);
  assert.equal(state.expected.value, null);
  assert.equal(state.canApply.value, false);
});

test("Portable Config status refresh derives a fresh phase after the backend restarts", async () => {
  let activationState = "NO_IMPORT";
  const state = createPortableConfigState({
    service: {
      inspect: async () => ({ structure: "UNTRUSTED_METADATA" }),
      exportConfig: async () => {
        throw new Error("unused");
      },
      getStatus: async () => ({
        activation_state: activationState,
        configuration_target_eligibility: "CLEAN",
        last_import: null,
      }),
      preview: async () => previewResponse(),
      apply: async () => applyResponse(),
    },
  });

  state.setFile(file());
  state.setPassphrase(PASSPHRASE);
  await state.inspectFile();
  await state.previewImport();
  state.setApplyAcknowledged(true);
  await state.applyImport();
  assert.equal(state.phase.value, "restart-required");

  activationState = "ACTIVE";
  await state.loadStatus();
  assert.equal(state.phase.value, "empty");
  assert.equal(state.restartRequired.value, false);
  assert.equal(state.status.value.activation_state, "ACTIVE");
});

test("Portable Config cancellation prevents late Inspect and Status responses from restoring cleared state", async () => {
  let resolveInspect;
  let resolveStatus;
  const state = createPortableConfigState({
    service: {
      inspect: () => new Promise((resolve) => { resolveInspect = resolve; }),
      exportConfig: async () => { throw new Error("unused"); },
      getStatus: () => new Promise((resolve) => { resolveStatus = resolve; }),
      preview: async () => previewResponse(),
      apply: async () => applyResponse(),
    },
  });

  state.setFile(file());
  const pendingInspect = state.inspectFile();
  state.cancel();
  resolveInspect({ structure: "UNTRUSTED_METADATA" });
  await pendingInspect;
  assert.equal(state.phase.value, "empty");
  assert.equal(state.file.value, null);
  assert.equal(state.inspection.value, null);

  const pendingStatus = state.loadStatus();
  state.resetForAuthChange();
  resolveStatus({
    activation_state: "RESTART_REQUIRED",
    configuration_target_eligibility: "NON_EMPTY",
    last_import: applyResponse().last_import,
  });
  await pendingStatus;
  assert.equal(state.status.value, null);
  assert.equal(state.restartRequired.value, false);
});

test("Portable Config keeps committed restart status outside the dialog and safely classifies 1544", async () => {
  const successful = createPortableConfigState({
    service: {
      inspect: async () => ({ structure: "UNTRUSTED_METADATA" }),
      exportConfig: async () => { throw new Error("unused"); },
      getStatus: async () => ({
        activation_state: "NO_IMPORT",
        configuration_target_eligibility: "CLEAN",
        last_import: null,
      }),
      preview: async () => previewResponse(),
      apply: async () => applyResponse(),
    },
  });
  successful.setFile(file());
  successful.setPassphrase(PASSPHRASE);
  await successful.inspectFile();
  await successful.previewImport();
  assert.equal(successful.applyAcknowledged.value, false);
  successful.setApplyAcknowledged(true);
  await successful.applyImport();
  successful.cancel();
  assert.equal(successful.lastApply.value, null);
  assert.equal(successful.status.value.activation_state, "RESTART_REQUIRED");
  assert.equal(successful.status.value.last_import.resource_schema_version, 2);
  assert.equal(successful.restartRequired.value, true);

  const unsupported = createPortableConfigState({
    service: {
      inspect: async () => {
        throw new PortableConfigRequestError(
          { code: PORTABLE_CONFIG_ERROR_CODES.UNSUPPORTED_VERSION, msg: "raw text is not rendered" },
          422,
        );
      },
      exportConfig: async () => { throw new Error("unused"); },
      getStatus: async () => { throw new Error("unused"); },
      preview: async () => previewResponse(),
      apply: async () => applyResponse(),
    },
  });
  unsupported.setFile(file());
  await assert.rejects(unsupported.inspectFile());
  assert.deepEqual(unsupported.lastError.value, {
    code: PORTABLE_CONFIG_ERROR_CODES.UNSUPPORTED_VERSION,
    status: 422,
    message: "raw text is not rendered",
    details: undefined,
  });
  assert.equal(unsupported.phase.value, "error");
});

test("Portable Config Export preserves restart and generic failure terminal phases", async () => {
  let errorCode = PORTABLE_CONFIG_ERROR_CODES.RESTART_REQUIRED;
  const state = createPortableConfigState({
    service: {
      inspect: async () => ({ structure: "UNTRUSTED_METADATA" }),
      exportConfig: async () => {
        throw new PortableConfigRequestError(
          { code: errorCode, msg: "safe export failure" },
          503,
        );
      },
      getStatus: async () => ({
        activation_state: "NO_IMPORT",
        configuration_target_eligibility: "CLEAN",
        last_import: null,
      }),
      preview: async () => previewResponse(),
      apply: async () => applyResponse(),
    },
  });

  state.setFile(file());
  state.setPassphrase(PASSPHRASE);
  await assert.rejects(state.exportConfig(PASSPHRASE));
  assert.equal(state.phase.value, "restart-required");
  assert.equal(state.file.value, null);
  assert.equal(state.passphrase.value, "");

  state.resetForAuthChange();
  errorCode = PORTABLE_CONFIG_ERROR_CODES.OPERATION_UNAVAILABLE;
  await assert.rejects(state.exportConfig(PASSPHRASE));
  assert.equal(state.phase.value, "error");
});

test("Portable Config treats re-auth cancellation as a secret-clearing return, not an operation error", async () => {
  const selected = file();
  const state = createPortableConfigState({
    service: {
      inspect: async () => ({ structure: "UNTRUSTED_METADATA" }),
      exportConfig: async () => { throw new ManagerReauthCancelledError(); },
      getStatus: async () => ({
        activation_state: "NO_IMPORT",
        configuration_target_eligibility: "CLEAN",
        last_import: null,
      }),
      preview: async () => { throw new ManagerReauthCancelledError(); },
      apply: async () => applyResponse(),
    },
  });

  await assert.rejects(state.exportConfig(PASSPHRASE), ManagerReauthCancelledError);
  assert.equal(state.phase.value, "empty");
  assert.equal(state.lastError.value, null);

  state.setFile(selected);
  state.setPassphrase(PASSPHRASE);
  await state.inspectFile();
  await assert.rejects(state.previewImport(), ManagerReauthCancelledError);
  assert.equal(state.phase.value, "inspected");
  assert.equal(state.passphrase.value, "");
  assert.equal(state.preview.value, null);
  assert.equal(state.lastError.value, null);
});
