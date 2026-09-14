import { computed, ref, shallowRef } from "vue";
import { defineStore } from "pinia";

import {
  PORTABLE_CONFIG_ERROR_CODES,
  isPortableConfigRequestError,
  portableConfigService,
  toPortableConfigRequestError,
  type PortableConfigService,
} from "../services/portableConfig.ts";
import { isManagerReauthCancelled } from "../services/managerReauth.ts";
import type {
  PortableConfigApplyExpected,
  PortableConfigApplyResponse,
  PortableConfigExportDownload,
  PortableConfigInspectResponse,
  PortableConfigPreviewResponse,
  PortableConfigStatus,
} from "../services/types/portableConfig.ts";

export type PortableConfigPhase =
  | "empty"
  | "file-selected"
  | "inspecting"
  | "inspected"
  | "exporting"
  | "previewing"
  | "preview-ready"
  | "applying"
  | "compatibility-blocked"
  | "restart-required"
  | "error";

export interface PortableConfigStoreError {
  code: number | null;
  status: number | null;
  message: string | null;
  details?: PortableConfigRequestErrorDetails;
}

export interface PortableConfigRequestErrorDetails {
  provider_connectivity: number;
  physical_model: number;
  logical_model: number;
  request_patch: number;
  cost_configuration: number;
}

export class PortableConfigStateTransitionError extends Error {
  constructor(message = "portable config operation is not available in this state") {
    super(message);
    this.name = "PortableConfigStateTransitionError";
  }
}

export interface PortableConfigStateDependencies {
  service?: PortableConfigService;
}

function isAbortError(error: unknown): boolean {
  return (
    (error instanceof DOMException && error.name === "AbortError") ||
    (error instanceof Error &&
      (error.name === "CanceledError" || error.name === "AbortError"))
  );
}

function safeErrorState(error: unknown): PortableConfigStoreError {
  if (isPortableConfigRequestError(error)) {
    return {
      code: error.code,
      status: error.status,
      message: error.serverMessage,
      details: error.details,
    };
  }
  return {
    code: null,
    status: null,
    message: null,
  };
}

export function createPortableConfigState(
  dependencies: PortableConfigStateDependencies = {},
) {
  const service = dependencies.service ?? portableConfigService;
  const phase = ref<PortableConfigPhase>("empty");
  const file = shallowRef<File | null>(null);
  const passphrase = ref("");
  const inspection = shallowRef<PortableConfigInspectResponse | null>(null);
  const preview = shallowRef<PortableConfigPreviewResponse | null>(null);
  const expected = shallowRef<PortableConfigApplyExpected | null>(null);
  const applyAcknowledged = ref(false);
  const status = shallowRef<PortableConfigStatus | null>(null);
  const lastApply = shallowRef<PortableConfigApplyResponse | null>(null);
  const lastError = shallowRef<PortableConfigStoreError | null>(null);

  let activeController: AbortController | null = null;
  let operationSequence = 0;

  const isBusy = computed(() =>
    ["inspecting", "exporting", "previewing", "applying"].includes(
      phase.value,
    ),
  );
  const restartRequired = computed(
    () =>
      phase.value === "restart-required" ||
      status.value?.activation_state === "RESTART_REQUIRED",
  );
  const canPreview = computed(
    () =>
      inspection.value !== null &&
      file.value !== null &&
      passphrase.value.length > 0 &&
      !isBusy.value &&
      !restartRequired.value,
  );
  const canApply = computed(
    () =>
      phase.value === "preview-ready" &&
      file.value !== null &&
      passphrase.value.length > 0 &&
      expected.value !== null &&
      applyAcknowledged.value &&
      !isBusy.value,
  );

  function cancelActiveRequest(): void {
    operationSequence += 1;
    activeController?.abort();
    activeController = null;
  }

  function beginOperation(nextPhase: PortableConfigPhase) {
    cancelActiveRequest();
    const controller = new AbortController();
    const sequence = operationSequence;
    activeController = controller;
    phase.value = nextPhase;
    lastError.value = null;
    return { controller, sequence };
  }

  function isCurrent(sequence: number): boolean {
    return sequence === operationSequence;
  }

  function finishOperation(sequence: number): void {
    if (isCurrent(sequence)) activeController = null;
  }

  function clearPreviewState(): void {
    preview.value = null;
    expected.value = null;
    applyAcknowledged.value = false;
    lastApply.value = null;
  }

  function clearInputState(): void {
    file.value = null;
    passphrase.value = "";
    inspection.value = null;
    clearPreviewState();
  }

  function phaseAfterPreviewInvalidation(): PortableConfigPhase {
    return inspection.value ? "inspected" : file.value ? "file-selected" : "empty";
  }

  function phaseFromCurrentInput(): PortableConfigPhase {
    if (preview.value && expected.value) return "preview-ready";
    return phaseAfterPreviewInvalidation();
  }

  async function recordFailure(error: unknown, sequence: number): Promise<void> {
    if (!isCurrent(sequence) || isAbortError(error)) return;
    if (isManagerReauthCancelled(error)) {
      lastError.value = null;
      if (phase.value === "previewing" || phase.value === "applying") {
        passphrase.value = "";
        clearPreviewState();
        phase.value = phaseAfterPreviewInvalidation();
      } else {
        phase.value = phaseFromCurrentInput();
      }
      return;
    }
    const normalized = await toPortableConfigRequestError(error);
    const safeError = safeErrorState(normalized ?? error);
    lastError.value = safeError;

    if (
      safeError.code === PORTABLE_CONFIG_ERROR_CODES.PREVIEW_MISMATCH ||
      safeError.code === PORTABLE_CONFIG_ERROR_CODES.TARGET_CHANGED ||
      safeError.code === PORTABLE_CONFIG_ERROR_CODES.APPLY_CONFLICT
    ) {
      clearPreviewState();
      phase.value = phaseAfterPreviewInvalidation();
      return;
    }
    if (safeError.code === PORTABLE_CONFIG_ERROR_CODES.RESTART_REQUIRED) {
      clearInputState();
      phase.value = "restart-required";
      return;
    }
    if (safeError.code === PORTABLE_CONFIG_ERROR_CODES.SEMANTIC_UNSUPPORTED) {
      clearPreviewState();
      passphrase.value = "";
      phase.value = "compatibility-blocked";
      return;
    }
    phase.value = "error";
  }

  function setFile(nextFile: File | null): void {
    cancelActiveRequest();
    clearInputState();
    lastError.value = null;
    phase.value = nextFile ? "file-selected" : "empty";
    file.value = nextFile;
  }

  function setPassphrase(nextPassphrase: string): void {
    if (passphrase.value === nextPassphrase) return;
    const previewWasPending = phase.value === "previewing";
    if (previewWasPending) cancelActiveRequest();
    passphrase.value = nextPassphrase;
    if (
      previewWasPending ||
      preview.value ||
      expected.value ||
      applyAcknowledged.value
    ) {
      clearPreviewState();
      phase.value = phaseAfterPreviewInvalidation();
    }
  }

  function setApplyAcknowledged(acknowledged: boolean): void {
    if (phase.value !== "preview-ready") return;
    applyAcknowledged.value = acknowledged;
  }

  async function loadStatus(): Promise<PortableConfigStatus> {
    const operation = beginOperation("empty");
    try {
      const result = await service.getStatus(operation.controller.signal);
      if (isCurrent(operation.sequence)) {
        status.value = result;
        if (result.activation_state === "RESTART_REQUIRED") {
          clearInputState();
          phase.value = "restart-required";
        } else {
          phase.value = phaseFromCurrentInput();
        }
      }
      return result;
    } catch (error) {
      await recordFailure(error, operation.sequence);
      throw error;
    } finally {
      finishOperation(operation.sequence);
    }
  }

  async function inspectFile(): Promise<PortableConfigInspectResponse> {
    const selectedFile = file.value;
    if (!selectedFile || restartRequired.value) {
      throw new PortableConfigStateTransitionError(
        "a selected file is required before Inspect",
      );
    }
    const operation = beginOperation("inspecting");
    try {
      const result = await service.inspect(
        selectedFile,
        operation.controller.signal,
      );
      if (isCurrent(operation.sequence) && file.value === selectedFile) {
        inspection.value = result;
        phase.value = "inspected";
      }
      return result;
    } catch (error) {
      await recordFailure(error, operation.sequence);
      throw error;
    } finally {
      finishOperation(operation.sequence);
    }
  }

  async function exportConfig(
    exportPassphrase: string,
  ): Promise<PortableConfigExportDownload> {
    if (restartRequired.value) {
      throw new PortableConfigStateTransitionError(
        "export is unavailable until the process restarts",
      );
    }
    const previousPhase = phase.value;
    const operation = beginOperation("exporting");
    try {
      const result = await service.exportConfig(
        exportPassphrase,
        operation.controller.signal,
      );
      if (isCurrent(operation.sequence)) phase.value = previousPhase;
      return result;
    } catch (error) {
      await recordFailure(error, operation.sequence);
      throw error;
    } finally {
      finishOperation(operation.sequence);
    }
  }

  async function previewImport(): Promise<PortableConfigPreviewResponse> {
    const selectedFile = file.value;
    const selectedPassphrase = passphrase.value;
    if (!selectedFile || !inspection.value || !selectedPassphrase) {
      throw new PortableConfigStateTransitionError(
        "Inspect and a passphrase are required before Preview",
      );
    }
    if (restartRequired.value) {
      throw new PortableConfigStateTransitionError(
        "Preview is unavailable until the process restarts",
      );
    }
    const operation = beginOperation("previewing");
    try {
      const result = await service.preview(
        selectedFile,
        selectedPassphrase,
        operation.controller.signal,
      );
      if (
        isCurrent(operation.sequence) &&
        file.value === selectedFile &&
        passphrase.value === selectedPassphrase
      ) {
        preview.value = result;
        expected.value = {
          preview_contract_version: result.preview_contract_version,
          manifest_id: result.manifest_id,
          package_digest: result.package_digest,
          plan_fingerprint: result.plan_fingerprint,
        };
        applyAcknowledged.value = false;
        phase.value = "preview-ready";
      }
      return result;
    } catch (error) {
      await recordFailure(error, operation.sequence);
      throw error;
    } finally {
      finishOperation(operation.sequence);
    }
  }

  async function applyImport(): Promise<PortableConfigApplyResponse> {
    const selectedFile = file.value;
    const selectedExpected = expected.value;
    if (!selectedFile || !passphrase.value || !selectedExpected || !canApply.value) {
      throw new PortableConfigStateTransitionError(
        "a ready Preview and confirmation are required before Apply",
      );
    }
    const operation = beginOperation("applying");
    try {
      const result = await service.apply(
        selectedFile,
        passphrase.value,
        selectedExpected,
        operation.controller.signal,
      );
      if (isCurrent(operation.sequence) && file.value === selectedFile) {
        clearInputState();
        lastApply.value = result;
        status.value = {
          activation_state: "RESTART_REQUIRED",
          configuration_target_eligibility:
            status.value?.configuration_target_eligibility ?? "NON_EMPTY",
          last_import: result.last_import,
        };
        phase.value = "restart-required";
      }
      return result;
    } catch (error) {
      await recordFailure(error, operation.sequence);
      throw error;
    } finally {
      finishOperation(operation.sequence);
    }
  }

  function cancel(): void {
    cancelActiveRequest();
    clearInputState();
    lastError.value = null;
    phase.value = "empty";
  }

  function resetForAuthChange(): void {
    cancel();
    status.value = null;
  }

  function dispose(): void {
    resetForAuthChange();
  }

  return {
    phase,
    file,
    passphrase,
    inspection,
    preview,
    expected,
    applyAcknowledged,
    status,
    lastApply,
    lastError,
    isBusy,
    restartRequired,
    canPreview,
    canApply,
    setFile,
    setPassphrase,
    setApplyAcknowledged,
    loadStatus,
    inspectFile,
    exportConfig,
    previewImport,
    applyImport,
    cancel,
    resetForAuthChange,
    dispose,
  };
}

export const usePortableConfigStore = defineStore(
  "portable-config",
  () => createPortableConfigState(),
);
