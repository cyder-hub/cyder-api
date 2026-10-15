import { selfQueryReason } from "../../services/selfErrors.ts";
import type { SelfQueryReason } from "../../services/types/selfErrors";
import type { SelfModelConnection, SelfConnectionCell, SelfConnectionShapeKind } from "../../services/types/selfConnection";
import { generateConnectionExamples, type ConnectionExample, type ConnectionExamples } from "./connectionExamples.ts";

export type ConnectionLanguage = keyof ConnectionExamples;
export type ConnectionGuideError = "failed" | "unavailable" | "changed" | null;
export interface ConnectionNameOption { kind: "direct" | "logical"; name: string }
interface Dependencies {
  fetch: (name: string, signal: AbortSignal) => Promise<SelfModelConnection>;
  generation: () => number;
  blocked: () => boolean;
  accessStateId: () => string | null;
  origin: () => string;
  copy: (text: string) => Promise<boolean>;
}
export function connectionCellKey(cell: SelfConnectionCell): string { return `${cell.protocol}:${cell.operation}`; }
function fingerprint(value: SelfModelConnection): string {
  return JSON.stringify([value.format_version, value.route_contract_version, value.base_name, value.suffix, value.identity, value.versions, value.cells]);
}
function missing(error: unknown): boolean {
  const value = error as { status?: number; code?: number; response?: { status?: number; data?: { code?: number } } };
  return value?.status === 404 || value?.response?.status === 404 || value?.code === 1424 || value?.response?.data?.code === 1424;
}

export function createConnectionGuideState(deps: Dependencies, notify: () => void = () => {}) {
  const state = { open: false, names: [] as ConnectionNameOption[], name: "", connection: null as SelfModelConnection | null,
    loading: false, error: null as ConnectionGuideError, queryReason: "UNAVAILABLE" as SelfQueryReason, cellKey: "", shape: "TEXT" as SelfConnectionShapeKind,
    stream: false, language: "curl" as ConnectionLanguage };
  let request: AbortController | null = null;
  let epoch = 0;
  let owner = -1;
  let selection = 0;
  let lastFingerprint: string | null = null;
  const changed = () => { selection++; notify(); };
  function resetSelections(): void { state.cellKey = ""; state.shape = "TEXT"; state.stream = false; state.language = "curl"; }
  function cell(): SelfConnectionCell | null { return state.connection?.cells.find((c) => connectionCellKey(c) === state.cellKey) ?? null; }
  function example(): ConnectionExample | null {
    const selected = cell();
    if (!state.open || owner !== deps.generation() || state.loading || state.error || deps.blocked() || !selected
      || state.connection?.versions.group_access !== deps.accessStateId()) return null;
    try { return generateConnectionExamples({ cell: selected, name: state.name, origin: deps.origin(), mode: { stream: state.stream, shape: state.shape } })[state.language]; }
    catch { return null; }
  }
  function close(): void {
    epoch++; owner = -1; request?.abort(); request = null; lastFingerprint = null;
    state.open = false; state.names = []; state.name = ""; state.connection = null; state.loading = false; state.error = null; state.queryReason = "UNAVAILABLE";
    resetSelections(); changed();
  }
  async function load(): Promise<void> {
    if (!state.open || owner !== deps.generation() || !state.name || deps.blocked() || state.loading) return;
    request?.abort(); const current = new AbortController(); request = current;
    const generation = deps.generation(), ticket = ++epoch, name = state.name;
    const previousKey = state.cellKey, previousShape = state.shape, previousStream = state.stream;
    state.loading = true; state.connection = null; state.error = null; state.queryReason = "UNAVAILABLE"; changed();
    const valid = () => !current.signal.aborted && request === current && state.open && epoch === ticket && deps.generation() === generation && !deps.blocked() && state.name === name;
    try {
      const value = await deps.fetch(name, current.signal);
      if (!valid()) return;
      if (value.versions.group_access !== deps.accessStateId()) { state.error = "changed"; resetSelections(); lastFingerprint = null; return; }
      if (value.format_version !== 1 || value.route_contract_version !== 1) { state.error = "changed"; resetSelections(); lastFingerprint = null; return; }
      if (value.name !== name || !value.cells.length) { state.error = "unavailable"; resetSelections(); lastFingerprint = null; return; }
      const nextFingerprint = fingerprint(value);
      if (lastFingerprint !== null && lastFingerprint !== nextFingerprint) {
        lastFingerprint = null; resetSelections(); state.error = "changed"; return;
      }
      lastFingerprint = nextFingerprint; state.connection = value;
      const selected = value.cells.find((c) => connectionCellKey(c) === previousKey)
        ?? value.cells.find((c) => c.operation === "CONVERSATION") ?? value.cells[0]!;
      state.cellKey = connectionCellKey(selected);
      const shape = selected.shapes.find((s) => s.kind === previousShape) ?? selected.shapes[0];
      if (!shape) { state.connection = null; state.error = "unavailable"; resetSelections(); return; }
      state.shape = shape.kind;
      state.stream = previousStream && selected.stream && shape.stream || !shape.non_stream && selected.stream && shape.stream;
      try { generateConnectionExamples({ cell: selected, name, origin: deps.origin(), mode: { stream: state.stream, shape: state.shape } }); }
      catch { state.connection = null; state.error = "unavailable"; resetSelections(); lastFingerprint = null; }
    } catch (error) {
      if (valid()) { state.error = missing(error) ? "unavailable" : "failed"; state.queryReason = selfQueryReason(error); resetSelections(); lastFingerprint = null; }
    } finally {
      if (request === current) { request = null; state.loading = false; changed(); }
    }
  }
  function open(names: ConnectionNameOption[], name: string): Promise<void> {
    if(state.open && state.name===name && state.loading)return Promise.resolve();
    close(); if (deps.blocked() || !names.some((n) => n.name === name)) return Promise.resolve();
    owner = deps.generation(); state.open = true; state.names = names.filter((n, i) => names.findIndex((other) => other.name === n.name) === i).map((n) => ({ ...n }));
    state.name = name; changed(); return load();
  }
  function selectName(name: string): Promise<void> {
    if (!state.open || owner !== deps.generation() || deps.blocked() || !state.names.some((n) => n.name === name)) return Promise.resolve();
    if(state.name===name && state.loading)return Promise.resolve();
    request?.abort();request=null;state.loading=false;epoch++; lastFingerprint = null; state.name = name; state.connection = null; state.error = null; state.queryReason = "UNAVAILABLE"; resetSelections(); changed(); return load();
  }
  function selectCell(key: string): void {
    if (owner !== deps.generation() || state.loading || deps.blocked()) return;
    const selected = state.connection?.cells.find((c) => connectionCellKey(c) === key);
    if (!selected?.shapes.length) return;
    state.cellKey = key; state.shape = selected.shapes[0]!.kind;
    state.stream = !selected.shapes[0]!.non_stream && selected.stream && selected.shapes[0]!.stream;
    changed();
  }
  function selectShape(kind: string): void {
    if (owner !== deps.generation() || state.loading || deps.blocked()) return;
    const selected = cell(), shape = selected?.shapes.find((s) => s.kind === kind);
    if (!selected || !shape) return;
    state.shape = shape.kind;
    state.stream = state.stream && selected.stream && shape.stream || !shape.non_stream && selected.stream && shape.stream;
    changed();
  }
  function selectStream(stream: boolean): void {
    const selected = cell(), shape = selected?.shapes.find((s) => s.kind === state.shape);
    if (!selected || !shape || owner !== deps.generation() || state.loading || deps.blocked() || (stream ? !selected.stream || !shape.stream : !selected.non_stream || !shape.non_stream)) return;
    state.stream = stream; changed();
  }
  function selectLanguage(language: string): void {
    if (["curl", "python", "typescript"].includes(language) && owner === deps.generation() && !deps.blocked()) { state.language = language as ConnectionLanguage; changed(); }
  }
  async function copy(field: "code" | "install" | "run"): Promise<"copied" | "failed" | "stale"> {
    const text = example()?.[field]; if (!text || deps.blocked()) return "stale";
    const ticket = selection, generation = deps.generation(), accessStateId = deps.accessStateId();
    let success = false; try { success = await deps.copy(text); } catch { /* Clipboard denial is a safe local failure. */ }
    if (ticket !== selection || deps.generation() !== generation || deps.accessStateId() !== accessStateId || deps.blocked() || !state.open) return "stale";
    return success ? "copied" : "failed";
  }
  function pause(): void { request?.abort(); request = null; epoch++; state.loading = false; state.connection = null; changed(); }
  return { state, open, close, load, pause, cell, example, selectName, selectCell, selectShape, selectStream, selectLanguage, copy };
}
