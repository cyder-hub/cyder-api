import { computed, ref } from "vue";
import { currentAccountGeneration, onAccountScopeChange, type AccountSubject } from "../../services/accountScope.ts";
import { mayPerformUserOperation } from "../../router/management-permissions.ts";
import { operationsIdentity } from "./operationsRules.ts";
import { OPERATIONS_REASONS, type OperationsEvent, type OperationsDelivery, type OperationsPage, type OperationsEventFilters, type OperationsEventQuery, type OperationsDeliveryQuery, type OperationsEventCommand, type OperationsEventReceipt } from "../../services/types/operations.ts";

export type OperationsEventAction = "silence" | "unsilence" | "resend";
interface Dependencies {
  subject: () => AccountSubject | null;
  list: (query: OperationsEventQuery, signal: AbortSignal) => Promise<OperationsPage<OperationsEvent>>;
  detail: (id: string, signal: AbortSignal) => Promise<OperationsEvent>;
  deliveries: (query: OperationsDeliveryQuery, signal: AbortSignal) => Promise<OperationsPage<OperationsDelivery>>;
  delivery: (id: string, signal: AbortSignal) => Promise<OperationsDelivery>;
  command: (id: string, action: OperationsEventAction, payload: OperationsEventCommand, signal: AbortSignal) => Promise<OperationsEventReceipt>;
  schedule?: (callback: () => void, delay: number) => ReturnType<typeof setTimeout>;
  cancel?: (handle: ReturnType<typeof setTimeout>) => void;
  now?: () => number;
}
const emptyPage = <T>(): OperationsPage<T> => ({ items: [], next_cursor: null });
export function createOperationsEventsState(deps: Dependencies) {
  const filters = ref<OperationsEventFilters>({}), page = ref(emptyPage<OperationsEvent>()), deliveries = ref(emptyPage<OperationsDelivery>());
  const selectedId = ref<string | null>(null), detail = ref<OperationsEvent | null>(null), deliveryDetail = ref<OperationsDelivery | null>(null);
  const loading = ref(false), detailLoading = ref(false), deliveriesLoading = ref(false), deliveryLoading = ref(false), writing = ref(false);
  const error = ref(false), detailError = ref(false), deliveriesError = ref(false), deliveryError = ref(false);
  const commandError = ref<"conflict" | "writeUnknown" | "unavailable" | "denied" | "invalidInput" | "failed" | null>(null);
  const blocked = ref(false), receipt = ref<OperationsEventReceipt | null>(null), pageIndex = ref(0), deliveryPageIndex = ref(0);
  const canRead = computed(() => mayPerformUserOperation(deps.subject(), "OPERATIONS_READ"));
  const canManage = computed(() => mayPerformUserOperation(deps.subject(), "OPERATIONS_EVENT_MANAGE"));
  const generation = currentAccountGeneration(); let disposed = false, polling = false, timer: ReturnType<typeof setTimeout> | null = null;
  let eventCursors: Array<string | undefined> = [undefined], deliveryCursors: Array<string | undefined> = [undefined];
  const requests = new Map<string, AbortController>();
  const current = (request: AbortController) => !disposed && !request.signal.aborted && generation === currentAccountGeneration() && canRead.value;
  function requestFor(slot: string) { requests.get(slot)?.abort(); const request = new AbortController(); requests.set(slot, request); return request; }
  function stopTimer() { if (timer !== null) (deps.cancel ?? clearTimeout)(timer); timer = null; }
  async function loadList() {
    if (disposed || !canRead.value || writing.value) return;
    const request = requestFor("list"); loading.value = true; error.value = false;
    try { const next = await deps.list({ ...filters.value, limit: 50, cursor: eventCursors[pageIndex.value] }, request.signal); if (current(request)) page.value = next; }
    catch { if (current(request)) { error.value = true; page.value = emptyPage(); } }
    finally { if (current(request)) loading.value = false; }
  }
  async function loadDeliveries() {
    const id = selectedId.value; if (disposed || !canRead.value || !id || writing.value) return;
    const request = requestFor("deliveries"); deliveriesLoading.value = true; deliveriesError.value = false;
    try { const next = await deps.deliveries({ event_id: id, limit: 50, cursor: deliveryCursors[deliveryPageIndex.value] }, request.signal); if (current(request) && selectedId.value === id) deliveries.value = next; }
    catch { if (current(request) && selectedId.value === id) { deliveriesError.value = true; deliveries.value = emptyPage(); } }
    finally { if (current(request)) deliveriesLoading.value = false; }
  }
  async function loadDetail(recover = false) {
    const id = selectedId.value; if (disposed || !canRead.value || !id || writing.value) return;
    const request = requestFor("detail"); detailLoading.value = true; detailError.value = false;
    try { const next = await deps.detail(id, request.signal); if (current(request) && selectedId.value === id) { detail.value = next; if (recover) { blocked.value = false; commandError.value = null; receipt.value = null; } } }
    catch { if (current(request) && selectedId.value === id) detailError.value = true; }
    finally { if (current(request)) detailLoading.value = false; }
  }
  function closeDetail() {
    for (const slot of ["detail", "deliveries", "delivery"]) requests.get(slot)?.abort();
    selectedId.value = null; detail.value = null; deliveryDetail.value = null; deliveries.value = emptyPage();
    detailLoading.value = deliveriesLoading.value = deliveryLoading.value = false;
    detailError.value = deliveriesError.value = deliveryError.value = false;
    // An uncertain command remains blocked across selecting another event until a deliberate read.
    receipt.value = null; deliveryCursors = [undefined]; deliveryPageIndex.value = 0;
  }
  async function openDetail(id: string) {
    if (writing.value || !operationsIdentity(id) || disposed || !canRead.value) return;
    closeDetail(); selectedId.value = id; await Promise.all([loadDetail(), loadDeliveries()]);
  }
  async function openDelivery(id: string) {
    if (!operationsIdentity(id) || !selectedId.value || disposed || !canRead.value || writing.value) return;
    const eventId = selectedId.value, request = requestFor("delivery"); deliveryDetail.value = null; deliveryLoading.value = true; deliveryError.value = false;
    try { const next = await deps.delivery(id, request.signal); if (current(request) && selectedId.value === eventId && next.event_id === eventId) deliveryDetail.value = next; }
    catch { if (current(request)) deliveryError.value = true; }
    finally { if (current(request)) deliveryLoading.value = false; }
  }
  async function applyFilters(next: OperationsEventFilters) { filters.value = { ...next }; eventCursors = [undefined]; pageIndex.value = 0; page.value = emptyPage(); await loadList(); }
  async function turnPage(direction: 1 | -1, destination = false) {
    if (writing.value || (destination ? deliveriesLoading.value : loading.value)) return;
    const index = destination ? deliveryPageIndex : pageIndex, target = destination ? deliveries : page, cursors = destination ? deliveryCursors : eventCursors;
    if (direction === 1) { if (!target.value.next_cursor) return; cursors[index.value + 1] = target.value.next_cursor; cursors.length = index.value + 2; }
    else if (index.value === 0) return;
    index.value += direction;
    if (destination) deliveries.value = emptyPage(); else page.value = emptyPage();
    await (destination ? loadDeliveries() : loadList());
  }
  async function command(action: OperationsEventAction, reason?: OperationsEventCommand["reason"], durationMs?: number) {
    const event = detail.value;
    if (disposed || !canManage.value || !event || selectedId.value !== event.id || blocked.value || writing.value || detailLoading.value || detailError.value) return;
    const payload: OperationsEventCommand = { expected_revision: event.row_revision };
    if (action === "unsilence") { if (event.lifecycle !== "ACTIVE" || !event.silence) return; }
    else {
      if (!reason || !OPERATIONS_REASONS.includes(reason) || event.lifecycle === "CLOSED_BY_CONFIGURATION") { commandError.value = "invalidInput"; return; }
      payload.reason = reason;
      if (action === "silence") {
        if (event.lifecycle !== "ACTIVE" || !Number.isInteger(durationMs) || (durationMs ?? 0) < 1 || durationMs! > 86400000) { commandError.value = "invalidInput"; return; }
        payload.until_ms = (deps.now ?? Date.now)() + durationMs!;
      }
    }
    stopTimer(); for (const slot of ["detail", "deliveries", "delivery"]) requests.get(slot)?.abort();
    detailLoading.value = deliveriesLoading.value = deliveryLoading.value = false;
    const request = requestFor("command"); writing.value = true; commandError.value = null; receipt.value = null;
    try { const next = await deps.command(event.id, action, payload, request.signal); if (current(request) && selectedId.value === event.id) { detail.value = next.event; receipt.value = next; } }
    catch (cause) {
      if (!current(request) || selectedId.value !== event.id) return;
      const response = (cause as { response?: { status?: number; data?: { code?: number } } })?.response;
      if (response?.status === 409 && response.data?.code === 1750) { blocked.value = true; commandError.value = "conflict"; }
      else if (response?.status === 503 && response.data?.code === 1751) commandError.value = "unavailable";
      else if (response?.status === 403) commandError.value = "denied";
      else if (response?.status === 400 || response?.status === 404) commandError.value = "invalidInput";
      else if (!response || (response.status ?? 0) >= 500 || response.data?.code === 1752) { blocked.value = true; commandError.value = "writeUnknown"; }
      else commandError.value = "failed";
    } finally { if (current(request)) { writing.value = false; if (receipt.value) await loadDeliveries(); schedulePoll(); } }
  }
  async function poll() {
    if (!polling || disposed || writing.value) return;
    // Never replace an in-flight user read, catch up missed ticks, or write from polling.
    if (![loading.value, detailLoading.value, deliveriesLoading.value, deliveryLoading.value].some(Boolean)) {
      await Promise.all([loadList(), ...(selectedId.value ? [loadDetail(), loadDeliveries()] : [])]);
    }
    schedulePoll();
  }
  function schedulePoll() { stopTimer(); if (polling && !disposed && canRead.value && !writing.value) timer = (deps.schedule ?? setTimeout)(() => { timer = null; void poll(); }, 15000); }
  function setPolling(enabled: boolean) {
    polling = enabled; stopTimer();
    if (!enabled) {
      for (const slot of ["list", "detail", "deliveries", "delivery"]) requests.get(slot)?.abort();
      loading.value = detailLoading.value = deliveriesLoading.value = deliveryLoading.value = false;
    } else schedulePoll();
  }
  function dispose() {
    disposed = true; polling = false; stopTimer(); for (const request of requests.values()) request.abort(); requests.clear();
    closeDetail(); page.value = emptyPage(); filters.value = {}; commandError.value = null; blocked.value = writing.value = loading.value = error.value = false;
    pageIndex.value = 0; eventCursors = [undefined]; stopScope();
  }
  const stopScope = onAccountScopeChange(dispose);
  return { filters, page, deliveries, selectedId, detail, deliveryDetail, loading, detailLoading, deliveriesLoading, deliveryLoading, writing, error, detailError, deliveriesError, deliveryError, commandError, blocked, receipt, pageIndex, deliveryPageIndex, canRead, canManage, loadList, loadDetail, loadDeliveries, openDetail, closeDetail, openDelivery, applyFilters, turnPage, command, setPolling, dispose };
}
