/** Closed browser measurements; timestamps are elapsed intervals, not CPU or paint. */
export interface ClientPerformanceSettings { enabled: boolean; slow_request_ms: number }
export type PerformanceOperation = "MANAGEMENT_STATISTICS" | "DASHBOARD" | "PROVIDER_RUNTIME" |
  "SELF_HOME" | "SELF_STATISTICS" | "SELF_CREDIT" | "RECORDS" | "COST_ANALYSIS";
export type PerformanceOutcome = "SUCCESS" | "FAILURE" | "TIMEOUT" | "CANCELLED" | "BUSY" | "REJECTED";
export interface ClientPerformanceEvent {
  kind: "HTTP" | "PAGE";
  operation: PerformanceOperation;
  correlation_id: string;
  parent_id: string | null;
  server_correlation_id: string | null;
  outcome: PerformanceOutcome;
  duration_us: number;
  stages: { stage: "HTTP" | "DATA_PROCESSING" | "DOM_UPDATE"; duration_us: number; count: 1 }[];
}
export interface ClientPerformanceBatch { events: ClientPerformanceEvent[]; dropped: number; dropped_unconfirmed: boolean; dropped_saturated:boolean }
export interface ClientPerformanceReceipt { enabled: boolean; accepted: number; dropped: number; reported_loss_accepted?:boolean }
export interface ClientPerformanceDependencies {
  now: () => number;
  uuid: () => string;
  schedule: (callback: () => void, delayMs: number) => unknown;
  cancel: (handle: unknown) => void;
  send: (batch: ClientPerformanceBatch, signal: AbortSignal) => Promise<ClientPerformanceReceipt>;
  diagnostic: (metadata: { operation: PerformanceOperation; outcome: PerformanceOutcome; duration_us: number }) => void;
}
export const CLIENT_QUEUE_ITEMS = 100;
export const CLIENT_QUEUE_BYTES = 64 * 1024;
export const CLIENT_BATCH_ITEMS = 20;
const MAX_EVENT_BYTES = 4096;
const MAX_LOSS = 1_000_000;
const MAX_DURATION_US = 3_600_000_000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
export const performanceUuid = (value: unknown): string | null => typeof value === "string" && UUID.test(value) ? value : null;
export const elapsedMicros = (start: number, end: number): number =>
  Math.max(0, Math.round((end - start) * 1000));

export function performanceOperation(url: unknown): PerformanceOperation | null {
  if (typeof url !== "string") return null;
  const path = url.split("?", 1)[0]!;
  if (path.startsWith("/api/admin/statistics/")) return "MANAGEMENT_STATISTICS";
  if (path.startsWith("/api/admin/system/")) return "DASHBOARD";
  if (path.startsWith("/api/admin/provider/runtime/")) return "PROVIDER_RUNTIME";
  if (path.startsWith("/api/admin/cost-analysis/")) return "COST_ANALYSIS";
  if (path.startsWith("/api/admin/request-records") || path.startsWith("/api/me/request-records")) return "RECORDS";
  if (["/api/me/overview", "/api/me/statistics/today", "/api/me/statistics/lifetime"].includes(path)) return "SELF_HOME";
  if (path.startsWith("/api/me/statistics/")) return "SELF_STATISTICS";
  if (path.startsWith("/api/me/credit-account")) return "SELF_CREDIT";
  return null;
}

export function createClientPerformanceCollector(deps: ClientPerformanceDependencies) {
  let generation = 0;
  let settings: ClientPerformanceSettings = { enabled: false, slow_request_ms: 1000 };
  let queue: { event: ClientPerformanceEvent; bytes: number }[] = [];
  let bytes = 0;
  let lost = 0;
  let lossUnconfirmed = false, lossSaturated = false;
  let timer: unknown = null;
  let flight: AbortController | null = null;
  let lastDiagnostic = -Infinity;
  const loss = (count: number) => { if (lost + count > MAX_LOSS) lossSaturated = true; lost = Math.min(MAX_LOSS, lost + count); };
  const stopTimer = () => { if (timer !== null) deps.cancel(timer); timer = null; };
  const schedule = () => {
    if (timer !== null || flight || !settings.enabled || (!queue.length && !lost)) return;
    timer = deps.schedule(() => { timer = null; void flush(); }, 5000);
  };
  const reset = (nextGeneration: number) => {
    stopTimer(); flight?.abort(); flight = null;
    queue = []; bytes = 0; lost = 0; generation = nextGeneration;
    lossUnconfirmed = false;lossSaturated = false;
    settings = { enabled: false, slow_request_ms: 1000 };
  };
  const configure = (next: ClientPerformanceSettings, expectedGeneration: number) => {
    if (generation !== expectedGeneration) reset(expectedGeneration);
    if (!next.enabled) { reset(expectedGeneration); return; }
    settings = { enabled: true, slow_request_ms: Number.isFinite(next.slow_request_ms) && next.slow_request_ms > 0
      ? next.slow_request_ms : 1000 };
  };
  const record = (event: ClientPerformanceEvent, expectedGeneration = generation) => {
    if (!settings.enabled || expectedGeneration !== generation) return false;
    if (!Number.isSafeInteger(event.duration_us) || event.duration_us > MAX_DURATION_US ||
      event.stages.some(stage => !Number.isSafeInteger(stage.duration_us) || stage.duration_us > MAX_DURATION_US)) {
      loss(1); schedule(); return false;
    }
    const size = new TextEncoder().encode(JSON.stringify(event)).byteLength;
    if (size > MAX_EVENT_BYTES || queue.length >= CLIENT_QUEUE_ITEMS || bytes + size > CLIENT_QUEUE_BYTES) {
      loss(1); schedule(); return false;
    }
    queue.push({ event, bytes: size }); bytes += size;
    const now = deps.now();
    if ((event.duration_us / 1000 >= settings.slow_request_ms || event.outcome !== "SUCCESS") && now - lastDiagnostic >= 60_000) {
      lastDiagnostic = now;
      deps.diagnostic({ operation: event.operation, outcome: event.outcome, duration_us: event.duration_us });
    }
    if (queue.length >= CLIENT_BATCH_ITEMS && !flight) void flush(); else schedule();
    return true;
  };
  async function flush() {
    if (!settings.enabled || flight || (!queue.length && !lost)) return;
    stopTimer();
    const items = queue.splice(0, CLIENT_BATCH_ITEMS);
    for (const item of items) bytes -= item.bytes;
    const reportedLoss = lost; lost = 0;
    const reportedUnconfirmed = lossUnconfirmed, reportedSaturated = lossSaturated;
    lossUnconfirmed = false; lossSaturated = false;
    const expected = generation;
    const owned = new AbortController(); flight = owned;
    try {
      const receipt = await deps.send({ events: items.map(item => item.event), dropped: reportedLoss,
        dropped_unconfirmed:reportedUnconfirmed,dropped_saturated:reportedSaturated }, owned.signal);
      if (expected !== generation || flight !== owned) return;
      if (!receipt.enabled) { reset(generation); return; }
      loss(receipt.dropped);
      if (receipt.reported_loss_accepted === false) {
        loss(reportedLoss); lossUnconfirmed ||= reportedUnconfirmed; lossSaturated ||= reportedSaturated;
      }
    } catch {
      if (expected === generation && flight === owned) { loss(items.length + reportedLoss);
        lossUnconfirmed = true;lossSaturated ||= reportedSaturated; }
    } finally {
      if (flight === owned) {
        flight = null;
        // Failed payloads are discarded. A loss-only failure never schedules
        // an endless upload/authentication retry; new work may report it later.
        if (queue.length) schedule();
      }
    }
  }
  const beginHttp = (url: unknown, parent?: unknown) => {
    const operation = performanceOperation(url);
    if (!operation || !settings.enabled) return null;
    return { operation, id: deps.uuid(), parent: performanceUuid(parent) ?? deps.uuid(),
      started: deps.now(), generation };
  };
  const finishHttp = (attempt: ReturnType<typeof beginHttp>, status: number | undefined,
    responseId?: unknown, cancelled = false, timedOut = false) => {
    if (!attempt) return;
    const duration_us = elapsedMicros(attempt.started, deps.now());
    const outcome: PerformanceOutcome = cancelled ? "CANCELLED" : status === 429 ? "BUSY"
      : timedOut || status === 408 || status === 504 ? "TIMEOUT" : status === undefined || status >= 500 ? "FAILURE"
      : status >= 400 ? "REJECTED" : "SUCCESS";
    record({ kind: "HTTP", operation: attempt.operation, correlation_id: attempt.id,
      parent_id: attempt.parent, server_correlation_id: performanceUuid(responseId), outcome,
      duration_us, stages: [{ stage: "HTTP", duration_us, count: 1 }] }, attempt.generation);
  };
  return { reset, configure, record, flush, beginHttp, finishHttp,
    snapshot: () => ({ enabled: settings.enabled, generation, queued: queue.length, bytes, lost, inFlight: flight !== null }) };
}
export type PerformanceHttpAttempt = ReturnType<ReturnType<typeof createClientPerformanceCollector>["beginHttp"]>;
