import { computed, ref } from "vue";
import type { LegacyScheduleCheck } from "@/services/types/rateCards";

export function createLegacyScheduleCheckController(fetchCheck: (signal: AbortSignal) => Promise<LegacyScheduleCheck>, pageSize = 20) {
  const result = ref<LegacyScheduleCheck | null>(null);
  const error = ref<string | null>(null);
  const loading = ref(false);
  const page = ref(1);
  let controller: AbortController | null = null;
  let sequence = 0;
  const totalPages = computed(() => Math.max(1, Math.ceil((result.value?.details.length ?? 0) / pageSize)));
  const visibleDetails = computed(() => result.value?.details.slice((page.value - 1) * pageSize, page.value * pageSize) ?? []);
  async function run(): Promise<void> {
    controller?.abort();
    const current = ++sequence;
    const request = new AbortController();
    controller = request;
    result.value = null;
    error.value = null;
    loading.value = true;
    page.value = 1;
    try {
      const checked = await fetchCheck(request.signal);
      if (checked.scan_complete !== true || (checked.configuration_transition_ready && checked.blocking_count !== 0)) throw new Error("The legacy schedule scan was incomplete or inconsistent");
      if (current === sequence && !request.signal.aborted) result.value = checked;
    } catch (cause) {
      if (current === sequence && !request.signal.aborted) error.value = cause instanceof Error ? cause.message : String(cause);
    } finally {
      if (current === sequence) loading.value = false;
    }
  }
  function stop(): void { controller?.abort(); sequence++; loading.value = false; }
  return { result, error, loading, page, totalPages, visibleDetails, run, stop };
}
