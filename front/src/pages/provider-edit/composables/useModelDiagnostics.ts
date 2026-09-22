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
  const activeRunCount = ref(0);
  const isRunning = computed(() => activeRunCount.value > 0);
  const runner = new DiagnosticRunner({
    execute: (item, signal) => executeModelDiagnostic(
      item.providerId,
      item.executionCredential,
      signal,
    ),
    onChange: (state) => itemStates.set(`${state.groupId}:${state.id}`, state),
  });

  const start = (groupId: string, items: DiagnosticRunItem[]) =>
    runner.startGroup(groupId, items);
  const cancel = (groupId: string) => {
    planControllers.get(groupId)?.abort();
    planControllers.delete(groupId);
    generations.set(groupId, (generations.get(groupId) ?? 0) + 1);
    runner.cancelGroup(groupId);
  };

  const prepareAndStart = async (
    groupId: string,
    providerId: number,
    selection: Omit<ModelDiagnosticPlanRequest, "intent" | "preview_fingerprint">,
    options: PrepareAndStartOptions = {},
  ): Promise<{ preview: ModelDiagnosticPlan; prepared: ModelDiagnosticPlan; summary: DiagnosticRunSummary }> => {
    activeRunCount.value += 1;
    try {
      cancel(groupId);
      const generation = (generations.get(groupId) ?? 0) + 1;
      generations.set(groupId, generation);
      const controller = new AbortController();
      planControllers.set(groupId, controller);
      let preview: ModelDiagnosticPlan;
      let prepared: ModelDiagnosticPlan;
      try {
        preview = options.preview ?? await planModelDiagnostics(
          providerId,
          { ...selection, intent: "PREVIEW" },
          controller.signal,
        );
        if (generations.get(groupId) !== generation) throw new DOMException("Superseded", "AbortError");
        if (!options.preview) options.onPreview?.(preview);
        prepared = await planModelDiagnostics(
          providerId,
          { ...selection, intent: "PREPARE", preview_fingerprint: preview.fingerprint },
          controller.signal,
        );
        if (generations.get(groupId) !== generation) throw new DOMException("Superseded", "AbortError");
      } finally {
        if (planControllers.get(groupId) === controller) planControllers.delete(groupId);
      }
      options.onPrepared?.(prepared);
      const items = prepared.items
        .filter((item) => item.executable && item.execution_credential && item.provider_credential_id !== null)
        .map((item) => ({
          id: diagnosticPlanItemId(item),
          providerId,
          consumerApiKeyId: prepared.consumer.api_key_id,
          executionCredential: item.execution_credential as string,
        }));
      const summary = await runner.startGroup(groupId, items);
      return { preview, prepared, summary };
    } finally {
      activeRunCount.value -= 1;
    }
  };

  const dispose = () => {
    for (const controller of planControllers.values()) controller.abort();
    planControllers.clear();
    runner.dispose();
  };
  onBeforeUnmount(dispose);
  return { itemStates, isRunning, start, cancel, prepareAndStart, dispose };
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
