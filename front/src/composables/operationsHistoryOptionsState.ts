import { ref } from "vue";
import { createLatestRequest } from "./latestRequest.ts";
import type { OperationsOptionsRequest } from "../services/types/operationsStatistics.ts";

interface Option { id: string; name: string | null }
interface Page { items: Option[]; offset: number; total: number }
export function createOperationsHistoryOptionsState(fetch: (request: OperationsOptionsRequest, signal: AbortSignal) => Promise<Page>, fallbackError: () => string) {
  const items = ref<Option[]>([]), next = ref<number | null>(null), loading = ref(false), error = ref("");
  const search = ref("");
  const requests = createLatestRequest();
  let scope: OperationsOptionsRequest | null = null;
  let signature: string | null = null;
  let disabled = false;
  let pending = false;
  async function load(reset = true) {
    if (!scope || disabled) return;
    const request = requests.begin();
    loading.value = true; error.value = "";
    if (reset) { items.value = []; next.value = null; }
    try {
      const result = await fetch({ ...scope, search: search.value, page: { offset: reset ? 0 : next.value ?? 0, limit: 50 } }, request.signal);
      if (!request.current()) return;
      const combined = reset ? result.items : [...items.value, ...result.items];
      items.value = [...new Map(combined.map(item => [item.id, item])).values()];
      const offset = result.offset + result.items.length;
      next.value = offset < result.total ? offset : null;
      pending = false;
    } catch (reason) {
      if (request.current()) error.value = reason instanceof Error ? reason.message : fallbackError();
    } finally { if (request.current()) loading.value = false; }
  }
  function updateScope(value: OperationsOptionsRequest | null, key: string, unavailable: boolean) {
    scope = value; disabled = unavailable;
    if (signature !== key) {
      signature = key; requests.cancel(); loading.value = false;
      items.value = []; next.value = null; error.value = ""; search.value = ""; pending = true;
    }
    // Busy/refreshing is a UI state, not a new identity query. Keep names/pages.
    if (pending && scope && !disabled && !loading.value) void load();
  }
  return { items, next, loading, error, search, load, updateScope, dispose: () => requests.dispose() };
}
