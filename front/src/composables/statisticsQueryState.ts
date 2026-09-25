import type {
  StatisticsContext,
  StatisticsCostFilter,
  StatisticsFilters,
  StatisticsMoneyMetric,
  StatisticsPage,
  StatisticsPreset,
  StatisticsRangeFieldError,
  StatisticsResolveRequest,
  StatisticsResolvedRange,
  StatisticsUsageRequest,
  StatisticsWalletFilter,
} from "../services/types/statistics";

export type StatisticsPageKind = "HOME" | "USAGE";
export type StatisticsCustomTime = Extract<StatisticsResolveRequest, { kind: "CUSTOM" }>;
export type StatisticsTimeSelection = StatisticsResolveRequest;

export interface StatisticsSelection {
  time: StatisticsTimeSelection;
  filters: StatisticsFilters;
  metric: StatisticsMoneyMetric;
}

export interface StatisticsQuerySnapshot {
  page: StatisticsPageKind;
  phase: "IDLE" | "LOADING" | "READY" | "ERROR";
  data: StatisticsPage | null;
  context: StatisticsContext | null;
  resolved: StatisticsResolvedRange | null;
  error: string | null;
  fieldErrors: StatisticsRangeFieldError[];
  visible: boolean;
  refreshing: boolean;
  lastStartedAt: number | null;
  applied: StatisticsSelection;
  customDraft: StatisticsCustomTime;
}

export interface StatisticsQueryDependencies {
  now(): number;
  isVisible(): boolean;
  subscribeVisibility(listener: () => void): () => void;
  setInterval(listener: () => void, intervalMs: number): unknown;
  clearInterval(handle: unknown): void;
  fetchContext(signal: AbortSignal): Promise<StatisticsContext>;
  resolveRange(payload: StatisticsResolveRequest, signal: AbortSignal): Promise<StatisticsResolvedRange>;
  queryHome(metric: "VALUATION" | "COST", signal: AbortSignal): Promise<StatisticsPage>;
  queryUsage(payload: StatisticsUsageRequest, signal: AbortSignal): Promise<StatisticsPage>;
  onAppliedChange?(selection: StatisticsSelection): void;
}

const PRESETS: StatisticsPreset[] = [
  "TODAY", "YESTERDAY", "THIS_WEEK", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS",
  "THIS_MONTH", "LAST_MONTH",
];
const WALLET_FILTERS: StatisticsWalletFilter[] = ["ALL", "DEBIT", "NO_DEBIT"];
const COST_FILTERS: StatisticsCostFilter[] = ["ALL", "INCLUDED", "EXCLUDED", "UNCLASSIFIED"];
const PROTOCOLS = ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"] as const;
const OPERATIONS = ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS"] as const;
const LOCAL_DATETIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}$/;

function positiveId(value: string | null): number | undefined {
  if (value == null || !/^[1-9]\d*$/.test(value)) return undefined;
  const id = Number(value);
  return Number.isSafeInteger(id) ? id : undefined;
}

function offset(value: string | null): number | undefined {
  if (value == null || !/^-?\d+$/.test(value)) return undefined;
  const seconds = Number(value);
  return Number.isSafeInteger(seconds) && seconds >= -86_400 && seconds <= 86_400
    ? seconds : undefined;
}

export function defaultStatisticsSelection(): StatisticsSelection {
  return { time: { kind: "PRESET", preset: "TODAY" }, filters: {}, metric: "VALUATION" };
}

export function decodeStatisticsSelection(search: string, page: StatisticsPageKind): StatisticsSelection {
  const params = new URLSearchParams(search);
  const selection = defaultStatisticsSelection();
  const metric = params.get("st_metric");
  if (metric === "VALUATION" || metric === "COST" || (page === "USAGE" && metric === "WALLET_DEBIT")) {
    selection.metric = metric;
  }
  if (page === "HOME") return selection;
  const preset = params.get("st_preset");
  if (params.get("st_time") === "CUSTOM") {
    const start_local = params.get("st_start");
    const end_local = params.get("st_end");
    if (start_local && end_local && LOCAL_DATETIME.test(start_local) && LOCAL_DATETIME.test(end_local)) {
      selection.time = {
        kind: "CUSTOM", start_local, end_local,
        start_offset_seconds: offset(params.get("st_start_offset")),
        end_offset_seconds: offset(params.get("st_end_offset")),
      };
    }
  } else if (preset && PRESETS.includes(preset as StatisticsPreset)) {
    selection.time = { kind: "PRESET", preset: preset as StatisticsPreset };
  }
  const model_id = positiveId(params.get("st_model"));
  const provider_id = model_id ? undefined : positiveId(params.get("st_provider"));
  const api_key_id = positiveId(params.get("st_api_key"));
  if (model_id) selection.filters.model_id = model_id;
  if (provider_id) selection.filters.provider_id = provider_id;
  if (api_key_id) selection.filters.api_key_id = api_key_id;
  const protocol = params.get("st_protocol");
  if (protocol && PROTOCOLS.includes(protocol as typeof PROTOCOLS[number])) {
    selection.filters.protocol = protocol as typeof PROTOCOLS[number];
  }
  const operation = params.get("st_operation");
  if (operation && OPERATIONS.includes(operation as typeof OPERATIONS[number])) {
    selection.filters.operation = operation as typeof OPERATIONS[number];
  }
  const wallet = params.get("st_wallet");
  if (wallet && WALLET_FILTERS.includes(wallet as StatisticsWalletFilter)) {
    selection.filters.wallet = wallet as StatisticsWalletFilter;
  }
  const cost = params.get("st_cost");
  if (cost && COST_FILTERS.includes(cost as StatisticsCostFilter)) {
    selection.filters.cost = cost as StatisticsCostFilter;
  }
  return selection;
}

export function encodeStatisticsSelection(selection: StatisticsSelection, page: StatisticsPageKind): URLSearchParams {
  const params = new URLSearchParams();
  params.set("st_metric", page === "HOME" && selection.metric === "WALLET_DEBIT" ? "VALUATION" : selection.metric);
  if (page === "HOME") return params;
  params.set("st_time", selection.time.kind);
  if (selection.time.kind === "PRESET") {
    params.set("st_preset", selection.time.preset);
  } else {
    params.set("st_start", selection.time.start_local);
    params.set("st_end", selection.time.end_local);
    if (selection.time.start_offset_seconds != null) params.set("st_start_offset", String(selection.time.start_offset_seconds));
    if (selection.time.end_offset_seconds != null) params.set("st_end_offset", String(selection.time.end_offset_seconds));
  }
  const filters = selection.filters;
  for (const [key, value] of [
    ["st_provider", filters.provider_id], ["st_model", filters.model_id], ["st_api_key", filters.api_key_id],
    ["st_protocol", filters.protocol], ["st_operation", filters.operation],
    ["st_wallet", filters.wallet], ["st_cost", filters.cost],
  ] as const) {
    if (value != null && value !== "ALL") params.set(key, String(value));
  }
  return params;
}

function cloneSelection(selection: StatisticsSelection): StatisticsSelection {
  return { time: { ...selection.time }, filters: { ...selection.filters }, metric: selection.metric };
}

function emptyCustomDraft(): StatisticsCustomTime {
  return { kind: "CUSTOM", start_local: "", end_local: "" };
}

function errorMessage(error: unknown): string {
  return error instanceof Error && error.message ? error.message : "Statistics request failed";
}

function fieldErrors(error: unknown): StatisticsRangeFieldError[] {
  if (!error || typeof error !== "object" || !("response" in error)) return [];
  const response = (error as { response?: { data?: { fields?: unknown } } }).response;
  const fields = response?.data?.fields;
  return Array.isArray(fields)
    ? fields.filter((field): field is StatisticsRangeFieldError =>
      !!field && typeof field === "object" && typeof field.field === "string" && typeof field.reason === "string")
    : [];
}

function isAbort(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const value = error as { name?: unknown; code?: unknown };
  return value.name === "AbortError" || value.name === "CanceledError" || value.code === "ERR_CANCELED";
}

function shouldPoll(page: StatisticsPageKind, time: StatisticsTimeSelection): boolean {
  return page === "HOME" || (time.kind === "PRESET" && time.preset !== "YESTERDAY" && time.preset !== "LAST_MONTH");
}

export function createStatisticsQueryState(
  page: StatisticsPageKind,
  dependencies: StatisticsQueryDependencies,
  initial: StatisticsSelection = defaultStatisticsSelection(),
) {
  const listeners = new Set<(snapshot: StatisticsQuerySnapshot) => void>();
  let mounted = false;
  let visibilityUnsubscribe: (() => void) | null = null;
  let interval: unknown = null;
  let active: { signature: string; controller: AbortController; promise: Promise<void> } | null = null;
  let applyController: AbortController | null = null;
  let generation = 0;
  let fixedRange: StatisticsResolvedRange | null = null;
  const applied = cloneSelection(initial);
  if (page === "HOME") {
    applied.time = { kind: "PRESET", preset: "TODAY" };
    applied.filters = {};
    if (applied.metric === "WALLET_DEBIT") applied.metric = "VALUATION";
  }
  const state: StatisticsQuerySnapshot = {
    page, phase: "IDLE", data: null, context: null, resolved: null, error: null,
    fieldErrors: [], visible: dependencies.isVisible(), refreshing: false,
    lastStartedAt: null, applied,
    customDraft: applied.time.kind === "CUSTOM" ? { ...applied.time } : emptyCustomDraft(),
  };
  const snapshot = (): StatisticsQuerySnapshot => ({
    ...state,
    applied: cloneSelection(state.applied),
    customDraft: { ...state.customDraft },
    fieldErrors: [...state.fieldErrors],
  });
  const publish = () => {
    const value = snapshot();
    for (const listener of listeners) listener(value);
  };
  const abortActive = () => {
    active?.controller.abort();
    active = null;
    generation += 1;
    state.refreshing = false;
  };
  const notifyApplied = () => dependencies.onAppliedChange?.(cloneSelection(state.applied));

  async function refresh(force = false): Promise<void> {
    if (!mounted || !dependencies.isVisible()) return;
    const signature = JSON.stringify(state.applied);
    if (active && active.signature === signature && !force) return active.promise;
    if (active) abortActive();
    const controller = new AbortController();
    const currentGeneration = ++generation;
    state.lastStartedAt = dependencies.now();
    state.error = null;
    state.fieldErrors = [];
    state.refreshing = state.data !== null;
    if (state.data === null) state.phase = "LOADING";
    publish();
    const promise = (async () => {
      try {
        if (!state.context) {
          const context = await dependencies.fetchContext(controller.signal);
          if (currentGeneration !== generation || controller.signal.aborted) return;
          state.context = context;
          publish();
        }
        let resolved: StatisticsResolvedRange | null = null;
        let data: StatisticsPage;
        if (page === "HOME") {
          const metric = state.applied.metric === "COST" ? "COST" : "VALUATION";
          data = await dependencies.queryHome(metric, controller.signal);
        } else {
          if (state.applied.time.kind === "CUSTOM" && fixedRange) {
            resolved = fixedRange;
          } else {
            resolved = await dependencies.resolveRange(state.applied.time, controller.signal);
          }
          if (currentGeneration !== generation || controller.signal.aborted) return;
          data = await dependencies.queryUsage({
            range: resolved.range,
            filters: { ...state.applied.filters },
            metric: state.applied.metric,
          }, controller.signal);
        }
        if (currentGeneration !== generation || controller.signal.aborted) return;
        state.data = data;
        state.resolved = resolved ?? {
          timezone: data.timezone,
          snapshot_ms: data.snapshot_ms,
          range: data.range,
          granularity: data.granularity,
          point_count: data.trend.length,
        };
        state.phase = "READY";
        state.error = null;
      } catch (error) {
        if (currentGeneration !== generation || controller.signal.aborted || isAbort(error)) return;
        state.phase = "ERROR";
        state.error = errorMessage(error);
        state.fieldErrors = fieldErrors(error);
      } finally {
        if (currentGeneration === generation) {
          active = null;
          state.refreshing = false;
          publish();
        }
      }
    })();
    active = { signature, controller, promise };
    return promise;
  }

  function updateApplied(next: StatisticsSelection) {
    applyController?.abort();
    applyController = null;
    state.applied = cloneSelection(next);
    fixedRange = null;
    notifyApplied();
    void refresh();
    publish();
  }

  function setPreset(preset: StatisticsPreset) {
    if (page !== "USAGE") return;
    updateApplied({ ...state.applied, time: { kind: "PRESET", preset } });
  }

  function setFilters(filters: StatisticsFilters) {
    if (page !== "USAGE") return;
    const next = { ...state.applied.filters, ...filters };
    if (filters.provider_id != null) next.model_id = undefined;
    if (filters.model_id != null) next.provider_id = undefined;
    updateApplied({ ...state.applied, filters: next });
  }

  function setMetric(metric: StatisticsMoneyMetric) {
    if (page === "HOME" && metric === "WALLET_DEBIT") return;
    if (state.applied.metric === metric) return;
    updateApplied({ ...state.applied, metric });
  }

  function setCustomDraft(patch: Partial<Omit<StatisticsCustomTime, "kind">>) {
    applyController?.abort();
    applyController = null;
    state.customDraft = { ...state.customDraft, ...patch };
    state.fieldErrors = [];
    publish();
  }

  async function applyCustom(): Promise<boolean> {
    if (page !== "USAGE" || !mounted) return false;
    applyController?.abort();
    const controller = new AbortController();
    applyController = controller;
    const draft = { ...state.customDraft };
    try {
      const resolved = await dependencies.resolveRange(draft, controller.signal);
      if (controller.signal.aborted || !mounted || applyController !== controller) return false;
      applyController = null;
      fixedRange = resolved;
      state.applied = { ...state.applied, time: draft };
      state.fieldErrors = [];
      notifyApplied();
      publish();
      await refresh();
      return true;
    } catch (error) {
      if (controller.signal.aborted || !mounted || applyController !== controller) return false;
      applyController = null;
      state.fieldErrors = fieldErrors(error);
      state.error = errorMessage(error);
      publish();
      return false;
    }
  }

  function visibilityChanged() {
    state.visible = dependencies.isVisible();
    if (!state.visible) {
      abortActive();
      applyController?.abort();
      applyController = null;
      state.phase = state.data ? "READY" : "IDLE";
      publish();
      return;
    }
    publish();
    void refresh(true);
  }

  function start() {
    if (mounted) return;
    mounted = true;
    state.visible = dependencies.isVisible();
    visibilityUnsubscribe = dependencies.subscribeVisibility(visibilityChanged);
    interval = dependencies.setInterval(() => {
      if (shouldPoll(page, state.applied.time)) void refresh();
    }, 5_000);
    void refresh();
  }

  function stop() {
    if (!mounted) return;
    mounted = false;
    abortActive();
    applyController?.abort();
    applyController = null;
    visibilityUnsubscribe?.();
    visibilityUnsubscribe = null;
    if (interval != null) dependencies.clearInterval(interval);
    interval = null;
    publish();
  }

  return {
    snapshot,
    subscribe(listener: (value: StatisticsQuerySnapshot) => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    start, stop, refresh, setPreset, setFilters, setMetric, setCustomDraft, applyCustom,
  };
}
