import { selfQueryReason } from "../services/selfErrors.ts";
import type { SelfQueryReason } from "../services/types/selfErrors.ts";

const cancelled = () => new DOMException("Read cancelled", "AbortError");

/** Owned by one mounted personal page, including its dialogs and option lists. */
export function createPersonalReadQueue() {
  type Job = { start(): void; cancel(): void };
  const waiting: Job[] = [];
  const active = new Set<Job>();
  let paused = false;
  function pump() {
    while (!paused && active.size < 2 && waiting.length) waiting.shift()!.start();
  }
  function run<T>(read: (signal: AbortSignal) => Promise<T>, signal: AbortSignal): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      const owned = new AbortController();
      let done = false;
      function finish(value: T | undefined, error?: unknown) {
        if (done) return;
        done = true;
        signal.removeEventListener("abort", job.cancel);
        if (error !== undefined) reject(error); else resolve(value as T);
      }
      const job: Job = {
        start() {
          active.add(job);
          // Hold the slot until the transport settles, even if it ignores abort.
          let result: Promise<T>;
          try { result = read(owned.signal); } catch (error) { result = Promise.reject(error); }
          void result.then(value => finish(value), error => finish(undefined, error)).finally(() => {
            active.delete(job); pump();
          });
        },
        cancel() {
          owned.abort();
          const index = waiting.indexOf(job);
          if (index >= 0) waiting.splice(index, 1);
          finish(undefined, cancelled());
        },
      };
      if (signal.aborted || paused) { job.cancel(); return; }
      signal.addEventListener("abort", job.cancel, { once: true });
      waiting.push(job); pump();
    });
  }
  return {
    run,
    pause() { paused = true; [...waiting, ...active].forEach(job => job.cancel()); },
    resume() { paused = false; pump(); },
  };
}
export type PersonalReadQueue = ReturnType<typeof createPersonalReadQueue>;
export type PersonalReadStatus = "idle" | "loading" | "success" | "failure" | "interrupted" | "dependency" | "unavailable";
export interface PersonalReadValue<T> { data: T | null; status: PersonalReadStatus; reason: SelfQueryReason }
export interface PersonalReadScope { generation(): number; blocked(): boolean }
export interface PersonalPageMeasurement { parent_id: string; ready(): void; finish(outcome: "SUCCESS" | "FAILURE" | "CANCELLED"): void }
export const readTerminal = (status: PersonalReadStatus) => ["success", "failure", "dependency", "unavailable"].includes(status);

/** Each block owns its cancellation and attempt fence; no results survive reset. */
export function createPersonalReadBlock<T>(scope: PersonalReadScope, changed: () => void, queue?: PersonalReadQueue) {
  const state: PersonalReadValue<T> = { data: null, status: "idle", reason: "UNAVAILABLE" };
  let request: AbortController | null = null;
  let attempt = 0;
  function interrupt(notifyChange = true) {
    attempt++;
    request?.abort(); request = null;
    if (state.status === "loading") state.status = "interrupted";
    if (notifyChange) changed();
  }
  function reset(status: PersonalReadStatus = "idle", keepData = false) {
    interrupt(false); if (!keepData) state.data = null; state.status = status; state.reason = "UNAVAILABLE"; changed();
  }
  async function read(fetch: (signal: AbortSignal) => Promise<T>) {
    if (scope.blocked() || !["idle", "interrupted"].includes(state.status)) return;
    const controller = new AbortController(), generation = scope.generation(), version = ++attempt;
    request = controller; state.status = "loading"; changed();
    const valid = () => version === attempt && !controller.signal.aborted && generation === scope.generation() && !scope.blocked();
    try {
      const value = await (queue ? queue.run(fetch, controller.signal) : fetch(controller.signal));
      if (valid()) { state.data = value; state.status = "success"; }
      else if (version === attempt) state.status = "interrupted";
    } catch (error) {
      if (valid()) { state.status = "failure"; state.reason = selfQueryReason(error); }
      else if (version === attempt) state.status = "interrupted";
    } finally {
      if (version === attempt) { request = null; changed(); }
    }
  }
  return { state, read, reset, interrupt };
}
