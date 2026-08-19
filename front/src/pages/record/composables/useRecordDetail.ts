import { ref } from "vue";
import type { RequestRecordDetail } from "@/services/types";
import { normalizeError } from "../../../utils/error.ts";

export interface RequestRecordDetailApi {
  getRequestRecordDetail: (requestId: string) => Promise<RequestRecordDetail>;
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

  const load = async (requestId: string) => {
    const generation = ++requestGeneration;
    activeRequestId.value = requestId;
    loading.value = true;
    error.value = null;
    record.value = null;
    try {
      const detail = await api.getRequestRecordDetail(requestId);
      if (generation === requestGeneration) record.value = detail;
    } catch (cause: unknown) {
      if (generation === requestGeneration) {
        error.value = normalizeError(
          cause,
          translate("recordPage.detail.fetchFailed"),
        ).message;
      }
    } finally {
      if (generation === requestGeneration) loading.value = false;
    }
  };

  const reset = () => {
    requestGeneration += 1;
    activeRequestId.value = "";
    loading.value = false;
    error.value = null;
    record.value = null;
  };

  const retry = () => activeRequestId.value && load(activeRequestId.value);

  return { loading, error, record, activeRequestId, load, retry, reset };
};
