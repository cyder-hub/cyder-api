import type {
  StatisticsContext,
  StatisticsFilters,
  StatisticsMoneyMetric,
  StatisticsPage,
  StatisticsPreset,
  StatisticsRangeFieldError,
  StatisticsResolveRequest,
  StatisticsResolvedRange,
  StatisticsRange,
  StatisticsUsageRequest,
} from "../services/types/statistics";

import { OPERATIONS_VIEWS, OPERATIONS_GROUPINGS, OPERATIONS_TRAFFIC_SOURCES, OPERATIONS_RESPONSE_MODES, OPERATIONS_FAILURE_CATEGORIES, type OperationsView, type OperationsGrouping, type OperationsOrder, type OperationsHomeRequest } from "../services/types/operationsStatistics.ts";

export type StatisticsPageKind = "HOME" | "USAGE";
export type StatisticsCustomTime = Extract<StatisticsResolveRequest, { kind: "CUSTOM" }>;
export type StatisticsTimeSelection = StatisticsResolveRequest | { kind: "ABSOLUTE"; range: StatisticsRange };

export interface StatisticsSelection {
  time: StatisticsTimeSelection;
  filters: StatisticsFilters;
  metric: StatisticsMoneyMetric;
  includeUsageDetails: boolean;
  view: OperationsView;
  grouping: OperationsGrouping;
  order:OperationsOrder;
  modelPage:{limit:number;offset:number};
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
  fetchContext(signal: AbortSignal): Promise<StatisticsContext>;
  resolveRange(payload: StatisticsResolveRequest, signal: AbortSignal): Promise<StatisticsResolvedRange>;
  queryHome(input:OperationsHomeRequest, signal: AbortSignal, parent?:string): Promise<StatisticsPage>;
  queryUsage(payload: StatisticsUsageRequest, signal: AbortSignal, parent?:string): Promise<StatisticsPage>;
  beginMeasurement?(): { parent_id: string; ready():void; finish(outcome:"SUCCESS"|"FAILURE"|"CANCELLED"):void } | null;
  onAppliedChange?(selection: StatisticsSelection): void;
}

const PRESETS: StatisticsPreset[] = [
  "TODAY", "YESTERDAY", "THIS_WEEK", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS",
  "THIS_MONTH", "LAST_MONTH",
];
const PROTOCOLS = ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"] as const;
const OPERATIONS = ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS"] as const;
const LOCAL_DATETIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}$/;

function positiveId(value:string | null):string | undefined {
  if (value == null || !/^[1-9]\d*$/.test(value)) return undefined;
  return value.length<19 || (value.length===19 && value<="9223372036854775807") ? value : undefined;
}

function offset(value: string | null): number | undefined {
  if (value == null || !/^-?\d+$/.test(value)) return undefined;
  const seconds = Number(value);
  return Number.isSafeInteger(seconds) && seconds >= -86_400 && seconds <= 86_400
    ? seconds : undefined;
}

export function defaultStatisticsSelection(): StatisticsSelection {
  return { time: { kind: "PRESET", preset: "TODAY" }, filters: {}, metric: "VALUATION", includeUsageDetails: false, view:"REQUEST",grouping:"PHYSICAL",order:"REQUESTS",modelPage:{limit:50,offset:0} };
}

export function decodeStatisticsSelection(search: string, page: StatisticsPageKind): StatisticsSelection {
  const params = new URLSearchParams(search);
  const selection = defaultStatisticsSelection();
  const metric = params.get("st_metric");
  if (metric === "VALUATION" || metric === "COST" || (page === "USAGE" && metric === "WALLET_DEBIT")) {
    selection.metric = metric;
  }
  selection.includeUsageDetails = page === "USAGE" && params.get("st_usage_details") === "true";
  const view=params.get("st_view"); if(OPERATIONS_VIEWS.includes(view as OperationsView)) selection.view=view as OperationsView;
  const grouping=params.get("st_grouping"); if(OPERATIONS_GROUPINGS.includes(grouping as OperationsGrouping)) selection.grouping=grouping as OperationsGrouping;
  const order=params.get("st_order"); if(["REQUESTS","OUTPUT_TOKENS","MONEY"].includes(order ?? "")) selection.order=order as OperationsOrder;
  const limit=Number(params.get("st_limit")); const start=Number(params.get("st_offset"));
  if(Number.isSafeInteger(limit) && limit>=1 && limit<=100) selection.modelPage.limit=limit;
  else if(page==="HOME") selection.modelPage.limit=5;
  if(Number.isSafeInteger(start) && start>=0) selection.modelPage.offset=start;
  if (page === "HOME") return selection;
  const preset = params.get("st_preset");
  if (params.get("st_time") === "ABSOLUTE") {
    const start = Number(params.get("st_from_ms"));
    const end = Number(params.get("st_to_ms"));
    if (params.has("st_from_ms") && params.has("st_to_ms") && Number.isSafeInteger(start) && Number.isSafeInteger(end) && start >= 0 && start < end) {
      selection.time = { kind:"ABSOLUTE", range:{start_ms:start,end_ms:end} };
    }
  } else if (params.get("st_time") === "CUSTOM") {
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
  for(const [url,key] of [["st_model","physical_model_id"],["st_primary","primary_model_id"],["st_logical","logical_model_id"],["st_provider","provider_id"],["st_user","user_id"],["st_api_key","api_key_id"]] as const) {
    const id=positiveId(params.get(url)); if(id) selection.filters[key]=id;
  }
  const protocol = params.get("st_protocol");
  if (protocol && PROTOCOLS.includes(protocol as typeof PROTOCOLS[number])) {
    selection.filters.protocol = protocol as typeof PROTOCOLS[number];
  }
  const operation = params.get("st_operation");
  if (operation && OPERATIONS.includes(operation as typeof OPERATIONS[number])) {
    selection.filters.operation = operation as typeof OPERATIONS[number];
  }
  for(const [url,key,allowed] of [["st_source","source",OPERATIONS_TRAFFIC_SOURCES],["st_response_mode","response_mode",OPERATIONS_RESPONSE_MODES],["st_failure","failure_category",OPERATIONS_FAILURE_CATEGORIES],["st_status","status",["SUCCESS","ERROR","CANCELLED"]]] as const) {
    const value=params.get(url); if(value && (allowed as readonly string[]).includes(value)) Object.assign(selection.filters,{[key]:value});
  }
  const api=params.get("st_channel_api");
  const apis=["responses","chat_completions","images_generations","images_edits","embeddings","messages","generate_content","count_tokens","openai_chat","openai_embeddings","rerank"];
  if(api && apis.includes(api)) selection.filters.channel_api=api as NonNullable<StatisticsFilters["channel_api"]>;
  return selection;
}

export function encodeStatisticsSelection(selection: StatisticsSelection, page: StatisticsPageKind): URLSearchParams {
  const params = new URLSearchParams();
  params.set("st_metric", page === "HOME" && selection.metric === "WALLET_DEBIT" ? "VALUATION" : selection.metric);
  params.set("st_view",selection.view);params.set("st_grouping",selection.grouping);params.set("st_order",selection.order);
  params.set("st_limit",String(selection.modelPage.limit));params.set("st_offset",String(selection.modelPage.offset));
  if (page === "USAGE" && selection.includeUsageDetails) params.set("st_usage_details", "true");
  if (page === "HOME") return params;
  params.set("st_time", selection.time.kind);
  if (selection.time.kind === "PRESET") {
    params.set("st_preset", selection.time.preset);
  } else if (selection.time.kind === "ABSOLUTE") {
    params.set("st_from_ms",String(selection.time.range.start_ms));
    params.set("st_to_ms",String(selection.time.range.end_ms));
  } else {
    params.set("st_start", selection.time.start_local);
    params.set("st_end", selection.time.end_local);
    if (selection.time.start_offset_seconds != null) params.set("st_start_offset", String(selection.time.start_offset_seconds));
    if (selection.time.end_offset_seconds != null) params.set("st_end_offset", String(selection.time.end_offset_seconds));
  }
  const filters = selection.filters;
  for (const [key, value] of [
    ["st_provider", filters.provider_id], ["st_model", filters.physical_model_id], ["st_user", filters.user_id],
    ["st_protocol", filters.protocol], ["st_operation", filters.operation],
    ["st_primary",filters.primary_model_id],["st_logical",filters.logical_model_id],["st_api_key",filters.api_key_id],
    ["st_source",filters.source],["st_response_mode",filters.response_mode],["st_failure",filters.failure_category],["st_status",filters.status],["st_channel_api",filters.channel_api],
  ] as const) {
    if (value != null) params.set(key, String(value));
  }
  return params;
}

function cloneSelection(selection: StatisticsSelection): StatisticsSelection {
  const time = selection.time.kind === "ABSOLUTE" ? {kind:"ABSOLUTE" as const,range:{...selection.time.range}} : {...selection.time};
  return { time, filters: { ...selection.filters }, metric: selection.metric,includeUsageDetails:selection.includeUsageDetails ?? false,view:selection.view ?? "REQUEST",grouping:selection.grouping ?? "PHYSICAL",order:selection.order ?? "REQUESTS",modelPage:{...(selection.modelPage ?? {limit:50,offset:0})} };
}

export function absoluteTimeDraft(range: StatisticsRange, timezone: string): StatisticsCustomTime {
  const endpoint = (ms: number) => {
    const parts = new Intl.DateTimeFormat("en-CA",{timeZone:timezone,year:"numeric",month:"2-digit",day:"2-digit",hour:"2-digit",minute:"2-digit",second:"2-digit",hourCycle:"h23"}).formatToParts(new Date(ms));
    const get = (type: Intl.DateTimeFormatPartTypes) => parts.find(p=>p.type===type)!.value;
    const local = `${get("year")}-${get("month")}-${get("day")}T${get("hour")}:${get("minute")}:${get("second")}`;
    return {local,offset:(Date.parse(`${local}Z`)-Math.floor(ms/1000)*1000)/1000};
  };
  const start=endpoint(range.start_ms), end=endpoint(range.end_ms);
  return {kind:"CUSTOM",start_local:start.local,end_local:end.local,start_offset_seconds:start.offset,end_offset_seconds:end.offset};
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

export function createStatisticsQueryState(
  page: StatisticsPageKind,
  dependencies: StatisticsQueryDependencies,
  initial: StatisticsSelection = defaultStatisticsSelection(),
) {
  const listeners = new Set<(snapshot: StatisticsQuerySnapshot) => void>();
  let mounted = false;
  let hasStarted = false;
  let visibilityUnsubscribe: (() => void) | null = null;
  let active: { signature: string; controller: AbortController; promise: Promise<void> } | null = null;
  let applyController: AbortController | null = null;
  let generation = 0;
  let fixedRange: StatisticsResolvedRange | null = null;
  const applied = cloneSelection(initial);
  if(page === "HOME" && applied.modelPage.limit===50) applied.modelPage.limit=5;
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

  async function refresh(): Promise<void> {
    if (!mounted || !dependencies.isVisible()) return;
    hasStarted=true;
    const signature = JSON.stringify(state.applied);
    if (active && active.signature === signature) return active.promise;
    if (active) abortActive();
    const controller = new AbortController();
    const currentGeneration = ++generation;
    const owned={signature,controller,promise:Promise.resolve()};
    active=owned;
    state.lastStartedAt = dependencies.now();
    state.error = null;
    state.fieldErrors = [];
    state.refreshing = true;
    if (state.data === null) state.phase = "LOADING";
    publish();
    const promise = (async () => {
      let measurement: ReturnType<NonNullable<StatisticsQueryDependencies["beginMeasurement"]>> = null;
      let outcome: "SUCCESS"|"FAILURE"|"CANCELLED" = "CANCELLED";
      try {
        if (!state.context) {
          const context = await dependencies.fetchContext(controller.signal);
          if (currentGeneration !== generation || controller.signal.aborted) return;
          state.context = context;
          if (state.applied.time.kind === "ABSOLUTE" && !state.customDraft.start_local && !state.customDraft.end_local) {
            state.customDraft = absoluteTimeDraft(state.applied.time.range, context.timezone);
          }
          publish();
        }
        let resolved: StatisticsResolvedRange | null = null;
        let data: StatisticsPage;
        measurement = dependencies.beginMeasurement?.() ?? null;
        if (page === "HOME") {
          const metric = state.applied.metric === "COST" ? "COST" : "VALUATION";
          data = await dependencies.queryHome({metric,view:state.applied.view,grouping:state.applied.grouping,model_page:state.applied.modelPage,order:state.applied.order,expected_definition:state.context?.operations_definition}, controller.signal,measurement?.parent_id);
        } else {
          const time=state.applied.time;
          if(time.kind==="CUSTOM") resolved=fixedRange ?? await dependencies.resolveRange(time,controller.signal);
          if(currentGeneration!==generation || controller.signal.aborted) return;
          data = await dependencies.queryUsage({
            ...(time.kind==="PRESET" ? {preset:time.preset} : {range:time.kind==="ABSOLUTE" ? {...time.range} : resolved!.range}),
            filters:{...state.applied.filters},metric:state.applied.metric,
            view:state.applied.view,grouping:state.applied.grouping,model_page:{...state.applied.modelPage},order:state.applied.order,
            include_usage_details:state.applied.includeUsageDetails, expected_definition:state.context?.operations_definition,
          },controller.signal,measurement?.parent_id);
        }
        if (currentGeneration !== generation || controller.signal.aborted) return;
        measurement?.ready();
        state.data = data;
        state.resolved = {
          timezone: data.timezone,
          snapshot_ms: data.snapshot_ms,
          range: data.current.range,
          granularity: data.granularity,
          point_count: data.current.trend.length,
        };
        state.phase = "READY";
        state.error = null;
        outcome = "SUCCESS";
      } catch (error) {
        if (currentGeneration !== generation || controller.signal.aborted || isAbort(error)) return;
        outcome = "FAILURE";
        state.phase = "ERROR";
        state.error = errorMessage(error);
        state.fieldErrors = fieldErrors(error);
        if (error && typeof error === "object" && "response" in error &&
          (error as {response?:{data?:{symbol?:string}}}).response?.data?.symbol === "STATISTICS_DEFINITION_CONFLICT") {
          state.context = null;
        }
      } finally {
        if (currentGeneration === generation) {
          active = null;
          state.refreshing = false;
          publish();
        }
        measurement?.finish(outcome);
      }
    })();
    owned.promise = promise;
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
    updateApplied({ ...state.applied, filters: next,modelPage:{...state.applied.modelPage,offset:0} });
  }

  function setMetric(metric: StatisticsMoneyMetric) {
    if (page === "HOME" && metric === "WALLET_DEBIT") return;
    if (state.applied.metric === metric) return;
    updateApplied({ ...state.applied, metric,modelPage:{...state.applied.modelPage,offset:0} });
  }

  function setView(view:OperationsView) {
    updateApplied({...state.applied,view,modelPage:{...state.applied.modelPage,offset:0}});return true;
  }
  function setUsageDetails(includeUsageDetails:boolean) { if (page !== "USAGE") return; updateApplied({...state.applied,includeUsageDetails,modelPage:{...state.applied.modelPage,offset:0}}); }
  function setGrouping(grouping:OperationsGrouping) {updateApplied({...state.applied,grouping,modelPage:{...state.applied.modelPage,offset:0}});}
  function setOrder(order:OperationsOrder) {updateApplied({...state.applied,order,modelPage:{...state.applied.modelPage,offset:0}});}
  function setModelPage(modelPage:{limit:number;offset:number}) {if(Number.isSafeInteger(modelPage.offset) && modelPage.offset>=0 && Number.isSafeInteger(modelPage.limit) && modelPage.limit>=1 && modelPage.limit<=100) updateApplied({...state.applied,modelPage});}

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
    if(!hasStarted)void refresh();
  }

  function start() {
    if (mounted) return;
    mounted = true;
    state.visible = dependencies.isVisible();
    visibilityUnsubscribe = dependencies.subscribeVisibility(visibilityChanged);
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
    publish();
  }

  function invalidateAccount() {
    abortActive();
    applyController?.abort();applyController=null;fixedRange=null;
    state.data=null;state.context=null;state.resolved=null;state.error=null;state.fieldErrors=[];
    state.phase="IDLE";state.customDraft=emptyCustomDraft();state.applied=defaultStatisticsSelection();
    if(page==="HOME") state.applied.modelPage.limit=5;
    notifyApplied();publish();
  }

  return {
    snapshot,
    subscribe(listener: (value: StatisticsQuerySnapshot) => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    start, stop, invalidateAccount, refresh, setPreset, setFilters, setMetric, setView,setUsageDetails,setGrouping,setOrder,setModelPage,setCustomDraft, applyCustom,
  };
}
