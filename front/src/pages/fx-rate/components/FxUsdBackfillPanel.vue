<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { Loader2, Play, RefreshCcw } from "lucide-vue-next";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  getCostAnalysisUsdBackfillStatus,
  startCostAnalysisUsdBackfill,
} from "@/services/costAnalysis";
import type { CostUsdBackfillRun, CostUsdBackfillStatus } from "@/services/types";

const { t, locale } = useI18n();
const run = ref<CostUsdBackfillRun | null>(null);
const loading = ref(true);
const starting = ref(false);
const error = ref("");
let generation = 0;
let pollTimer: ReturnType<typeof setTimeout> | null = null;

const running = computed(() => run.value?.status === "RUNNING");
const busy = computed(() => starting.value || running.value);
const statusClass = computed(() => {
  switch (run.value?.status) {
    case "COMPLETED":
      return "border-gray-200 bg-gray-50 text-gray-700";
    case "FAILED":
      return "border-red-200 bg-red-50 text-red-700";
    case "INTERRUPTED":
      return "border-amber-200 bg-amber-50 text-amber-800";
    default:
      return "border-blue-200 bg-blue-50 text-blue-800";
  }
});

function clearPoll(): void {
  if (pollTimer !== null) {
    clearTimeout(pollTimer);
    pollTimer = null;
  }
}

function isTerminal(status: CostUsdBackfillStatus | undefined): boolean {
  return status === "COMPLETED" || status === "FAILED" || status === "INTERRUPTED";
}

function schedulePoll(): void {
  clearPoll();
  if (!running.value) return;
  pollTimer = setTimeout(() => void loadStatus(true), 2_000);
}

function managerErrorCode(errorValue: unknown): number | null {
  if (!errorValue || typeof errorValue !== "object") return null;
  const response = (errorValue as { response?: { data?: unknown } }).response;
  const payload = response?.data;
  if (!payload || typeof payload !== "object") return null;
  const code = (payload as { code?: unknown }).code;
  return typeof code === "number" ? code : null;
}

function commandError(errorValue: unknown): string {
  switch (managerErrorCode(errorValue)) {
    case 1522:
      return t("fxRatePage.backfill.errors.alreadyRunning");
    case 1523:
      return t("fxRatePage.backfill.errors.noWork");
    case 1524:
      return t("fxRatePage.backfill.errors.shuttingDown");
    default:
      return t("fxRatePage.backfill.errors.unknown");
  }
}

async function loadStatus(isPoll = false): Promise<void> {
  const current = ++generation;
  if (!isPoll) loading.value = true;
  if (!isPoll) error.value = "";
  try {
    const result = await getCostAnalysisUsdBackfillStatus();
    if (current !== generation) return;
    error.value = "";
    run.value = result;
    if (result?.status === "RUNNING") schedulePoll();
  } catch (errorValue: unknown) {
    if (current !== generation) return;
    error.value = commandError(errorValue);
    if (!isPoll) run.value = null;
    schedulePoll();
  } finally {
    if (current === generation && !isPoll) loading.value = false;
  }
}

async function start(): Promise<void> {
  if (busy.value) return;
  starting.value = true;
  error.value = "";
  try {
    run.value = await startCostAnalysisUsdBackfill();
    schedulePoll();
  } catch (errorValue: unknown) {
    const message = commandError(errorValue);
    await loadStatus();
    error.value = message;
  } finally {
    starting.value = false;
  }
}

function timestamp(value: number | null): string {
  if (value == null) return t("common.notAvailable");
  return new Intl.DateTimeFormat(locale.value, {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(new Date(value));
}

onMounted(() => void loadStatus());
onBeforeUnmount(() => {
  generation += 1;
  clearPoll();
});
</script>

<template>
  <section data-fx-usd-backfill class="rounded-xl border border-gray-200 bg-white p-4 sm:p-6" :aria-busy="loading || starting || running">
    <div class="flex flex-col gap-4 sm:flex-row sm:items-start sm:justify-between">
      <div class="min-w-0">
        <h2 class="text-sm font-semibold text-gray-900">{{ t("fxRatePage.backfill.title") }}</h2>
        <p class="mt-1 max-w-3xl text-xs leading-5 text-gray-500">{{ t("fxRatePage.backfill.description") }}</p>
      </div>
      <Button class="w-full shrink-0 sm:w-auto" :variant="running ? 'outline' : 'default'" :disabled="busy || loading" @click="start">
        <Loader2 v-if="starting || running" class="mr-1.5 h-4 w-4 animate-spin" />
        <RefreshCcw v-else-if="run && isTerminal(run.status)" class="mr-1.5 h-4 w-4" />
        <Play v-else class="mr-1.5 h-4 w-4" />
        {{ running ? t("fxRatePage.backfill.tracking") : run && isTerminal(run.status) ? t("fxRatePage.backfill.runAgain") : t("fxRatePage.backfill.start") }}
      </Button>
    </div>

    <div v-if="loading && !run" class="mt-4 flex items-center gap-2 text-xs text-gray-500">
      <Loader2 class="h-4 w-4 animate-spin" />{{ t("fxRatePage.backfill.loading") }}
    </div>
    <p v-if="error" class="mt-4 rounded-md border border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700" role="alert">{{ error }}</p>

    <div v-if="run" class="mt-4 border-t border-gray-100 pt-4">
      <div class="flex flex-wrap items-center gap-2">
        <Badge variant="outline" :class="statusClass">{{ t(`fxRatePage.backfill.status.${run.status}`) }}</Badge>
        <span class="text-xs text-gray-500">{{ t("fxRatePage.backfill.updated", { time: timestamp(run.updated_at) }) }}</span>
      </div>
      <dl class="mt-3 grid grid-cols-2 gap-3 text-xs sm:grid-cols-4">
        <div><dt class="text-gray-400">{{ t("fxRatePage.backfill.scanned") }}</dt><dd class="mt-1 font-mono font-medium text-gray-800" data-fx-backfill-scanned>{{ run.scanned_count }}</dd></div>
        <div><dt class="text-gray-400">{{ t("fxRatePage.backfill.succeeded") }}</dt><dd class="mt-1 font-mono font-medium text-gray-800">{{ run.succeeded_count }}</dd></div>
        <div><dt class="text-gray-400">{{ t("fxRatePage.backfill.skipped") }}</dt><dd class="mt-1 font-mono font-medium text-gray-800">{{ run.skipped_count }}</dd></div>
        <div><dt class="text-gray-400">{{ t("fxRatePage.backfill.failed") }}</dt><dd class="mt-1 font-mono font-medium text-gray-800">{{ run.failed_count }}</dd></div>
      </dl>
      <p v-if="run.finished_at != null" class="mt-3 text-xs text-gray-500">{{ t("fxRatePage.backfill.finished", { time: timestamp(run.finished_at) }) }}</p>
      <p v-if="run.error_code" class="mt-2 text-xs text-red-700">{{ t("fxRatePage.backfill.failureCode", { code: run.error_code }) }}</p>
    </div>
  </section>
</template>
