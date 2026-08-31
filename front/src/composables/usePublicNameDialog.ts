import { onBeforeUnmount, ref, shallowRef } from "vue";

import type { LogicalPublicNameMutationPreview } from "@/services/types";
import { useLifecycleMutation } from "./useLifecycleMutation";

export interface PublicNameDialogIntent {
  title: string;
  description: string;
  confirmLabel: string;
  classification?: "FAMILY_UNCHANGED" | "PURE_ADDITION" | "DESTRUCTIVE";
  preview: () => Promise<LogicalPublicNameMutationPreview>;
  apply: (preview: LogicalPublicNameMutationPreview) => Promise<unknown>;
  onApplied?: (result: unknown) => Promise<unknown> | unknown;
  onCommitted?: () => Promise<unknown> | unknown;
}

export function usePublicNameDialog(
  refresh: () => Promise<unknown> | unknown,
) {
  const open = ref(false);
  const intent = shallowRef<PublicNameDialogIntent | null>(null);
  const mutation = useLifecycleMutation<
    LogicalPublicNameMutationPreview,
    unknown
  >({
    preview: async () => {
      if (!intent.value) throw new Error("Public-name dialog intent is missing");
      return intent.value.preview();
    },
    apply: async (preview) => {
      if (!intent.value) throw new Error("Public-name dialog intent is missing");
      return intent.value.apply(preview);
    },
    refresh,
  });

  async function show(nextIntent: PublicNameDialogIntent): Promise<void> {
    mutation.cancel();
    intent.value = nextIntent;
    open.value = true;
    await mutation.loadPreview();
  }

  async function confirm(): Promise<unknown> {
    const activeIntent = intent.value;
    const result = await mutation.applyPreview();
    if (mutation.phase.value === "APPLIED") {
      await activeIntent?.onApplied?.(result);
      if (!mutation.refreshError.value) close();
    } else if (mutation.phase.value === "COMMITTED") {
      await activeIntent?.onCommitted?.();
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

  onBeforeUnmount(mutation.dispose);

  return { open, intent, mutation, show, confirm, close, repreview };
}
