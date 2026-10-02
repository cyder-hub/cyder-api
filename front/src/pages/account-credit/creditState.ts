import { selfQueryReason } from "../../services/selfErrors.ts";
import type { SelfQueryReason } from "../../services/types/selfErrors";
import type { SelfCreditSummary, SelfCreditTransactions } from "../../services/types/selfCredit";

export interface SelfCreditDependencies {
  summary(signal: AbortSignal): Promise<SelfCreditSummary>;
  transactions(cursor: string | null, signal: AbortSignal): Promise<SelfCreditTransactions>;
  generation(): number;
  blocked(): boolean;
}
export interface SelfCreditState {
  summary: SelfCreditSummary | null;
  ledger: SelfCreditTransactions | null;
  page: number;
  highestPage: number;
  navigationExtent: number;
  summaryLoading: boolean;
  ledgerLoading: boolean;
  summaryFailed: boolean; summaryReason: SelfQueryReason;
  ledgerFailed: boolean; ledgerReason: SelfQueryReason;
  failedPage: number | null;
}

export function createSelfCreditState(deps: SelfCreditDependencies, changed: () => void = () => {}) {
  const state: SelfCreditState = { summary: null, ledger: null, page: 1, highestPage: 1, navigationExtent: 0, summaryLoading: false, ledgerLoading: false, summaryFailed: false, summaryReason: "UNAVAILABLE", ledgerFailed: false, ledgerReason: "UNAVAILABLE", failedPage: null };
  const pages = new Map<number, SelfCreditTransactions>();
  const cursors = new Map<number, string | null>([[1, null]]);
  let cutoff: number | null = null;
  let series = 0;
  let summaryRequest: AbortController | null = null;
  let ledgerRequest: AbortController | null = null;

  async function summary(): Promise<void> {
    if (deps.blocked()) return;
    summaryRequest?.abort(); const current = new AbortController(); summaryRequest = current;
    const generation = deps.generation(); state.summaryLoading = true; state.summaryFailed = false; state.summaryReason = "UNAVAILABLE"; changed();
    try {
      const value = await deps.summary(current.signal);
      if (!current.signal.aborted && summaryRequest === current && generation === deps.generation() && !deps.blocked()) state.summary = value;
    } catch (error) { if (!current.signal.aborted && summaryRequest === current && generation === deps.generation() && !deps.blocked()) { state.summaryFailed = true; state.summaryReason = selfQueryReason(error); } }
    finally { if (summaryRequest === current) { summaryRequest = null; state.summaryLoading = false; changed(); } }
  }

  async function readPage(page: number): Promise<void> {
    if (deps.blocked() || !cursors.has(page)) return;
    ledgerRequest?.abort(); const current = new AbortController(); ledgerRequest = current;
    const generation = deps.generation(), startedSeries = series;
    state.ledgerLoading = true; state.ledgerFailed = false; state.ledgerReason = "UNAVAILABLE"; state.failedPage = null; changed();
    try {
      const value = await deps.transactions(cursors.get(page) ?? null, current.signal);
      if (current.signal.aborted || ledgerRequest !== current || generation !== deps.generation() || series !== startedSeries || deps.blocked()) return;
      if (cutoff !== null && value.as_of_ms !== cutoff) { state.ledgerFailed = true; state.failedPage = page; return; }
      cutoff = value.as_of_ms; pages.set(page, value); state.ledger = value; state.page = page;
      state.highestPage = Math.max(state.highestPage, page);
      if (value.next_cursor) cursors.set(page + 1, value.next_cursor);
      else cursors.delete(page + 1);
      if (page === state.highestPage) {
        // reka-ui receives the known navigable extent plus one next-page
        // sentinel. This is never displayed as a ledger transaction total.
        state.navigationExtent = (page - 1) * 50 + value.items.length + (value.next_cursor ? 1 : 0);
      }
      // Bound retained row objects to twenty pages; cursor positions are small.
      if (pages.size > 20) { const oldest = [...pages.keys()].find((key) => key !== page); if (oldest !== undefined) pages.delete(oldest); }
    } catch (error) { if (!current.signal.aborted && ledgerRequest === current && generation === deps.generation() && series === startedSeries && !deps.blocked()) { state.ledgerFailed = true; state.ledgerReason = selfQueryReason(error); state.failedPage = page; } }
    finally { if (ledgerRequest === current) { ledgerRequest = null; state.ledgerLoading = false; changed(); } }
  }

  async function refresh(): Promise<void> {
    if (deps.blocked()) return;
    ledgerRequest?.abort(); series++; cutoff = null; pages.clear(); cursors.clear(); cursors.set(1, null);
    state.ledger = null; state.page = 1; state.highestPage = 1; state.navigationExtent = 0; changed();
    await Promise.all([summary(), readPage(1)]);
  }
  async function page(value: number): Promise<void> {
    if (deps.blocked() || state.ledgerLoading || value < 1 || !Number.isInteger(value)) return;
    if (value === 1) { await refresh(); return; }
    const cached = pages.get(value);
    if (cached) { state.ledger = cached; state.page = value; state.ledgerFailed = false; state.ledgerReason = "UNAVAILABLE"; state.failedPage = null; changed(); }
    else await readPage(value);
  }
  async function retryPage(): Promise<void> { await readPage(state.failedPage ?? state.page); }
  async function poll(): Promise<void> { if (state.page === 1 && !state.ledgerLoading) await refresh(); else await summary(); }
  function pause(): void { summaryRequest?.abort(); ledgerRequest?.abort(); summaryRequest = null; ledgerRequest = null; state.summaryLoading = false; state.ledgerLoading = false; changed(); }
  function clear(): void { pause(); series++; cutoff = null; pages.clear(); cursors.clear(); cursors.set(1, null); state.summary = null; state.ledger = null; state.page = 1; state.highestPage = 1; state.navigationExtent = 0; state.summaryFailed = false; state.summaryReason = "UNAVAILABLE"; state.ledgerFailed = false; state.ledgerReason = "UNAVAILABLE"; state.failedPage = null; changed(); }
  return { state, summary, refresh, page, retryPage, poll, pause, clear };
}
