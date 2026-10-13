import { currentAccountGeneration, onAccountScopeChange } from "./accountScope.ts";
import { createClientPerformanceCollector, type ClientPerformanceSettings,
  type ClientPerformanceBatch, type ClientPerformanceReceipt, type PerformanceOperation,
  type PerformanceOutcome, elapsedMicros } from "./performanceState.ts";
import { nextTick } from "vue";

let upload: ((batch: ClientPerformanceBatch, signal: AbortSignal) => Promise<ClientPerformanceReceipt>) | null = null;
function uuid() {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6]! & 15) | 64; bytes[8] = (bytes[8]! & 63) | 128;
  const hex = [...bytes].map(value => value.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0,8)}-${hex.slice(8,12)}-${hex.slice(12,16)}-${hex.slice(16,20)}-${hex.slice(20)}`;
}
export const performanceCollector = createClientPerformanceCollector({
  now: () => performance.now(), uuid,
  schedule: (callback, delayMs) => window.setTimeout(callback, delayMs),
  cancel: handle => window.clearTimeout(handle as number),
  send: (batch, signal) => upload ? upload(batch, signal) : Promise.reject(new Error("performance upload unavailable")),
  diagnostic: metadata => console.warn("cyder browser measurement", metadata),
});
onAccountScopeChange(generation => performanceCollector.reset(generation));
export function registerPerformanceUploader(uploader: NonNullable<typeof upload>) { upload = uploader; }
export function configurePerformanceClient(settings: ClientPerformanceSettings) {
  performanceCollector.configure(settings, currentAccountGeneration());
}

/** Vue's DOM patch completion includes scheduler time; it does not measure paint. */
export function beginPageMeasurement(operation: PerformanceOperation) {
  if (!performanceCollector.snapshot().enabled) return null;
  const parent_id = uuid(), generation = currentAccountGeneration(), started = performance.now();
  let ready: number | null = null, finished = false;
  return { parent_id,
    ready: () => { ready = performance.now(); },
    finish: (outcome: PerformanceOutcome) => {
      if (finished) return; finished = true;
      const processingEnd = performance.now();
      void nextTick().then(() => {
        const ended = performance.now();
        performanceCollector.record({ kind:"PAGE", operation, correlation_id:parent_id,
          parent_id:null, server_correlation_id:null, outcome,
          duration_us:elapsedMicros(started,ended), stages:ready === null ? [] : [
            { stage:"DATA_PROCESSING",duration_us:elapsedMicros(ready,processingEnd),count:1 },
            { stage:"DOM_UPDATE",duration_us:elapsedMicros(processingEnd,ended),count:1 },
          ] },generation);
      });
    },
  };
}
