<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { AlertTriangle, CheckCircle2, Loader2, RefreshCcw } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { FxRateFact, FxRateStatus } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import {
  buildFxHealthView,
  safeFxProviderErrorKey,
} from "../composables/fxRateState";

const props = defineProps<{
  status: FxRateStatus | null;
  latestFact: FxRateFact | null;
  loading: boolean;
  error: string;
}>();
defineEmits<{ reload: [] }>();
const { t, locale } = useI18n();
const view = computed(() =>
  props.status ? buildFxHealthView(props.status.health) : null,
);

function formatDate(value: number | null | undefined) {
  return value == null
    ? t("common.notAvailable")
    : formatTimestamp(value, locale.value) || t("common.notAvailable");
}

function formatAge(value: number | null) {
  if (value === null) return t("common.notAvailable");
  const minutes = Math.floor(value / 60_000);
  if (minutes < 60) return t("fxRatePage.age.minutes", { count: minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return t("fxRatePage.age.hours", { count: hours });
  return t("fxRatePage.age.days", { count: Math.floor(hours / 24) });
}

function modeLabel(status: FxRateStatus) {
  if (status.latest_source === "manual") return t("fxRatePage.mode.manual");
  if (status.source_state.automatic_enabled) return t("fxRatePage.mode.automatic");
  return t("fxRatePage.mode.disabled");
}

function providerError(status: FxRateStatus) {
  const key = safeFxProviderErrorKey(status.source_state.last_error_code);
  return key ? t(key) : t("common.notAvailable");
}
</script>

<template>
  <section
    class="overflow-hidden rounded-xl border bg-white"
    :class="view?.attention ? (status?.health === 'FETCH_FAILED' ? 'border-red-200' : 'border-amber-200') : 'border-gray-200'"
    aria-live="polite"
  >
    <div v-if="loading && !status" class="flex items-center px-4 py-8 sm:px-6" aria-busy="true">
      <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
      <span class="text-sm text-gray-500">{{ t("fxRatePage.status.loading") }}</span>
    </div>
    <div v-else-if="error && !status" class="flex flex-col gap-3 bg-red-50 px-4 py-5 sm:flex-row sm:items-center sm:justify-between sm:px-6">
      <div class="flex gap-2 text-sm text-red-700">
        <AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" />
        <span>{{ t("fxRatePage.status.loadFailed", { error }) }}</span>
      </div>
      <Button variant="outline" size="sm" class="w-full sm:w-auto" @click="$emit('reload')">{{ t("common.retry") }}</Button>
    </div>
    <template v-else-if="status && view">
      <div
        class="flex flex-col gap-4 px-4 py-4 sm:flex-row sm:items-start sm:justify-between sm:px-6"
        :class="view.attention ? (status.health === 'FETCH_FAILED' ? 'bg-red-50' : 'bg-amber-50') : 'bg-gray-50/70'"
      >
        <div class="flex min-w-0 gap-3">
          <AlertTriangle v-if="view.attention" class="mt-0.5 h-5 w-5 shrink-0" :class="status.health === 'FETCH_FAILED' ? 'text-red-600' : 'text-amber-700'" />
          <CheckCircle2 v-else class="mt-0.5 h-5 w-5 shrink-0 text-gray-500" />
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <h2 class="text-sm font-semibold text-gray-900">{{ t("fxRatePage.status.title") }}</h2>
              <Badge :class="view.badgeClass">{{ t(view.labelKey) }}</Badge>
            </div>
            <p class="mt-1 text-xs leading-5 text-gray-600">{{ t(view.descriptionKey) }}</p>
          </div>
        </div>
        <Button variant="ghost" size="sm" class="w-full sm:w-auto" :disabled="loading" @click="$emit('reload')">
          <RefreshCcw class="mr-1.5 h-3.5 w-3.5" :class="{ 'animate-spin': loading }" />
          {{ t("common.refresh") }}
        </Button>
      </div>
      <dl class="grid grid-cols-1 gap-x-5 gap-y-4 px-4 py-4 text-xs sm:grid-cols-2 sm:px-6 lg:grid-cols-4">
        <div><dt class="text-gray-400">{{ t("fxRatePage.status.mode") }}</dt><dd class="mt-1 font-medium text-gray-800">{{ modeLabel(status) }}</dd></div>
        <div><dt class="text-gray-400">{{ t("fxRatePage.status.provider") }}</dt><dd class="mt-1 font-medium text-gray-800">{{ status.latest_source?.toUpperCase() ?? t("common.notAvailable") }}</dd></div>
        <div><dt class="text-gray-400">{{ t("fxRatePage.status.lastSuccess") }}</dt><dd class="mt-1 font-medium text-gray-800">{{ formatDate(status.source_state.last_success_at) }}</dd></div>
        <div><dt class="text-gray-400">{{ t("fxRatePage.status.age") }}</dt><dd class="mt-1 font-medium text-gray-800">{{ formatAge(status.stale_age_ms) }}</dd></div>
        <div><dt class="text-gray-400">{{ t("fxRatePage.status.providerDate") }}</dt><dd class="mt-1 font-medium text-gray-800">{{ latestFact?.provider_date ?? t("common.notAvailable") }}</dd></div>
        <div><dt class="text-gray-400">{{ t("fxRatePage.status.fetchedAt") }}</dt><dd class="mt-1 font-medium text-gray-800">{{ formatDate(latestFact?.observed_at) }}</dd></div>
        <div>
          <dt class="text-gray-400">{{ t("fxRatePage.status.activeFact") }}</dt>
          <dd class="mt-1 font-medium text-gray-800">
            <RouterLink v-if="status.latest_fact_id" :to="{ name: RouteName.Settings, query: { fact_id: String(status.latest_fact_id) }, hash: '#fx-rate' }" class="underline underline-offset-2">{{ t("common.view") }}</RouterLink>
            <span v-else>{{ t("common.notAvailable") }}</span>
          </dd>
        </div>
        <div><dt class="text-gray-400">{{ t("fxRatePage.status.lastError") }}</dt><dd class="mt-1 font-medium" :class="status.source_state.last_error_code ? 'text-red-700' : 'text-gray-800'">{{ providerError(status) }}</dd></div>
      </dl>
    </template>
  </section>
</template>
