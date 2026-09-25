import { onMounted, onUnmounted, shallowRef } from "vue";
import {
  getHomeStatistics,
  getStatisticsContext,
  getUsageStatistics,
  resolveStatisticsRange,
} from "@/services/statistics";
import {
  createStatisticsQueryState,
  decodeStatisticsSelection,
  encodeStatisticsSelection,
  type StatisticsPageKind,
} from "./statisticsQueryState";

export function useStatisticsQuery(page: StatisticsPageKind) {
  const controller = createStatisticsQueryState(page, {
    now: () => Date.now(),
    isVisible: () => document.visibilityState === "visible",
    subscribeVisibility(listener) {
      document.addEventListener("visibilitychange", listener);
      return () => document.removeEventListener("visibilitychange", listener);
    },
    setInterval: (listener, intervalMs) => window.setInterval(listener, intervalMs),
    clearInterval: (handle) => window.clearInterval(handle as number),
    fetchContext: (signal) => getStatisticsContext({}, signal),
    resolveRange: resolveStatisticsRange,
    queryHome: getHomeStatistics,
    queryUsage: getUsageStatistics,
    onAppliedChange(selection) {
      const url = new URL(window.location.href);
      for (const key of [...url.searchParams.keys()]) {
        if (key.startsWith("st_")) url.searchParams.delete(key);
      }
      for (const [key, value] of encodeStatisticsSelection(selection, page)) {
        url.searchParams.set(key, value);
      }
      window.history.replaceState(window.history.state, "", `${url.pathname}${url.search}${url.hash}`);
    },
  }, decodeStatisticsSelection(window.location.search, page));
  const state = shallowRef(controller.snapshot());
  const unsubscribe = controller.subscribe((next) => { state.value = next; });
  onMounted(controller.start);
  onUnmounted(() => {
    controller.stop();
    unsubscribe();
  });
  return {
    state,
    refresh: controller.refresh,
    setPreset: controller.setPreset,
    setFilters: controller.setFilters,
    setMetric: controller.setMetric,
    setCustomDraft: controller.setCustomDraft,
    applyCustom: controller.applyCustom,
  };
}
