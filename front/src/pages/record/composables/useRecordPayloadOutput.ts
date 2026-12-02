import { ref, shallowRef } from "vue";
import type {
  RequestArtifactMetadata,
  RequestArtifactPathKind,
} from "@/services/types";
import type { ManagerArtifactDownload } from "@/services/managerArtifactTransport";
import type { PayloadAnalysisResultSlot } from "./useRecordPayloadAnalysis";
import {
  buildPayloadAnalysisExport,
  exportResultKind,
  payloadArtifactDownloadFilename,
  payloadExportBlob,
  payloadExportFilename,
  type BrowserBlobDownload,
} from "../payload-analysis/output.ts";
import type { RequestArtifactList } from "@/services/types";

const artifactPaths: Record<RequestArtifactMetadata["artifact_kind"], RequestArtifactPathKind> = {
  DOWNSTREAM_REQUEST: "downstream-request",
  UPSTREAM_REQUEST: "upstream-request",
  UPSTREAM_RESPONSE: "upstream-response",
  DOWNSTREAM_RESPONSE: "downstream-response",
};

export interface RecordPayloadOutputDependencies {
  downloadArtifact(options: {
    requestId: string;
    artifactKind: RequestArtifactPathKind;
    signal: AbortSignal;
  }): Promise<ManagerArtifactDownload>;
  saveBlob(download: BrowserBlobDownload): void;
  refreshMetadata?: () => Promise<void>;
  now?: () => Date;
}

function failureEvidence(cause: unknown): string {
  if (!cause || typeof cause !== "object") return "browser-save";
  const values = [
    "kind" in cause && typeof cause.kind === "string" ? cause.kind : null,
    "code" in cause && typeof cause.code === "number" ? cause.code : null,
  ].filter((value) => value !== null);
  if (values.length > 0) return values.join(" · ");
  return cause instanceof Error ? cause.name : "output-failure";
}

function needsMetadataRefresh(cause: unknown): boolean {
  return Boolean(
    cause &&
      typeof cause === "object" &&
      "metadataRefreshRequired" in cause &&
      cause.metadataRefreshRequired === true,
  );
}

export function useRecordPayloadOutput(
  dependencies: RecordPayloadOutputDependencies,
) {
  const activeDownload = shallowRef<{
    artifact: RequestArtifactMetadata;
    controller: AbortController;
  } | null>(null);
  const downloadError = ref<string | null>(null);
  const exportError = ref<string | null>(null);
  const lastDownloadedKind = ref<RequestArtifactMetadata["artifact_kind"] | null>(null);

  const cancelDownload = (): void => {
    activeDownload.value?.controller.abort();
    activeDownload.value = null;
  };

  const download = async (
    requestId: string,
    artifact: RequestArtifactMetadata,
  ): Promise<boolean> => {
    cancelDownload();
    downloadError.value = null;
    if (
      (artifact.capture_outcome !== "COMPLETE" &&
        artifact.capture_outcome !== "PARTIAL") ||
      artifact.object_state !== "PRESENT"
    ) {
      downloadError.value = "artifact-not-downloadable";
      return false;
    }
    const controller = new AbortController();
    const action = { artifact, controller };
    activeDownload.value = action;
    try {
      const response = await dependencies.downloadArtifact({
        requestId,
        artifactKind: artifactPaths[artifact.artifact_kind],
        signal: controller.signal,
      });
      if (activeDownload.value !== action || controller.signal.aborted) return false;
      try {
        dependencies.saveBlob({
          blob: response.blob,
          filename: payloadArtifactDownloadFilename(
            requestId,
            artifact,
            response.headers.contentDisposition,
          ),
        });
      } catch (cause: unknown) {
        throw { kind: "browser-save", cause };
      }
      lastDownloadedKind.value = artifact.artifact_kind;
      return true;
    } catch (cause: unknown) {
      if (controller.signal.aborted || activeDownload.value !== action) return false;
      downloadError.value = failureEvidence(cause);
      if (needsMetadataRefresh(cause)) await dependencies.refreshMetadata?.();
      return false;
    } finally {
      if (activeDownload.value === action) activeDownload.value = null;
    }
  };

  const exportResult = (
    slot: PayloadAnalysisResultSlot,
    metadata: RequestArtifactList,
  ): boolean => {
    exportError.value = null;
    try {
      const resultKind = exportResultKind(slot);
      if (!resultKind) throw new Error("result-not-exportable");
      const value = buildPayloadAnalysisExport({
        slot,
        metadata,
        generatedAt: (dependencies.now?.() ?? new Date()).toISOString(),
      });
      dependencies.saveBlob({
        blob: payloadExportBlob(value),
        filename: payloadExportFilename(slot.requestId, resultKind),
      });
      return true;
    } catch (cause: unknown) {
      exportError.value = cause instanceof Error ? cause.message : "browser-save";
      return false;
    }
  };

  const clearErrors = (): void => {
    downloadError.value = null;
    exportError.value = null;
  };

  const reset = (): void => {
    cancelDownload();
    clearErrors();
    lastDownloadedKind.value = null;
  };

  return {
    activeDownload,
    downloadError,
    exportError,
    lastDownloadedKind,
    download,
    exportResult,
    cancelDownload,
    clearErrors,
    reset,
    dispose: reset,
  };
}
