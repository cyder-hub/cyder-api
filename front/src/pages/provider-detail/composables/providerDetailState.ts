import { computed, ref, shallowRef, watch } from "vue";
import type { ProviderListItem } from "../../../services/types/providers.ts";
import { currentAccountGeneration, onAccountScopeChange } from "../../../services/accountScope.ts";
export const PROVIDER_MODEL_PAGE_SIZE = 50;
export type ProviderDetailLoader = (id: number, signal: AbortSignal) => Promise<ProviderListItem>;
const loadDetail: ProviderDetailLoader = async (id, signal) => (await import("../../../services/providers.ts")).getProviderDetail(id, signal);
export function providerDetailId(value: unknown): number | null {
  if (typeof value !== "string" || !/^[1-9]\d*$/.test(value)) return null;
  const id = Number(value);
  return Number.isSafeInteger(id) ? id : null;
}
export function createProviderDetailState(loader: ProviderDetailLoader = loadDetail) {
  const detail = shallowRef<ProviderListItem | null>(null);
  const loading = ref(false);
  const error = ref<"NOT_FOUND" | "FORBIDDEN" | "FAILED" | null>(null);
  const modelPage = ref(1);
  const modelPages = computed(() => Math.max(1, Math.ceil((detail.value?.models.length ?? 0) / PROVIDER_MODEL_PAGE_SIZE)));
  const shownModels = computed(() => detail.value?.models.slice((modelPage.value - 1) * PROVIDER_MODEL_PAGE_SIZE, modelPage.value * PROVIDER_MODEL_PAGE_SIZE) ?? []);
  let generation = 0;
  let controller: AbortController | null = null;
  let disposed = false;
  function reset() {
    generation++;
    controller?.abort();
    controller = null;
    detail.value = null;
    loading.value = false;
    error.value = null;
    modelPage.value = 1;
  }
  const stopAccount = onAccountScopeChange(reset);
  const stopPage = watch(modelPages, pages => { modelPage.value = Math.min(modelPage.value, pages); }, { flush: "sync" });
  function setModelPage(page: number) { modelPage.value = Math.max(1, Math.min(modelPages.value, Number.isInteger(page) ? page : 1)); }
  async function load(id: number | null) {
    if (disposed) return;
    reset();
    if (id === null || !Number.isSafeInteger(id) || id <= 0) { error.value = "NOT_FOUND"; return; }
    const token = generation, account = currentAccountGeneration(), request = new AbortController();
    controller = request;
    loading.value = true;
    const current = () => !disposed && token === generation && account === currentAccountGeneration() && !request.signal.aborted;
    try {
      const result = await loader(id, request.signal);
      if (current()) {
        if (result.provider.id !== id) error.value = "FAILED";
        else detail.value = result;
      }
    } catch (cause) {
      if (current()) {
        const status = (cause as {response?: {status?: number}})?.response?.status;
        error.value = status === 404 ? "NOT_FOUND" : status === 403 ? "FORBIDDEN" : "FAILED";
      }
    } finally {
      if (current()) { loading.value = false; controller = null; }
    }
  }
  function dispose() { disposed = true; reset(); stopPage(); stopAccount(); }
  return { detail, loading, error, modelPage, modelPages, shownModels, setModelPage, load, reset, dispose };
}
