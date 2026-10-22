import { onMounted, onUnmounted, shallowRef } from "vue";
import { onAccountScopeChange } from "@/services/accountScope";
import { beginPageMeasurement } from "@/services/performance";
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
    fetchContext: (signal) => getStatisticsContext(signal),
    resolveRange: resolveStatisticsRange,
    queryHome: getHomeStatistics,
    queryUsage: getUsageStatistics,
    beginMeasurement: () => beginPageMeasurement(page === "HOME" ? "DASHBOARD" : "MANAGEMENT_STATISTICS"),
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
  const unsubscribeAccount=onAccountScopeChange(controller.invalidateAccount);
  const unsubscribe = controller.subscribe((next) => { state.value = next; });
  onMounted(controller.start);
  onUnmounted(() => {
    controller.stop();
    unsubscribe();
    unsubscribeAccount();
  });
  return {
    state,
    refresh: controller.refresh,
    setPreset: controller.setPreset,
    setFilters: controller.setFilters,
    setMetric: controller.setMetric,
    setUsageDetails:controller.setUsageDetails,setView:controller.setView,setGrouping:controller.setGrouping,setOrder:controller.setOrder,setModelPage:controller.setModelPage,
    setCustomDraft: controller.setCustomDraft,
    applyCustom: controller.applyCustom,
  };
}
