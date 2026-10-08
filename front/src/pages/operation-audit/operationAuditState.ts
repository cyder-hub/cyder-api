import { computed, ref } from "vue";
import { currentAccountGeneration, currentAccountSubject, onAccountScopeChange } from "../../services/accountScope.ts";
import { mayPerformUserOperation } from "../../router/management-permissions.ts";
import type { OperationAuditDetail, OperationAuditFilters, OperationAuditOptions, OperationAuditPage, OperationAuditQuery } from "../../services/types/operationAudit.ts";

export interface OperationAuditDependencies {
  list: (query: OperationAuditQuery, signal: AbortSignal) => Promise<OperationAuditPage>;
  options: (filters: OperationAuditFilters, signal: AbortSignal) => Promise<OperationAuditOptions>;
  detail: (id: number, signal: AbortSignal) => Promise<OperationAuditDetail>;
}
const emptyOptions = (): OperationAuditOptions => ({ actors: [], actors_truncated: false, targets: [], targets_truncated: false, kinds: [], phases: [], results: [] });

/** A page instance belongs to one verified account generation, including its filters and cursors. */
export function createOperationAuditState(deps: OperationAuditDependencies, initial: OperationAuditFilters = {}) {
  const generation = currentAccountGeneration();
  let disposed = false;
  const slots: Record<"list" | "options" | "detail", AbortController | null> = { list: null, options: null, detail: null };
  const filters = ref<OperationAuditFilters>({ ...initial });
  const page = ref<OperationAuditPage>({ items: [], total: 0, next_cursor: null });
  const options = ref<OperationAuditOptions>(emptyOptions());
  const detail = ref<OperationAuditDetail | null>(null);
  const selectedId = ref<number | null>(null);
  const loading = ref(false), optionsLoading = ref(false), detailLoading = ref(false);
  const error = ref(false), optionsError = ref(false), detailError = ref(false);
  const cursors = ref<Array<string | undefined>>([undefined]);
  const pageIndex = ref(0);
  const allowed = () => !disposed && generation === currentAccountGeneration() && mayPerformUserOperation(currentAccountSubject(), "OPERATION_AUDIT_READ");
  const begin = (slot: keyof typeof slots) => { slots[slot]?.abort(); const controller = new AbortController(); slots[slot] = controller; return controller; };
  const current = (slot: keyof typeof slots, controller: AbortController) => allowed() && slots[slot] === controller && !controller.signal.aborted;
  function clear() {
    for (const slot of Object.keys(slots) as Array<keyof typeof slots>) { slots[slot]?.abort(); slots[slot] = null; }
    filters.value = {}; page.value = { items: [], total: 0, next_cursor: null }; options.value = emptyOptions();
    detail.value = null; selectedId.value = null; cursors.value = [undefined]; pageIndex.value = 0;
    loading.value = optionsLoading.value = detailLoading.value = false;
    error.value = optionsError.value = detailError.value = false;
  }
  const stop = onAccountScopeChange(clear);
  async function loadList() {
    if (!allowed()) return;
    const controller = begin("list"); loading.value = true; error.value = false;
    page.value = { items: [], total: 0, next_cursor: null };
    const query = { ...filters.value, limit: 50, cursor: cursors.value[pageIndex.value] };
    try { const value = await deps.list(query, controller.signal); if (current("list", controller)) page.value = value; }
    catch { if (current("list", controller)) error.value = true; }
    finally { if (current("list", controller)) loading.value = false; }
  }
  async function loadOptions() {
    if (!allowed()) return;
    const controller = begin("options"); optionsLoading.value = true; optionsError.value = false; options.value = emptyOptions();
    // Choice lists describe this time/association scope, so selecting one choice does not erase its alternatives.
    const { from_ms, to_ms, parent_operation_id, request_id } = filters.value;
    try { const value = await deps.options({ from_ms, to_ms, parent_operation_id, request_id }, controller.signal); if (current("options", controller)) options.value = value; }
    catch { if (current("options", controller)) optionsError.value = true; }
    finally { if (current("options", controller)) optionsLoading.value = false; }
  }
  function closeDetail() { slots.detail?.abort(); slots.detail = null; selectedId.value = null; detail.value = null; detailLoading.value = detailError.value = false; }
  async function openDetail(id: number) {
    if (!allowed() || !Number.isSafeInteger(id) || id <= 0) return;
    const controller = begin("detail"); selectedId.value = id; detail.value = null; detailLoading.value = true; detailError.value = false;
    try { const value = await deps.detail(id, controller.signal); if (current("detail", controller)) detail.value = value; }
    catch { if (current("detail", controller)) detailError.value = true; }
    finally { if (current("detail", controller)) detailLoading.value = false; }
  }
  async function refresh() { await Promise.all([loadList(), loadOptions()]); }
  async function applyFilters(next: OperationAuditFilters) {
    if (!allowed()) return;
    filters.value = { ...next }; cursors.value = [undefined]; pageIndex.value = 0; closeDetail(); await refresh();
  }
  async function nextPage() {
    if (!allowed() || loading.value || !page.value.next_cursor) return;
    cursors.value = [...cursors.value.slice(0, pageIndex.value + 1), page.value.next_cursor]; pageIndex.value++; await loadList();
  }
  async function previousPage() { if (!allowed() || loading.value || pageIndex.value === 0) return; pageIndex.value--; await loadList(); }
  function dispose() { disposed = true; stop(); clear(); }
  return { filters, page, options, detail, selectedId, loading, optionsLoading, detailLoading, error, optionsError, detailError,
    pageIndex, canPrevious: computed(() => !loading.value && pageIndex.value > 0), canNext: computed(() => !loading.value && Boolean(page.value.next_cursor)),
    refresh, loadList, loadOptions, applyFilters, nextPage, previousPage, openDetail, closeDetail, dispose };
}
