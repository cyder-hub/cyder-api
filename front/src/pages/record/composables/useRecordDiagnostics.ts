import { ref } from "vue";
import type { RequestDiagnosticTimeline } from "@/services/types";
import { normalizeError } from "../../../utils/error.ts";

export interface RequestRecordDiagnosticsApi {
  getRequestRecordDiagnostics: (
    requestId: string,
  ) => Promise<RequestDiagnosticTimeline>;
}

interface InFlightDiagnosticsRequest {
  requestId: string;
  promise: Promise<void>;
}

export const useRecordDiagnostics = (
  translate: (key: string) => string,
  api: RequestRecordDiagnosticsApi,
) => {
  const loading = ref(false);
  const error = ref<string | null>(null);
  const diagnostics = ref<RequestDiagnosticTimeline | null>(null);
  const activeRequestId = ref("");
  let requestGeneration = 0;
  let settledRequestId = "";
  let inFlight: InFlightDiagnosticsRequest | null = null;

  const load = (requestId: string, force = false): Promise<void> => {
    const normalizedRequestId = requestId.trim();
    if (!normalizedRequestId) {
      reset();
      return Promise.resolve();
    }
    if (inFlight?.requestId === normalizedRequestId) return inFlight.promise;
    if (!force && settledRequestId === normalizedRequestId) {
      return Promise.resolve();
    }

    const switchingRequest = activeRequestId.value !== normalizedRequestId;
    const generation = ++requestGeneration;
    activeRequestId.value = normalizedRequestId;
    settledRequestId = "";
    loading.value = true;
    error.value = null;
    if (switchingRequest) diagnostics.value = null;

    const promise = api
      .getRequestRecordDiagnostics(normalizedRequestId)
      .then((result) => {
        if (
          generation === requestGeneration &&
          activeRequestId.value === normalizedRequestId
        ) {
          diagnostics.value = result;
          settledRequestId = normalizedRequestId;
        }
      })
      .catch((cause: unknown) => {
        if (
          generation === requestGeneration &&
          activeRequestId.value === normalizedRequestId
        ) {
          diagnostics.value = null;
          error.value = normalizeError(
            cause,
            translate("recordPage.diagnostics.fetchFailed"),
          ).message;
          settledRequestId = normalizedRequestId;
        }
      })
      .finally(() => {
        if (
          generation === requestGeneration &&
          activeRequestId.value === normalizedRequestId
        ) {
          loading.value = false;
        }
        if (inFlight?.promise === promise) inFlight = null;
      });
    inFlight = { requestId: normalizedRequestId, promise };
    return promise;
  };

  const retry = () =>
    activeRequestId.value
      ? load(activeRequestId.value, true)
      : Promise.resolve();

  const reset = () => {
    requestGeneration += 1;
    settledRequestId = "";
    inFlight = null;
    activeRequestId.value = "";
    loading.value = false;
    error.value = null;
    diagnostics.value = null;
  };

  return {
    loading,
    error,
    diagnostics,
    activeRequestId,
    load,
    retry,
    reset,
  };
};
