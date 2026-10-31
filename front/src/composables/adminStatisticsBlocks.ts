import { createPersonalReadQueue, readTerminal } from "../pages/personalRead.ts";
import type { PersonalPageMeasurement, PersonalReadScope } from "../pages/personalRead.ts";
import { createAdminReadBlock, assertAdminDefinition } from "./adminStatisticsRead.ts";
import { adminBusinessSignature, adminCustomTime, adminModelsSignature, defaultAdminQuery, encodeAdminQuery, parseAdminQuery } from "./adminStatisticsQuery.ts";
import type { AdminStatisticsQuery, AdminUrlQuery } from "./adminStatisticsQuery.ts";
import { ADMIN_STATISTICS_DEFINITION } from "../services/types/adminStatistics.ts";
import type { AdminAnalysis, AdminContext, AdminCurrent, AdminCustomTime, AdminModels, AdminModelsInput, AdminOption, AdminOptionKind, AdminOptions, AdminOptionsInput, AdminPrevious, AdminReadInput, AdminTimeInput, AdminTimePlan } from "../services/types/adminStatistics.ts";

export const ADMIN_OPTION_KINDS: AdminOptionKind[] = ["PROVIDER", "PHYSICAL", "PRIMARY", "LOGICAL", "USER", "KEY"];
interface Dependencies extends PersonalReadScope {
  context(signal: AbortSignal, parent?: string): Promise<AdminContext>;
  resolve(input: AdminTimeInput, signal: AbortSignal, parent?: string): Promise<AdminTimePlan>;
  current(input: AdminReadInput, signal: AbortSignal, parent?: string): Promise<AdminCurrent>;
  previous(input: AdminReadInput, signal: AbortSignal, parent?: string): Promise<AdminPrevious>;
  models(input: AdminModelsInput, signal: AbortSignal, parent?: string): Promise<AdminModels>;
  analysis(input: AdminReadInput, signal: AbortSignal, parent?: string): Promise<AdminAnalysis>;
  options(input: AdminOptionsInput, signal: AbortSignal, parent?: string): Promise<AdminOptions>;
  writeUrl?(query: Record<string, string>, mode: "push" | "replace"): void;
  beginMeasurement?(): PersonalPageMeasurement | null;
}
export interface AdminOptionPage { items: AdminOption[]; total: string; nextOffset: number; search: string }
interface OptionTask { search: string; offset: number; retained: AdminOption[]; filterOverrides?: AdminReadInput["filters"] }

export function createAdminStatisticsState(deps: Dependencies, notify: () => void = () => {}) {
  const queue = createPersonalReadQueue();
  let query = defaultAdminQuery(), round = 0, expanded = false, measured = false;
  let draft: AdminCustomTime = { kind: "CUSTOM", start_local: "", end_local: "" };
  let parent: string | undefined, measurement: PersonalPageMeasurement | null = null;
  let resolutionTask: Promise<void> | null = null;
  const tasks = new Map<AdminOptionKind, OptionTask>();
  function changed() {
    notify();
    if (!measurement) return;
    if (context.state.status === "failure" || resolution.state.status === "failure" || resolution.state.status === "success" && facts.every(block => readTerminal(block.state.status)) && (!expanded || readTerminal(analysis.state.status))) {
      const owned = measurement; measurement = null; measured = true; owned.ready();
      owned.finish([context, resolution, ...facts, ...(expanded ? [analysis] : [])].some(block => block.state.status === "failure") ? "FAILURE" : "SUCCESS");
    }
  }
  const context = createAdminReadBlock<AdminContext>(deps, changed, queue);
  const resolution = createAdminReadBlock<AdminTimePlan>(deps, changed, queue);
  const current = createAdminReadBlock<AdminCurrent>(deps, changed, queue);
  const previous = createAdminReadBlock<AdminPrevious>(deps, changed, queue);
  const models = createAdminReadBlock<AdminModels>(deps, changed, queue);
  const analysis = createAdminReadBlock<AdminAnalysis>(deps, changed, queue);
  const options = Object.fromEntries(ADMIN_OPTION_KINDS.map(kind => [kind, createAdminReadBlock<AdminOptionPage>(deps, notify, queue)])) as Record<AdminOptionKind, ReturnType<typeof createAdminReadBlock<AdminOptionPage>>>;
  const facts = [current, previous, models], all = [context, resolution, ...facts, analysis, ...Object.values(options)];
  function input(): AdminReadInput { return { time: structuredClone(query.time), view: query.view, filters: structuredClone(query.filters), as_of_ms: resolution.state.data!.as_of_ms, expected_definition: ADMIN_STATISTICS_DEFINITION }; }
  function readCurrent() { const request = input(); void current.read(signal => deps.current(request, signal, parent)); }
  function readPrevious() {
    if (!resolution.state.data?.previous) { if (previous.state.status !== "unavailable") previous.reset("unavailable"); return; }
    const request = input(); void previous.read(signal => deps.previous(request, signal, parent));
  }
  function readModels() {
    const request: AdminModelsInput = { ...input(), grouping: query.grouping, order: query.order, direction: query.direction, page: { ...query.page } };
    const version = round, generation = deps.generation(), signature = adminModelsSignature(query), requestParent = parent;
    void models.read(async signal => {
      const value = await deps.models(request, signal, requestParent);
      if (!signal.aborted && !deps.blocked() && version === round && generation === deps.generation() && signature === adminModelsSignature(query) && query.page.offset > 0 && BigInt(query.page.offset) >= BigInt(value.total)) {
        query.page.offset = 0; deps.writeUrl?.(encodeAdminQuery(query), "replace"); notify();
        return deps.models({ ...request, page: { ...query.page } }, signal, requestParent);
      }
      return value;
    });
  }
  function readAnalysis() {
    if (!expanded || query.view !== "REQUEST") return;
    const request = input(); void analysis.read(signal => deps.analysis(request, signal, parent));
  }
  function readOptions(kind: AdminOptionKind) {
    const task = tasks.get(kind); if (!task || !resolution.state.data) return;
    const request: AdminOptionsInput = { ...input(), filters: {...query.filters,...task.filterOverrides}, kind, search: task.search, page: { limit: 20, offset: task.offset } }, requestParent = parent;
    void options[kind].read(async signal => {
      const value = await deps.options(request, signal, requestParent);
      return { items: [...new Map([...task.retained, ...value.items].map(item => [item.id, item])).values()], total: value.total, nextOffset: task.offset + value.items.length, search: task.search };
    });
  }
  function readFacts() { readCurrent(); readModels(); readPrevious(); readAnalysis(); for (const kind of tasks.keys()) readOptions(kind); }
  function resolve() {
    const version = round, request = { time: structuredClone(query.time) }, requestParent = parent;
    resolutionTask = resolution.read(signal => deps.resolve(request, signal, requestParent)).then(()=>{
      if (version === round && !deps.blocked() && resolution.state.status === "success") readFacts();
    });
    return resolutionTask;
  }
  async function readContext() {
    const version = round, requestParent = parent;
    await context.read(async signal => { const value = await deps.context(signal, requestParent); assertAdminDefinition(value.definition); return value; });
    if (version === round && !deps.blocked() && context.state.status === "success") void resolve();
  }
  function resume() {
    if (deps.blocked()) return;
    queue.resume();
    if (!measured && !measurement) { measurement = deps.beginMeasurement?.() ?? null; parent = measurement?.parent_id; }
    if (context.state.status !== "success") void readContext();
    else if (resolution.state.status !== "success") void resolve();
    else readFacts();
  }
  function pause() { measurement?.finish("CANCELLED"); measurement = null; all.forEach(block => block.interrupt()); queue.pause(); }
  function newRound(next: AdminStatisticsQuery) {
    round++; measurement?.finish("CANCELLED"); measurement = null; measured = false; parent = undefined;
    const timeChanged=JSON.stringify(query.time)!==JSON.stringify(next.time);
    query = next;
    if (timeChanged && query.time.kind === "CUSTOM") draft = { ...query.time };
    if (query.view === "COMPONENT") expanded = false;
    if (context.state.status !== "success") context.reset();
    [resolution, ...facts, analysis, ...Object.values(options)].forEach(block => block.reset());
    for (const [kind, task] of tasks) tasks.set(kind, { ...task, offset: 0, retained: [] });
    notify(); resume();
  }
  function restoreUrl(raw: AdminUrlQuery, initial = false) {
    const next = parseAdminQuery(raw);
    deps.writeUrl?.(encodeAdminQuery(next), "replace");
    if (initial || adminBusinessSignature(next) !== adminBusinessSignature(query)) { newRound(next); return; }
    const tableChanged = adminModelsSignature(next) !== adminModelsSignature(query);
    query = next;
    if (tableChanged) { models.reset(); if (resolution.state.data) readModels(); }
    notify();
  }
  function business(patch: Partial<Pick<AdminStatisticsQuery, "time" | "view" | "filters">>) {
    const next = parseAdminQuery(encodeAdminQuery({ ...query, ...structuredClone(patch), page: { ...query.page, offset: 0 } }));
    if (adminBusinessSignature(next) === adminBusinessSignature(query)) return;
    deps.writeUrl?.(encodeAdminQuery(next), "push"); newRound(next);
  }
  function table(patch: Partial<Pick<AdminStatisticsQuery, "grouping" | "order" | "direction" | "page">>) {
    const next = parseAdminQuery(encodeAdminQuery({ ...query, ...patch }));
    if (adminModelsSignature(next) === adminModelsSignature(query)) return;
    query = next; deps.writeUrl?.(encodeAdminQuery(query), "push"); models.reset();
    if (resolution.state.data) readModels(); notify();
  }
  function retry(name: "context" | "resolution" | "current" | "previous" | "models" | "analysis" | AdminOptionKind) {
    if (deps.blocked()) return;
    const block = { context, resolution, current, previous, models, analysis, ...options }[name];
    if (block.state.status !== "failure" || block.state.issue?.reason === "DEFINITION_CONFLICT") return;
    block.reset();
    if (name === "context") void readContext(); else if (name === "resolution") void resolve();
    else if (name === "current") readCurrent(); else if (name === "previous") readPrevious();
    else if (name === "models") readModels(); else if (name === "analysis") readAnalysis(); else readOptions(name);
  }
  function openOptions(kind: AdminOptionKind, search = "", more = false, filterOverrides?: AdminReadInput["filters"]) {
    const block = options[kind], data = block.state.data;
    if (more && (block.state.status !== "success" || !data || BigInt(data.nextOffset) >= BigInt(data.total))) return;
    tasks.set(kind, { search: more ? data!.search : search.trim().slice(0, 128), offset: more ? data!.nextOffset : 0, retained: more ? data!.items : [], filterOverrides:more?tasks.get(kind)?.filterOverrides:structuredClone(filterOverrides) });
    block.reset("idle", more); readOptions(kind);
  }
  function closeOptions(kind: AdminOptionKind) { tasks.delete(kind); options[kind].interrupt(); notify(); }
  function expand(value: boolean) { expanded = value && query.view === "REQUEST"; if (expanded && resolution.state.data) readAnalysis(); else if (!expanded) analysis.interrupt(); notify(); }
  function customDraft(patch: Partial<AdminCustomTime>) { draft = { ...draft, ...patch, kind: "CUSTOM" }; notify(); }
  async function applyCustom() {
    const value = adminCustomTime(draft);
    if (!value || context.state.status!=="success" || deps.blocked()) return false;
    business({ time: value });
    const version=round;
    await resolutionTask;
    return version===round && !deps.blocked() && resolution.state.status==="success";
  }
  function clear() {
    round++; pause(); query = defaultAdminQuery(); draft = { kind: "CUSTOM", start_local: "", end_local: "" };
    expanded = false; measured = false; parent = undefined; tasks.clear(); all.forEach(block => block.reset()); deps.writeUrl?.({}, "replace"); notify();
  }
  return { state: { context: context.state, resolution: resolution.state, current: current.state, previous: previous.state, models: models.state, analysis: analysis.state, options: Object.fromEntries(ADMIN_OPTION_KINDS.map(kind => [kind, options[kind].state])) as Record<AdminOptionKind, typeof options["USER"]["state"]> },
    query: () => structuredClone(query), draft: () => ({ ...draft }), expanded: () => expanded,
    restoreUrl, business, table, resume, pause, clear, retry, openOptions, closeOptions, expand, customDraft, applyCustom, queue };
}
