import { computed, readonly, ref, shallowRef } from "vue";

import {
  normalizeMutationError,
  type MutationClientError,
} from "./mutationErrors.ts";
import type { ManagerRuntimeSyncResource } from "../services/types/publicNames";

export type PreviewMutationPhase =
  | "IDLE"
  | "PREVIEWING"
  | "READY"
  | "APPLYING"
  | "APPLIED"
  | "STALE"
  | "COMMITTED"
  | "FAILED";

export interface PreviewMutationOptions<TPreview, TResult> {
  preview: () => Promise<TPreview>;
  apply: (preview: TPreview) => Promise<TResult>;
  refresh?: () => Promise<unknown> | unknown;
}

export function usePreviewMutation<TPreview, TResult>(
  options: PreviewMutationOptions<TPreview, TResult>,
) {
  const phase = ref<PreviewMutationPhase>("IDLE");
  const preview = shallowRef<TPreview | null>(null);
  const result = shallowRef<TResult | null>(null);
  const error = shallowRef<MutationClientError | null>(null);
  const committedRuntimeFailure = shallowRef<ManagerRuntimeSyncResource | null>(null);
  const refreshError = ref<string | null>(null);
  let generation = 0;
  let disposed = false;

  const pending = computed(
    () => phase.value === "PREVIEWING" || phase.value === "APPLYING",
  );
  const canApply = computed(
    () => phase.value === "READY" && preview.value !== null,
  );
  const needsRepreview = computed(() => phase.value === "STALE");

  function clearTerminalState(): void {
    result.value = null;
    error.value = null;
    committedRuntimeFailure.value = null;
    refreshError.value = null;
  }

  async function refreshAfterMutation(run: number): Promise<void> {
    if (!options.refresh || disposed || run !== generation) return;
    try {
      await options.refresh();
    } catch (cause) {
      if (!disposed && run === generation) {
        refreshError.value = normalizeMutationError(cause, "State refresh failed").message;
      }
    }
  }

  async function loadPreview(): Promise<TPreview | null> {
    if (disposed || pending.value) return null;
    const run = ++generation;
    clearTerminalState();
    preview.value = null;
    phase.value = "PREVIEWING";
    try {
      const value = await options.preview();
      if (disposed || run !== generation) return null;
      preview.value = value;
      phase.value = "READY";
      return value;
    } catch (cause) {
      if (disposed || run !== generation) return null;
      error.value = normalizeMutationError(cause);
      phase.value = "FAILED";
      return null;
    }
  }

  async function applyPreview(): Promise<TResult | null> {
    if (disposed || !canApply.value || pending.value || preview.value === null) return null;
    const acceptedPreview = preview.value;
    const run = ++generation;
    error.value = null;
    committedRuntimeFailure.value = null;
    refreshError.value = null;
    phase.value = "APPLYING";
    try {
      const value = await options.apply(acceptedPreview);
      if (disposed || run !== generation) return null;
      result.value = value;
      preview.value = null;
      await refreshAfterMutation(run);
      if (disposed || run !== generation) return null;
      phase.value = "APPLIED";
      return value;
    } catch (cause) {
      if (disposed || run !== generation) return null;
      const normalized = normalizeMutationError(cause);
      error.value = normalized;
      preview.value = null;
      if (normalized.committedRuntimeFailure) {
        committedRuntimeFailure.value = normalized.committedRuntimeFailure;
        await refreshAfterMutation(run);
        if (disposed || run !== generation) return null;
        phase.value = "COMMITTED";
      } else if (normalized.stateConflict) {
        await refreshAfterMutation(run);
        if (disposed || run !== generation) return null;
        phase.value = "STALE";
      } else {
        phase.value = "FAILED";
      }
      return null;
    }
  }

  function cancel(): boolean {
    if (disposed || phase.value === "APPLYING") return false;
    generation += 1;
    preview.value = null;
    clearTerminalState();
    phase.value = "IDLE";
    return true;
  }

  function dispose(): void {
    disposed = true;
    generation += 1;
    preview.value = null;
    clearTerminalState();
    phase.value = "IDLE";
  }

  return {
    phase: readonly(phase), preview: readonly(preview), result: readonly(result),
    error: readonly(error), committedRuntimeFailure: readonly(committedRuntimeFailure),
    refreshError: readonly(refreshError), pending, canApply, needsRepreview,
    loadPreview, applyPreview, cancel, dispose,
  };
}
