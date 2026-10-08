import { onMounted, onUnmounted, shallowRef, watch } from "vue";
import { onAccountScopeChange } from "@/services/accountScope";
import { useAuthStore } from "@/store/authStore";
import { mayPerformUserOperation } from "@/router/management-permissions";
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
    fetchContext: (signal) => getStatisticsContext(signal),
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
  const auth=useAuthStore();
  const unsubscribeAccount=onAccountScopeChange(controller.invalidateAccount);
  watch(()=>[auth.lifecycle,auth.subject?.user_id,auth.subject?.role,auth.subject?.is_enabled],()=>{
    if(auth.lifecycle==='authenticated' && mayPerformUserOperation(auth.subject,'OPERATIONS_READ')) void controller.refresh(true);
  });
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
    setView:controller.setView,setGrouping:controller.setGrouping,setOrder:controller.setOrder,setModelPage:controller.setModelPage,
    setCustomDraft: controller.setCustomDraft,
    applyCustom: controller.applyCustom,
  };
}
