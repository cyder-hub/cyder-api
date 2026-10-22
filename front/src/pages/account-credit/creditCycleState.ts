import { selfQueryReason } from "../../services/selfErrors.ts";
import type { SelfQueryReason } from "../../services/types/selfErrors";
import type { SelfCreditCycles } from "../../services/types/selfCredit";

export interface CreditCycleDependencies {
  read(cursor: string | null, signal: AbortSignal): Promise<SelfCreditCycles>;
  generation(): number;
  blocked(): boolean;
}

export function createCreditCycleState(deps: CreditCycleDependencies, changed: () => void = () => {}) {
  const state = { result: null as SelfCreditCycles | null, page: 1, navigationExtent: 0, loading: false, failed: false, reason: "UNAVAILABLE" as SelfQueryReason, failedPage: null as number | null };
  const cursors = new Map<number, string | null>([[1, null]]);
  let request: AbortController | null = null;
  let cutoff: number | null = null;
  let series = 0;
  let highestPage = 1;

  async function readPage(page: number): Promise<void> {
    if (deps.blocked() || state.loading || !cursors.has(page)) return;
    const current = new AbortController(); request = current;
    const generation = deps.generation(), startedSeries = series;
    state.loading = true; state.failed = false; state.failedPage = null; changed();
    try {
      const result = await deps.read(cursors.get(page) ?? null, current.signal);
      if (current.signal.aborted || request !== current || generation !== deps.generation() || series !== startedSeries || deps.blocked()) return;
      if (cutoff !== null && result.as_of_ms !== cutoff) { state.failed = true; state.reason = "UNAVAILABLE"; state.failedPage = page; return; }
      cutoff = result.as_of_ms; state.result = result; state.page = page; highestPage = Math.max(highestPage, page);
      if (result.next_cursor) cursors.set(page + 1, result.next_cursor); else cursors.delete(page + 1);
      // Navigable extent only; the API does not return a global cycle count.
      if (page === highestPage) state.navigationExtent = (page - 1) * 50 + result.items.length + (result.next_cursor ? 1 : 0);
    } catch (error) {
      if (!current.signal.aborted && request === current && generation === deps.generation() && series === startedSeries && !deps.blocked()) {
        state.failed = true; state.reason = selfQueryReason(error); state.failedPage = page;
      }
    } finally { if (request === current) { request = null; state.loading = false; changed(); } }
  }
  async function refresh(): Promise<void> {
    if (deps.blocked() || state.loading) return;
    series++; cutoff = null; cursors.clear(); cursors.set(1, null); highestPage = 1;
    state.result = null; state.page = 1; state.navigationExtent = 0; changed();
    await readPage(1);
  }
  async function page(value: number): Promise<void> {
    if (!Number.isInteger(value) || value < 1 || state.loading || deps.blocked()) return;
    if (value === 1) await refresh(); else await readPage(value);
  }
  function pause(): void { request?.abort(); request = null; state.loading = false; changed(); }
  function clear(): void {
    pause(); series++; cutoff = null; cursors.clear(); cursors.set(1, null); highestPage = 1;
    state.result = null; state.page = 1; state.navigationExtent = 0; state.failed = false; state.failedPage = null; state.reason = "UNAVAILABLE"; changed();
  }
  return { state, refresh, page, retry: () => readPage(state.failedPage ?? state.page), pause, clear };
}
