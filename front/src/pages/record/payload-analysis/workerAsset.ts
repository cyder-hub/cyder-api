export const REQUEST_PAYLOAD_ANALYSIS_WORKER_NAME =
  "cyder-request-payload-analysis";

export function createRequestPayloadAnalysisWorker(): Worker {
  return new Worker(
    new URL(
      "../../../workers/requestPayloadAnalysis.worker.ts",
      import.meta.url,
    ),
    {
      type: "module",
      name: REQUEST_PAYLOAD_ANALYSIS_WORKER_NAME,
    },
  );
}
