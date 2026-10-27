import { selfQueryReason } from "../../services/selfErrors.ts";
import type { SelfQueryReason } from "../../services/types/selfErrors";
import type { SelfStatisticsContext, SelfStatisticsContextInput, SelfStatisticsFilters, SelfStatisticsGrouping, SelfStatisticsOption, SelfStatisticsOptionKind, SelfStatisticsPage, SelfStatisticsPreset, SelfStatisticsUsage, SelfStatisticsUsageInput } from "../../services/types/selfStatistics";

export interface SelfStatisticsDependencies {
  usage(input: SelfStatisticsUsageInput, signal: AbortSignal, parent?:string): Promise<SelfStatisticsUsage>;
  context(input: SelfStatisticsContextInput, signal: AbortSignal): Promise<SelfStatisticsContext>;
  generation(): number;
  blocked(): boolean;
  beginMeasurement?(): { parent_id: string; ready():void; finish(outcome:"SUCCESS"|"FAILURE"|"CANCELLED"):void } | null;
}
export interface SelfStatisticsState {
  preset: SelfStatisticsPreset; grouping: SelfStatisticsGrouping; filters: SelfStatisticsFilters;
  physicalPage: SelfStatisticsPage; logicalPage: SelfStatisticsPage;
  value: SelfStatisticsUsage | null; loading: boolean; failed: boolean; failureReason: SelfQueryReason;
  options: SelfStatisticsOption[]; optionKind: SelfStatisticsOptionKind;
  optionTotal: number; optionSearch: string; optionsLoading: boolean; optionsFailed: boolean; optionsReason: SelfQueryReason;
}

export function createSelfStatisticsState(deps: SelfStatisticsDependencies, changed: () => void = () => {}) {
  const state: SelfStatisticsState = { preset: "TODAY", grouping: "PHYSICAL", filters: {}, physicalPage: { limit: 50, offset: 0 }, logicalPage: { limit: 50, offset: 0 }, value: null, loading: false, failed: false, failureReason: "UNAVAILABLE",
    options: [], optionKind: "PHYSICAL", optionTotal: 0, optionSearch: "", optionsLoading: false, optionsFailed: false, optionsReason: "UNAVAILABLE" };
  let usageRequest: AbortController | null = null;
  let contextRequest: AbortController | null = null;
  let usageSignature = "";
  let contextSignature = "";

  async function load(): Promise<void> {
    if (deps.blocked()) return;
    const input: SelfStatisticsUsageInput = { preset: state.preset, filters: structuredClone(state.filters), physical_page: { ...state.physicalPage }, logical_page: { ...state.logicalPage } };
    const signature=JSON.stringify(input);
    if(usageRequest && signature===usageSignature)return;
    usageRequest?.abort();
    const current = new AbortController(); usageRequest = current;
    const generation = deps.generation();
    usageSignature=signature;
    state.loading = true; state.failed = false; state.failureReason = "UNAVAILABLE"; changed();
    const measurement = deps.beginMeasurement?.() ?? null;
    let outcome: "SUCCESS"|"FAILURE"|"CANCELLED" = "CANCELLED";
    try {
      const value = await deps.usage(input, current.signal,measurement?.parent_id);
      if (current.signal.aborted || usageRequest !== current || generation !== deps.generation() || deps.blocked()) return;
      measurement?.ready(); state.value = value; outcome = "SUCCESS";
    } catch (error) {
      if (!current.signal.aborted && usageRequest === current && generation === deps.generation() && !deps.blocked()) { outcome = "FAILURE"; state.failed = true; state.failureReason = selfQueryReason(error); }
    } finally {
      if (usageRequest === current) { usageRequest = null; state.loading = false; changed(); }
      measurement?.finish(outcome);
    }
  }

  async function options(reset = true): Promise<void> {
    if (deps.blocked()) return;
    const input: SelfStatisticsContextInput = { preset: state.preset, kind: state.optionKind, search: state.optionSearch.trim(), limit: 20, offset: reset ? 0 : state.options.length };
    const signature = JSON.stringify(input);
    if (contextRequest && signature === contextSignature) return;
    contextRequest?.abort();const current = new AbortController();contextRequest = current;
    contextSignature = signature;
    const generation = deps.generation();
    state.optionsLoading = true; state.optionsFailed = false; state.optionsReason = "UNAVAILABLE"; if (reset) { state.options = []; state.optionTotal = 0; } changed();
    try {
      const value = await deps.context(input, current.signal);
      if (current.signal.aborted || contextRequest !== current || generation !== deps.generation() || deps.blocked()) return;
      state.options = reset ? value.options.items : [...state.options, ...value.options.items];state.optionTotal = value.options.total;
    } catch (error) {
      if (!current.signal.aborted && contextRequest === current && generation === deps.generation() && !deps.blocked()) { state.optionsFailed = true; state.optionsReason = selfQueryReason(error); }
    } finally { if (contextRequest === current) { contextRequest = null;state.optionsLoading = false;changed(); } }
  }

  function pause(): void { usageRequest?.abort(); contextRequest?.abort(); usageRequest = null;contextRequest = null;state.loading = false;state.optionsLoading = false;changed(); }
  function clear(): void {
    pause();state.value = null;state.filters = {};state.preset = "TODAY";state.grouping = "PHYSICAL";state.physicalPage.offset = 0;state.logicalPage.offset = 0;
    state.options = [];state.optionTotal = 0;state.optionSearch = "";state.optionKind = "PHYSICAL";state.failed = false; state.failureReason = "UNAVAILABLE";state.optionsFailed = false; state.optionsReason = "UNAVAILABLE";changed();
  }
  function resetPages(): void {state.physicalPage.offset = 0;state.logicalPage.offset = 0;state.value = null;}
  async function preset(value: SelfStatisticsPreset): Promise<void> {state.preset = value;resetPages();state.options = [];state.optionTotal = 0;contextRequest?.abort();changed();await load();}
  async function filters(value: SelfStatisticsFilters): Promise<void> {state.filters = structuredClone(value);resetPages();changed();await load();}
  function grouping(value: SelfStatisticsGrouping): void {state.grouping = value;changed();}
  async function page(value: number): Promise<void> {
    const current = state.grouping === "PHYSICAL" ? state.physicalPage : state.logicalPage;
    current.offset = Math.max(0, (value - 1) * current.limit);changed();await load();
  }
  async function optionKind(value: SelfStatisticsOptionKind): Promise<void> {state.optionKind = value;state.optionSearch = "";state.optionTotal = 0;changed();await options();}
  return { state, load, options, pause, clear, preset, filters, grouping, page, optionKind };
}
