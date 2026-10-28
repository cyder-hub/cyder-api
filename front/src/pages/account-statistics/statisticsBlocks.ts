import { createPersonalReadBlock, createPersonalReadQueue, readTerminal } from "../personalRead.ts";
import type { PersonalPageMeasurement, PersonalReadScope } from "../personalRead.ts";
import { analysisBusinessSignature, analysisModelsSignature, defaultAnalysisQuery, encodeAnalysisQuery, parseAnalysisQuery } from "./statisticsQuery.ts";
import type { PersonalUrlQuery, SelfAnalysisQuery } from "./statisticsQuery.ts";
import type { SelfStatisticsContext, SelfStatisticsContextInput, SelfStatisticsCurrent, SelfStatisticsFilters, SelfStatisticsGrouping, SelfStatisticsModelOrder, SelfStatisticsModels, SelfStatisticsModelsInput, SelfStatisticsOption, SelfStatisticsPrevious, SelfStatisticsReadInput, SelfStatisticsResolvedTime, SelfStatisticsTimeSelection } from "../../services/types/selfStatistics.ts";
import type { SelfRecordOption, SelfRecordOptions } from "../../services/types/selfRecords.ts";

interface Dependencies extends PersonalReadScope {
  resolve(time: SelfStatisticsTimeSelection, signal: AbortSignal, parent?: string): Promise<SelfStatisticsResolvedTime>;
  current(input: SelfStatisticsReadInput, signal: AbortSignal, parent?: string): Promise<SelfStatisticsCurrent>;
  previous(input: SelfStatisticsReadInput, signal: AbortSignal, parent?: string): Promise<SelfStatisticsPrevious>;
  models(input: SelfStatisticsModelsInput, signal: AbortSignal, parent?: string): Promise<SelfStatisticsModels>;
  keys(input: SelfStatisticsContextInput, signal: AbortSignal, parent?: string): Promise<SelfStatisticsContext>;
  modelOptions(search: string, offset: number, signal: AbortSignal, parent?: string): Promise<SelfRecordOptions>;
  writeUrl?(query: Record<string, string>, mode: "push" | "replace"): void;
  beginMeasurement?(): PersonalPageMeasurement | null;
}
interface Options<T> { items: T[]; total: number; nextOffset: number; search: string }
interface OptionsTask<T> { search: string; offset: number; retained: T[] }
function mergeModels(items: SelfRecordOption[]): SelfRecordOption[] {
  return [...new Map(items.map(item => [`${item.kind}:${item.id}`, item])).values()];
}

export function createSelfAnalysisState(deps: Dependencies, notify: () => void = () => {}) {
  const queue = createPersonalReadQueue();
  let query = defaultAnalysisQuery(), round = 0, started = false;
  let parent: string | undefined, measurement: PersonalPageMeasurement | null = null;
  let fallbackInvalidUrlTime = false;
  let keyTask: OptionsTask<SelfStatisticsOption> | null = null;
  let modelTask: OptionsTask<SelfRecordOption> | null = null;
  function changed() {
    notify();
    if (!measurement) return;
    if ((resolution.state.status === "failure" && !(fallbackInvalidUrlTime && resolution.state.reason === "INVALID")) || (resolution.state.status === "success" && facts.every(block => readTerminal(block.state.status)))) {
      const current = measurement; measurement = null;
      current.ready();
      current.finish(resolution.state.status === "failure" || facts.some(block => block.state.status === "failure" || block.state.status === "dependency") ? "FAILURE" : "SUCCESS");
    }
  }
  const resolution = createPersonalReadBlock<SelfStatisticsResolvedTime>(deps, changed);
  const current = createPersonalReadBlock<SelfStatisticsCurrent>(deps, changed, queue);
  const previous = createPersonalReadBlock<SelfStatisticsPrevious>(deps, changed, queue);
  const models = createPersonalReadBlock<SelfStatisticsModels>(deps, changed, queue);
  const keys = createPersonalReadBlock<Options<SelfStatisticsOption>>(deps, notify, queue);
  const modelOptions = createPersonalReadBlock<Options<SelfRecordOption>>(deps, notify, queue);
  const facts = [current, previous, models], all = [resolution, ...facts, keys, modelOptions];
  const input = (): SelfStatisticsReadInput => ({ time: structuredClone(query.time), as_of_ms: resolution.state.data!.as_of_ms, filters: structuredClone(query.filters) });
  function readPrevious() {
    if (!resolution.state.data?.previous) { if (previous.state.status !== "unavailable") previous.reset("unavailable"); return; }
    if (current.state.status === "failure") { if (previous.state.status === "idle") previous.reset("dependency"); return; }
    if (current.state.status !== "success") return;
    if (previous.state.status === "dependency") previous.reset();
    const request = input();
    void previous.read(signal => deps.previous(request, signal, parent));
  }
  function readCurrent() {
    const version = round, request = input();
    void current.read(signal => deps.current(request, signal, parent)).then(() => { if (version === round && !deps.blocked()) readPrevious(); });
  }
  function readModels() {
    const request: SelfStatisticsModelsInput = { ...input(), grouping: query.grouping, order: query.order, page: { limit: 50, offset: (query.page - 1) * 50 } };
    const version = round, generation = deps.generation(), signature = analysisModelsSignature(query), requestParent = parent;
    void models.read(async signal => {
      const value = await deps.models(request, signal, requestParent);
      if (!signal.aborted && !deps.blocked() && version === round && generation === deps.generation() && signature === analysisModelsSignature(query)
        && value?.models && query.page > Math.max(1, Math.ceil(value.models.total / 50))) {
        query.page = 1; deps.writeUrl?.(encodeAnalysisQuery(query), "replace"); notify();
        // Correct a restored page beyond the result extent before publishing it.
        // Both sequential HTTP calls occupy this block's one page-read slot.
        return deps.models({ ...request, page: { limit: 50, offset: 0 } }, signal, requestParent);
      }
      return value;
    });
  }
  function readFacts() { readCurrent(); readModels(); readPrevious(); }
  async function resolve() {
    const version = round, time = structuredClone(query.time);
    await resolution.read(signal => deps.resolve(time, signal, parent));
    if (version !== round || deps.blocked()) return;
    // URL dates may be syntactically valid but in the server's future. Fall back
    // through a second pure resolve; never guess the server's IANA calendar.
    if (fallbackInvalidUrlTime && resolution.state.status === "failure" && resolution.state.reason === "INVALID") {
      fallbackInvalidUrlTime = false;
      query.time = defaultAnalysisQuery().time;
      deps.writeUrl?.(encodeAnalysisQuery(query), "replace");
      resolution.reset(); void resolve(); return;
    }
    fallbackInvalidUrlTime = false;
    if (resolution.state.status === "success") readFacts();
  }
  function readKeys() {
    if (!keyTask) return;
    const task = keyTask, requestParent = parent;
    void keys.read(async signal => {
      // Key ownership directory is independent of the selected date range.
      const value = await deps.keys({ kind: "API_KEY", search: task.search, limit: 20, offset: task.offset }, signal, requestParent);
      return { items: [...task.retained, ...value.options.items], total: value.options.total, nextOffset: task.offset + value.options.items.length, search: task.search };
    });
  }
  function readModelOptions() {
    if (!modelTask) return;
    const task = modelTask, requestParent = parent;
    void modelOptions.read(async signal => {
      const value = await deps.modelOptions(task.search, task.offset, signal, requestParent);
      return { items: mergeModels([...task.retained, ...value.items, ...value.current_items]), total: value.total, nextOffset: task.offset + value.items.length, search: task.search };
    });
  }
  function resume() {
    if (deps.blocked()) return;
    queue.resume();
    if (!started) { started = true; measurement = deps.beginMeasurement?.() ?? null; parent = measurement?.parent_id; }
    if (resolution.state.status === "success") readFacts();
    else void resolve();
    readKeys(); readModelOptions();
  }
  function pause() {
    measurement?.finish("CANCELLED"); measurement = null;
    all.forEach(block => block.interrupt()); queue.pause();
  }
  function newRound(next: SelfAnalysisQuery, fromUrl: boolean) {
    round++;
    measurement?.finish("CANCELLED"); measurement = null;
    query = next; started = false; parent = undefined;
    fallbackInvalidUrlTime = fromUrl && query.time.kind === "CUSTOM";
    [resolution, ...facts].forEach(block => block.reset());
    notify(); resume();
  }
  function restoreUrl(raw: PersonalUrlQuery, initial = false) {
    const next = parseAnalysisQuery(raw);
    if (initial || analysisBusinessSignature(next) !== analysisBusinessSignature(query)) {
      // Restored business conditions start a new round at page one.
      if (!initial) next.page = 1;
      deps.writeUrl?.(encodeAnalysisQuery(next), "replace");
      newRound(next, true); return;
    }
    // Normalize unknown/array/out-of-range fields without adding history.
    deps.writeUrl?.(encodeAnalysisQuery(next), "replace");
    const tableChanged = analysisModelsSignature(next) !== analysisModelsSignature(query);
    query = next;
    if (tableChanged) { models.reset(); if (resolution.state.data) readModels(); }
    notify();
  }
  function business(time: SelfStatisticsTimeSelection, filters: SelfStatisticsFilters) {
    const next = parseAnalysisQuery(encodeAnalysisQuery({ ...query, time, filters, page: 1 }));
    if (analysisBusinessSignature(next) === analysisBusinessSignature(query)) return;
    deps.writeUrl?.(encodeAnalysisQuery(next), "push"); newRound(next, false);
  }
  function table(grouping: SelfStatisticsGrouping, order: SelfStatisticsModelOrder, page: number) {
    const next = parseAnalysisQuery(encodeAnalysisQuery({ ...query, grouping, order, page }));
    if (analysisModelsSignature(next) === analysisModelsSignature(query)) return;
    query = next; deps.writeUrl?.(encodeAnalysisQuery(query), "push");
    models.reset(); if (resolution.state.data) readModels(); notify();
  }
  function retry(name: "resolution" | "current" | "previous" | "models" | "keys" | "modelOptions") {
    if (deps.blocked()) return;
    const block = { resolution, current, previous, models, keys, modelOptions }[name];
    if (block.state.status !== "failure") return;
    block.reset("idle", name === "keys" || name === "modelOptions");
    if (name === "resolution") void resolve();
    else if (name === "current") readCurrent();
    else if (name === "previous") readPrevious();
    else if (name === "models") readModels();
    else if (name === "keys") readKeys();
    else readModelOptions();
  }
  function options(kind: "keys" | "models", search: string, more = false) {
    const block = kind === "keys" ? keys : modelOptions;
    if (more && (block.state.status !== "success" || !block.state.data || block.state.data.nextOffset >= block.state.data.total)) return;
    const data = block.state.data;
    const appliedSearch = more ? data!.search : search.trim().slice(0, 100);
    if (kind === "keys") keyTask = { search: appliedSearch, offset: more ? data!.nextOffset : 0, retained: more ? keys.state.data!.items : [] };
    else modelTask = { search: appliedSearch, offset: more ? data!.nextOffset : 0, retained: more ? modelOptions.state.data!.items : [] };
    block.reset("idle", more);
    if (kind === "keys") readKeys(); else readModelOptions();
  }
  function closeOptions(kind: "keys" | "models") {
    const block = kind === "keys" ? keys : modelOptions;
    if (kind === "keys") keyTask = null; else modelTask = null;
    block.reset(block.state.data ? "success" : "idle", true);
  }
  function clear() {
    round++; pause(); started = false; parent = undefined; query = defaultAnalysisQuery();
    keyTask = null; modelTask = null; fallbackInvalidUrlTime = false;
    all.forEach(block => block.reset()); deps.writeUrl?.({}, "replace"); notify();
  }
  async function resolveToday(signal: AbortSignal): Promise<SelfStatisticsResolvedTime> {
    const generation = deps.generation(), requestParent = parent;
    if (deps.blocked()) throw new DOMException("Read cancelled", "AbortError");
    return queue.run(async owned => {
      if (deps.blocked() || generation !== deps.generation()) throw new DOMException("Read cancelled", "AbortError");
      const value = await deps.resolve({ kind: "PRESET", preset: "TODAY" }, owned, requestParent);
      if (deps.blocked() || generation !== deps.generation()) throw new DOMException("Read cancelled", "AbortError");
      return value;
    }, signal);
  }
  return { state: { resolution: resolution.state, current: current.state, previous: previous.state, models: models.state, keys: keys.state, modelOptions: modelOptions.state },
    query: () => query, queue, parent: () => parent, restoreUrl, resume, pause, clear, retry, business, table, options, closeOptions, resolveToday };
}
