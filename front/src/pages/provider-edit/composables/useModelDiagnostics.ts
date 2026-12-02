import { computed, onBeforeUnmount, ref, shallowReactive } from "vue";

import { executeModelDiagnostic, planModelDiagnostics } from "@/services/modelDiagnostics";
import type { ModelDiagnosticPlan, ModelDiagnosticPlanRequest } from "@/services/types";
import type {
  DiagnosticRunItem,
  DiagnosticRunItemState,
  DiagnosticRunSummary,
} from "./diagnosticRunner";
import { DiagnosticRunner } from "./diagnosticRunner";

interface PrepareAndStartOptions {
  preview?: ModelDiagnosticPlan;
  onPreview?: (preview: ModelDiagnosticPlan) => void;
  onPrepared?: (prepared: ModelDiagnosticPlan) => void;
}

export function useModelDiagnostics() {
  const itemStates = shallowReactive(new Map<string, DiagnosticRunItemState>());
  const planControllers = new Map<string, AbortController>();
  const generations = new Map<string, number>();
  let disposed = false;
  const activeRunCount = ref(0);
  const isRunning = computed(() => activeRunCount.value > 0);
  const runner = new DiagnosticRunner({
    execute: (item, signal) => executeModelDiagnostic(
      item.providerId,
      item.executionCredential,
      signal,
    ),
    onChange: (state) => itemStates.set(`${state.groupId}:${state.id}`, state),
    onConnectionError: () => cancelAll(),
  });

  const start = (groupId: string, items: DiagnosticRunItem[]) =>
    runner.startGroup(groupId, items);
  const cancel = (groupId: string, { preserveSummary = false }: { preserveSummary?: boolean } = {}) => {
    planControllers.get(groupId)?.abort();
    planControllers.delete(groupId);
    if (!preserveSummary) generations.set(groupId, (generations.get(groupId) ?? 0) + 1);
    runner.cancelGroup(groupId);
  };

  const prepareAndStart = async (
    groupId: string,
    providerId: number,
    selection: Omit<ModelDiagnosticPlanRequest, "intent" | "preview_fingerprint">,
    options: PrepareAndStartOptions = {},
  ): Promise<{ preview: ModelDiagnosticPlan; prepared: ModelDiagnosticPlan; summary: DiagnosticRunSummary }> => {
    if (disposed) throw new DOMException("Disposed", "AbortError");
    activeRunCount.value += 1;
    try {
      cancel(groupId);
      const generation = (generations.get(groupId) ?? 0) + 1;
      generations.set(groupId, generation);
      const controller = new AbortController();
      planControllers.set(groupId, controller);
      const assertCurrent = () => {
        if (disposed || controller.signal.aborted || generations.get(groupId) !== generation) {
          throw new DOMException("Superseded", "AbortError");
        }
      };
      let preview: ModelDiagnosticPlan;
      let prepared: ModelDiagnosticPlan;
      try {
        preview = options.preview ?? await planModelDiagnostics(
          providerId,
          { ...selection, intent: "PREVIEW" },
          controller.signal,
        );
        assertCurrent();
        if (!options.preview) options.onPreview?.(preview);
        assertCurrent();
        prepared = await planModelDiagnostics(
          providerId,
          { ...selection, intent: "PREPARE", preview_fingerprint: preview.fingerprint },
          controller.signal,
        );
        assertCurrent();
      } catch (error) {
        assertCurrent();
        throw error;
      } finally {
        if (planControllers.get(groupId) === controller) planControllers.delete(groupId);
      }
      options.onPrepared?.(prepared);
      assertCurrent();
      const items = prepared.items
        .filter((item) => item.executable && item.execution_credential && item.provider_credential_id !== null)
        .map((item) => ({
          id: diagnosticPlanItemId(item),
          providerId,
          consumerApiKeyId: prepared.consumer.api_key_id,
          executionCredential: item.execution_credential as string,
        }));
      const summary = await runner.startGroup(groupId, items);
      assertCurrent();
      return { preview, prepared, summary };
    } finally {
      activeRunCount.value -= 1;
    }
  };

  const cancelAll = () => {
    for (const groupId of generations.keys()) cancel(groupId);
    runner.cancelAll();
  };
  const dispose = () => {
    disposed = true;
    cancelAll();
    runner.dispose();
    if (typeof window !== "undefined") window.removeEventListener("pagehide", cancelAll);
  };
  if (typeof window !== "undefined") window.addEventListener("pagehide", cancelAll);
  onBeforeUnmount(dispose);
  return { itemStates, isRunning, start, cancel, cancelAll, prepareAndStart, dispose };
}

export type ModelDiagnosticsController = ReturnType<typeof useModelDiagnostics>;

export const diagnosticPlanItemId = (item: ModelDiagnosticPlan["items"][number]) =>
  [
    item.model_id,
    item.provider_credential_id ?? "none",
    item.api.channel_type,
    item.api.api_id,
    item.case_id,
  ].join(":");
