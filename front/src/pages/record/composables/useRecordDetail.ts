import { getCurrentScope, onScopeDispose, ref } from "vue";
import type { RequestRecordDetail } from "@/services/types";
import { normalizeError } from "../../../utils/error.ts";

export interface RequestRecordDetailApi {
  getRequestRecordDetail: (requestId: string, signal?: AbortSignal) => Promise<RequestRecordDetail>;
}

export const useRecordDetail = (
  translate: (key: string) => string,
  api: RequestRecordDetailApi,
) => {
  const loading = ref(false);
  const error = ref<string | null>(null);
  const record = ref<RequestRecordDetail | null>(null);
  const activeRequestId = ref("");
  let requestGeneration = 0;
  let active: AbortController | null = null;
  let disposed = false;

  const load = async (requestId: string) => {
    if (disposed) return;
    active?.abort();
    const controller = new AbortController();
    active = controller;
    const generation = ++requestGeneration;
    activeRequestId.value = requestId;
    loading.value = true;
    error.value = null;
    record.value = null;
    try {
      const detail = await api.getRequestRecordDetail(requestId, controller.signal);
      if (generation === requestGeneration && !controller.signal.aborted) record.value = detail;
    } catch (cause: unknown) {
      if (generation === requestGeneration && !controller.signal.aborted) {
        error.value = normalizeError(
          cause,
          translate("recordPage.detail.fetchFailed"),
        ).message;
      }
    } finally {
      if (generation === requestGeneration) { loading.value = false; active = null; }
    }
  };

  const reset = () => {
    requestGeneration += 1;
    active?.abort();
    active = null;
    activeRequestId.value = "";
    loading.value = false;
    error.value = null;
    record.value = null;
  };

  const retry = () => activeRequestId.value && load(activeRequestId.value);
  const dispose = () => { reset(); disposed = true; };
  if (getCurrentScope()) onScopeDispose(dispose);

  return { loading, error, record, activeRequestId, load, retry, reset, dispose };
};
