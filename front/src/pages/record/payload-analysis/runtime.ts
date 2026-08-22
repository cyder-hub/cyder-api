import { readManagerArtifact } from "../../../services/managerArtifactRuntime.ts";
import { detectPayloadAnalysisCapabilities } from "./capabilities.ts";
import { createRequestPayloadAnalysisWorker } from "./workerAsset.ts";
import { createPayloadAnalysisWorkerClient } from "./workerClient.ts";
import type { PayloadAnalysisProgressMessage } from "./contracts.ts";

export function createBrowserPayloadAnalysisWorkerClient(
  onProgress?: (progress: PayloadAnalysisProgressMessage) => void,
) {
  return createPayloadAnalysisWorkerClient({
    now: () => performance.now(),
    timer: {
      set: (callback, delayMs) => globalThis.setTimeout(callback, delayMs),
      clear: (handle) => globalThis.clearTimeout(handle as number),
    },
    capabilities: () => detectPayloadAnalysisCapabilities(),
    createWorker: () => createRequestPayloadAnalysisWorker(),
    readArtifact: readManagerArtifact,
    onProgress,
  });
}
