import { createPayloadAnalysisWorkerProtocolRuntime } from "../pages/record/payload-analysis/workerProtocolRuntime.ts";
import type { PayloadAnalysisWorkerOutputMessage } from "../pages/record/payload-analysis/contracts.ts";

interface PayloadAnalysisWorkerScope {
  addEventListener(
    type: "message",
    listener: (event: MessageEvent<unknown>) => void,
  ): void;
  postMessage(message: PayloadAnalysisWorkerOutputMessage): void;
}

const scope = globalThis as unknown as PayloadAnalysisWorkerScope;
const runtime = createPayloadAnalysisWorkerProtocolRuntime({
  now: () => performance.now(),
  timer: {
    set: (callback, delayMs) => globalThis.setTimeout(callback, delayMs),
    clear: (handle) => globalThis.clearTimeout(handle as number),
  },
  emit: (message) => scope.postMessage(message),
});

scope.addEventListener("message", (event) => runtime.handleMessage(event.data));

export {};
