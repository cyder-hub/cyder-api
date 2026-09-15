<script setup lang="ts">
import { computed } from "vue";
import { DatabaseZap, Loader2, RefreshCcw, Wrench } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useAppI18n } from "@/i18n";
import { COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED } from "@/services/costAnalysis";
import type { CostAnalysisStatus } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { formatNumberValue } from "@/utils/number";

const props = defineProps<{
  status: CostAnalysisStatus | null;
  loading: boolean;
  error: string | null;
}>();

const emit = defineEmits<{
  refresh: [];
  recovery: [];
}>();

const { t, locale } = useAppI18n();

const badgeClass = computed(() => {
  if (props.status?.mode === "REBUILD_FAILED") {
    return "border-red-200 bg-red-50 text-red-700";
  }
  if (props.status?.mode === "REBUILDING") {
    return "border-blue-200 bg-blue-50 text-blue-700";
  }
  if (props.status?.health === "DEGRADED") {
    return "border-amber-200 bg-amber-50 text-amber-700";
  }
  return "border-emerald-200 bg-emerald-50 text-emerald-700";
});

const statusLabel = computed(() => {
  if (!props.status) return t("costPage.projection.unavailable");
  if (props.status.mode === "REBUILDING") return t("costPage.projection.rebuilding");
  if (props.status.mode === "REBUILD_FAILED") return t("costPage.projection.rebuildFailed");
  return props.status.health === "DEGRADED"
    ? t("costPage.projection.degraded")
    : t("costPage.projection.healthy");
});

function formatDate(value: number | null): string {
  return value === null
    ? t("common.notAvailable")
    : formatTimestamp(value, locale.value) || t("common.notAvailable");
}

function formatLag(value: number): string {
  if (value < 1_000) {
    return t("costPage.projection.lagMilliseconds", { value });
  }
  if (value < 60_000) {
    return t("costPage.projection.lagSeconds", {
      value: Math.round(value / 1_000),
    });
  }
  return t("costPage.projection.lagMinutes", {
    value: Math.round(value / 60_000),
  });
}
</script>

<template>
  <section
    class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5"
    aria-labelledby="cost-freshness-title"
  >
    <div class="flex flex-col gap-4 lg:flex-row lg:items-start lg:justify-between">
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-2">
          <h2 id="cost-freshness-title" class="text-sm font-semibold text-gray-900">
            {{ t("costPage.projection.title") }}
          </h2>
          <Badge :class="badgeClass">{{ statusLabel }}</Badge>
          <Badge v-if="status" variant="outline" class="font-mono">
            {{ t("costPage.projection.epoch", { epoch: status.active_epoch }) }}
          </Badge>
        </div>
        <p v-if="error" class="mt-2 text-sm text-red-700" role="alert">
          {{ error }}
        </p>
        <p
          v-else-if="status?.mode === 'REBUILDING'"
          class="mt-2 max-w-3xl text-sm leading-6 text-blue-700"
        >
          {{ t("costPage.projection.rebuildingDescription") }}
        </p>
        <p
          v-else-if="status?.mode === 'REBUILD_FAILED'"
          class="mt-2 max-w-3xl text-sm leading-6 text-red-700"
        >
          {{ status.last_safe_error_code === COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED ? t("costPage.projection.upgradeRebuildRequired") : t("costPage.projection.rebuildFailedDescription") }}
        </p>
        <p v-else class="mt-2 max-w-3xl text-sm leading-6 text-gray-500">
          {{ t("costPage.projection.description") }}
        </p>
      </div>
      <div class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row">
        <Button variant="outline" class="w-full sm:w-auto" :disabled="loading" @click="emit('recovery')">
          <Wrench class="h-4 w-4" />
          {{ t("costPage.recovery.open") }}
        </Button>
        <Button variant="outline" class="w-full sm:w-auto" :disabled="loading" @click="emit('refresh')">
          <Loader2 v-if="loading" class="h-4 w-4 animate-spin" />
          <RefreshCcw v-else class="h-4 w-4" />
          {{ t("common.refresh") }}
        </Button>
      </div>
    </div>

    <div v-if="status" class="mt-4 grid grid-cols-2 gap-px overflow-hidden rounded-lg border border-gray-200 bg-gray-100 md:grid-cols-4 xl:grid-cols-6">
      <div class="bg-white px-3 py-3">
        <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("costPage.projection.lag") }}</p>
        <p class="mt-1 font-mono text-sm text-gray-900">{{ formatLag(status.freshness.freshness_lag_ms) }}</p>
      </div>
      <div class="bg-white px-3 py-3">
        <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("costPage.projection.sourceWatermark") }}</p>
        <p class="mt-1 text-xs text-gray-900">{{ formatDate(status.freshness.source_watermark_at) }}</p>
      </div>
      <div class="bg-white px-3 py-3">
        <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("costPage.projection.projectedWatermark") }}</p>
        <p class="mt-1 text-xs text-gray-900">{{ formatDate(status.freshness.projected_watermark_at) }}</p>
      </div>
      <div class="bg-white px-3 py-3">
        <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("costPage.projection.lastSuccess") }}</p>
        <p class="mt-1 text-xs text-gray-900">{{ formatDate(status.last_success_at) }}</p>
      </div>
      <div class="bg-white px-3 py-3">
        <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("costPage.projection.pendingRepaired") }}</p>
        <p class="mt-1 font-mono text-sm text-gray-900">
          {{ formatNumberValue(status.last_observed_pending) }} / {{ formatNumberValue(status.last_observed_repaired) }}
        </p>
      </div>
      <div class="bg-white px-3 py-3">
        <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("costPage.projection.failed") }}</p>
        <p class="mt-1 flex items-center gap-1 font-mono text-sm text-gray-900">
          <DatabaseZap class="h-3.5 w-3.5 text-gray-400" />
          {{ formatNumberValue(status.last_observed_failed) }}
        </p>
      </div>
    </div>
  </section>
</template>
