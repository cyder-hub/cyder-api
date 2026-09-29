import { ref } from "vue";
import { defineStore } from "pinia";
import { getPricingSchedule, listPricingSchedules } from "@/services/pricingSchedules";
import type { PricingScheduleDetail, PricingScheduleListPage } from "@/services/types/pricingSchedules";
import { normalizeError } from "@/utils/error";

export const usePricingScheduleStore = defineStore("pricing-schedule", () => {
  const list = ref<PricingScheduleListPage>({ page: 1, page_size: 20, total: 0, items: [] });
  const detail = ref<PricingScheduleDetail | null>(null);
  const listLoading = ref(false);
  const detailLoading = ref(false);
  const listError = ref<string | null>(null);
  const detailError = ref<string | null>(null);
  let listController: AbortController | null = null;
  let detailController: AbortController | null = null;
  let listRequest = 0;
  let detailRequest = 0;

  async function loadList(query: { page?: number; page_size?: number; name?: string; include_archived?: boolean } = {}): Promise<void> {
    listController?.abort();
    const controller = new AbortController();
    listController = controller;
    const requestId = ++listRequest;
    listLoading.value = true;
    listError.value = null;
    try {
      const result = await listPricingSchedules(query, controller.signal);
      if (requestId === listRequest) list.value = result;
    } catch (cause) {
      if (requestId === listRequest && !controller.signal.aborted) listError.value = normalizeError(cause).message;
    } finally {
      if (requestId === listRequest) listLoading.value = false;
    }
  }
  async function loadDetail(id: number): Promise<PricingScheduleDetail | null> {
    detailController?.abort();
    const controller = new AbortController();
    detailController = controller;
    const requestId = ++detailRequest;
    detailLoading.value = true;
    detailError.value = null;
    try {
      const result = await getPricingSchedule(id, controller.signal);
      if (requestId === detailRequest) detail.value = result;
      return result;
    } catch (cause) {
      if (requestId === detailRequest && !controller.signal.aborted) detailError.value = normalizeError(cause).message;
      return null;
    } finally {
      if (requestId === detailRequest) detailLoading.value = false;
    }
  }
  function setDetail(value: PricingScheduleDetail): void { detail.value = value; detailError.value = null; }
  function stop(): void { listController?.abort(); detailController?.abort(); listRequest++; detailRequest++; listLoading.value = false; detailLoading.value = false; }
  function clearSession(): void {
    stop();
    list.value = { page: 1, page_size: 20, total: 0, items: [] };
    detail.value = null;
    listError.value = null;
    detailError.value = null;
  }
  return { list, detail, listLoading, detailLoading, listError, detailError, loadList, loadDetail, setDetail, stop, clearSession };
});
