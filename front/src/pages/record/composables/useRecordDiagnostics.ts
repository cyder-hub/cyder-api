import { getCurrentScope, onScopeDispose, ref } from "vue";
import type { RequestDiagnosticFacts } from "@/services/types";
import { normalizeError } from "../../../utils/error.ts";

export interface RequestDiagnosticsApi {
  getRequestRecordDiagnostics: (requestId: string, signal?: AbortSignal) => Promise<RequestDiagnosticFacts>;
}

export function useRecordDiagnostics(translate: (key: string) => string, api: RequestDiagnosticsApi) {
  const facts = ref<RequestDiagnosticFacts | null>(null);
  const loading = ref(false);
  const error = ref<string | null>(null);
  const activeRequestId = ref("");
  let generation = 0;
  let active: AbortController | null = null;
  let disposed = false;

  const cancel = () => {
    ++generation;
    active?.abort();
    active = null;
    loading.value = false;
  };
  const reset = () => {
    cancel();
    facts.value = null;
    error.value = null;
    activeRequestId.value = "";
  };
  const load = async (requestId: string) => {
    if (disposed) return;
    reset();
    activeRequestId.value = requestId;
    const controller = new AbortController();
    active = controller;
    const current = generation;
    loading.value = true;
    try {
      const result = await api.getRequestRecordDiagnostics(requestId, controller.signal);
      if (current === generation && !controller.signal.aborted) facts.value = result;
    } catch (cause) {
      if (current === generation && !controller.signal.aborted) {
        error.value = normalizeError(cause, translate("recordPage.detail.fetchFailed")).message;
      }
    } finally {
      if (current === generation) {
        loading.value = false;
        active = null;
      }
    }
  };
  const dispose = () => { reset(); disposed = true; };
  if (getCurrentScope()) onScopeDispose(dispose);
  return { facts, loading, error, activeRequestId, load, reset, cancel, dispose, retry: () => activeRequestId.value && load(activeRequestId.value) };
}
