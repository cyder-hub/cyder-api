import { onBeforeUnmount, ref, shallowRef, type DeepReadonly } from "vue";

import type {
  LifecycleApplyResult,
  LifecyclePreviewData,
  LifecycleRuntimeSyncResource,
} from "@/services/types";
import { useLifecycleMutation } from "./useLifecycleMutation";

export interface LifecycleDialogIntent {
  title: string;
  description: string;
  confirmLabel: string;
  preview: () => Promise<LifecyclePreviewData>;
  apply: (preview: LifecyclePreviewData) => Promise<LifecycleApplyResult>;
  onApplied?: (result: LifecycleApplyResult) => Promise<unknown> | unknown;
  onCommitted?: (
    failure: DeepReadonly<LifecycleRuntimeSyncResource>,
  ) => Promise<unknown> | unknown;
}

export function useLifecycleDialog(refresh: () => Promise<unknown> | unknown) {
  const open = ref(false);
  const intent = shallowRef<LifecycleDialogIntent | null>(null);

  const mutation = useLifecycleMutation<
    LifecyclePreviewData,
    LifecycleApplyResult
  >({
    preview: async () => {
      if (!intent.value) throw new Error("Lifecycle dialog intent is missing");
      return intent.value.preview();
    },
    apply: async (preview) => {
      if (!intent.value) throw new Error("Lifecycle dialog intent is missing");
      return intent.value.apply(preview);
    },
    refresh,
  });

  async function show(nextIntent: LifecycleDialogIntent): Promise<void> {
    mutation.cancel();
    intent.value = nextIntent;
    open.value = true;
    await mutation.loadPreview();
  }

  async function confirm(): Promise<LifecycleApplyResult | null> {
    const activeIntent = intent.value;
    const result = await mutation.applyPreview();
    if (result && mutation.phase.value === "APPLIED") {
      await activeIntent?.onApplied?.(result);
      if (mutation.refreshError.value) return result;
      open.value = false;
      mutation.cancel();
      intent.value = null;
    } else if (
      mutation.phase.value === "COMMITTED" &&
      mutation.committedRuntimeFailure.value?.type === "LIFECYCLE"
    ) {
      await activeIntent?.onCommitted?.(
        mutation.committedRuntimeFailure.value,
      );
    }
    return result;
  }

  function close(): void {
    if (mutation.phase.value === "APPLYING") return;
    mutation.cancel();
    open.value = false;
    intent.value = null;
  }

  async function repreview(): Promise<void> {
    await mutation.loadPreview();
  }

  onBeforeUnmount(() => {
    mutation.dispose();
  });

  return {
    open,
    intent,
    mutation,
    show,
    confirm,
    close,
    repreview,
  };
}
