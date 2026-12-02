<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { RouteName } from "@/router/route-names";
import { Activity } from "lucide-vue-next";
import HelpHint from "@/components/HelpHint.vue";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { getProviderRuntimeSnapshot } from "@/services/providerRuntime";
import { beginPageMeasurement } from "@/services/performance";
import type { ProviderRuntimeSnapshot, ProviderRuntimeWindow } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { providerRuntimeStatisticsQuery, providerRuntimeRecordsQuery } from "@/utils/operationsStatisticsPresentation";
import { getStatisticsContext } from "@/services/statistics";
import { createLatestRequest } from "@/composables/latestRequest";
import { normalizeError } from "@/utils/error";

const { t, locale } = useI18n();
const router = useRouter();
const windowValue = ref<ProviderRuntimeWindow>("1h");
const snapshot = ref<ProviderRuntimeSnapshot | null>(null);
const loading = ref(false);
const statisticsTimezone = ref<string | null>(null);
const error = ref("");
const requests = createLatestRequest();
onUnmounted(() => requests.dispose());

const load = async () => {
  const request = requests.begin();
  loading.value = true;
  error.value = "";
  const measurement = beginPageMeasurement("PROVIDER_RUNTIME");
  let outcome: "SUCCESS" | "FAILURE" | "CANCELLED" = "CANCELLED";
  try {
    const [value, context] = await Promise.all([
      getProviderRuntimeSnapshot({ window: windowValue.value }, request.signal, measurement?.parent_id),
      getStatisticsContext(request.signal, measurement?.parent_id),
    ]);
    if (request.current()) {
      measurement?.ready();
      snapshot.value = value;
      statisticsTimezone.value = context.timezone;
      outcome = "SUCCESS";
    }
  } catch (cause) {
    if (request.current()) {
      outcome = "FAILURE";
      error.value = normalizeError(cause, t("common.unknownError")).message;
    }
  } finally {
    if (request.current()) loading.value = false;
    measurement?.finish(outcome);
  }
};

const summary = computed(() => {
  const items = snapshot.value?.items ?? [];
  const totalRequests = items.reduce((sum, item) => sum + item.request_count, 0);
  const totalSuccess = items.reduce((sum, item) => sum + item.success_count, 0);
  const totalErrors = items.reduce((sum, item) => sum + item.error_count, 0);
  const totalCancelled = items.reduce((sum, item) => sum + item.cancelled_count, 0);
  return [
    { key: "providers", label: t("providerRuntime.providers"), value: items.length, tone: "default" },
    { key: "requests", label: t("providerRuntime.requests"), value: totalRequests, tone: "default" },
    { key: "success", label: t("providerRuntime.success"), value: totalSuccess, tone: totalSuccess > 0 ? "success" : "default" },
    { key: "errors", label: t("providerRuntime.errors"), value: totalErrors, tone: totalErrors > 0 ? "danger" : "default" },
    { key: "cancelled", label: t("providerRuntime.cancelled"), value: totalCancelled, tone: totalCancelled > 0 ? "warning" : "muted" },
  ] as const;
});

const date = (value: number | null) =>
  value == null ? t("common.notAvailable") : formatTimestamp(value, locale.value) || t("common.notAvailable");

function statisticsLink(providerId: number) {
  return {
    name: RouteName.UsageStatistics,
    query: Object.fromEntries(providerRuntimeStatisticsQuery(snapshot.value!, String(providerId), statisticsTimezone.value!)),
  };
}
function recordsLink(providerId: number) {
  return {
    name: RouteName.Record,
    query: providerRuntimeRecordsQuery(snapshot.value!, String(providerId), statisticsTimezone.value!),
  };
}

onMounted(load);
</script>

<template>
  <div class="flex flex-col gap-4" data-provider-runtime>
    <div class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-gray-200/80 bg-white px-4 py-3">
      <div class="flex items-center gap-1.5 text-sm font-medium text-gray-700">
        <Activity class="h-4 w-4 text-gray-400" />
        <span>{{ t("providerRuntimePage.title") }}</span>
        <HelpHint :label="t('providerRuntimePage.title')" :content="t('operationsStatistics.runtimeScope')" />
      </div>
      <div class="flex w-full items-center gap-2 sm:w-auto">
        <Select v-model="windowValue" @update:model-value="load">
          <SelectTrigger class="h-9 w-full bg-gray-50/50 text-sm sm:w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem v-for="value in ['15m', '1h', '6h', '24h']" :key="value" :value="value">
              {{ t(`providerRuntimePage.window.${value}`) }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
    </div>

    <div
      v-if="error"
      role="alert"
      class="rounded-xl border border-red-200 bg-red-50 px-4 py-3.5 text-sm text-red-700"
    >
      <p>{{ error }}</p>
      <Button class="mt-3" variant="outline" size="sm" @click="load">{{ t("common.retry") }}</Button>
    </div>

    <div v-if="loading && !snapshot" class="space-y-4">
      <div class="grid grid-cols-2 gap-3 rounded-xl border border-gray-200/80 bg-white p-4 sm:grid-cols-5">
        <div v-for="i in 5" :key="i" class="space-y-2">
          <Skeleton class="h-3 w-16" />
          <Skeleton class="h-6 w-12" />
        </div>
      </div>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
        <div class="grid grid-cols-6 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton v-for="i in 6" :key="i" class="h-3.5 w-16" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="i in 4" :key="i" class="grid grid-cols-6 items-center gap-4 px-4 py-3.5">
            <Skeleton v-for="j in 6" :key="j" class="h-4 w-16" />
          </div>
        </div>
      </div>
    </div>

    <template v-if="snapshot">
      <dl
        class="grid grid-cols-2 divide-y divide-gray-100 overflow-hidden rounded-xl border border-gray-200/80 bg-white sm:grid-cols-5 sm:divide-x sm:divide-y-0"
        :class="{ 'opacity-60 transition-opacity': loading }"
      >
        <div v-for="item in summary" :key="item.key" class="px-4 py-3.5">
          <dt class="text-xs font-medium text-gray-500">{{ item.label }}</dt>
          <dd
            class="mt-1 font-mono text-xl font-semibold tabular-nums"
            :class="{
              'text-gray-900': item.tone === 'default',
              'text-emerald-700': item.tone === 'success',
              'text-red-600': item.tone === 'danger',
              'text-amber-700': item.tone === 'warning',
              'text-gray-400': item.tone === 'muted',
            }"
          >
            {{ item.value }}
          </dd>
        </div>
      </dl>

      <div
        v-if="!snapshot.items.length"
        class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-16 text-center"
      >
        <Activity class="h-9 w-9 stroke-1 text-gray-400" />
        <p class="mt-3 text-sm font-medium text-gray-600">{{ t("providerRuntime.empty") }}</p>
      </div>

      <template v-else>
        <div
          class="grid grid-cols-1 gap-3 md:hidden"
          :class="{ 'opacity-60 transition-opacity': loading }"
        >
          <article
            v-for="item in snapshot.items"
            :key="item.provider_id"
            class="rounded-xl border border-gray-200/80 bg-white p-4"
          >
            <RouterLink
              class="font-mono text-sm font-semibold text-gray-900 underline-offset-4 hover:underline"
              :to="{ name: RouteName.ProviderDetail, params: { id: item.provider_id } }"
            >
              {{ t("providerRuntime.provider", { id: item.provider_id }) }}
            </RouterLink>
            <dl class="mt-3 grid grid-cols-2 gap-3 text-xs">
              <div>
                <dt class="text-gray-500">{{ t("providerRuntime.requests") }}</dt>
                <dd class="mt-0.5 font-mono font-medium text-gray-900">{{ item.request_count }}</dd>
              </div>
              <div>
                <dt class="text-gray-500">{{ t("providerRuntime.errors") }}</dt>
                <dd
                  class="mt-0.5 font-mono font-medium"
                  :class="item.error_count > 0 ? 'text-red-600' : 'text-gray-900'"
                >
                  {{ item.error_count }}
                </dd>
              </div>
              <div>
                <dt class="text-gray-500">{{ t("providerRuntime.lastRequest") }}</dt>
                <dd class="mt-0.5 font-mono text-gray-700">{{ date(item.last_request_at) }}</dd>
              </div>
              <div>
                <dt class="text-gray-500">{{ t("providerRuntime.lastError") }}</dt>
                <dd class="mt-0.5 font-mono text-gray-700">{{ date(item.last_error_at) }}</dd>
              </div>
            </dl>
            <div class="mt-3 flex flex-wrap gap-2 border-t border-gray-100 pt-3">
              <Button as-child variant="outline" size="sm">
                <RouterLink :to="statisticsLink(item.provider_id)">{{ t("operationsStatistics.openStatistics") }}</RouterLink>
              </Button>
              <Button as-child variant="ghost" size="sm">
                <RouterLink :to="recordsLink(item.provider_id)">{{ t("operationsStatistics.recordsAndCost") }}</RouterLink>
              </Button>
            </div>
          </article>
        </div>

        <div
          class="app-table-region hidden overflow-hidden rounded-xl border border-gray-200/80 bg-white md:block"
          :class="{ 'opacity-60 transition-opacity': loading }"
        >
          <Table scroll>
            <TableHeader sticky>
              <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
                <TableHead class="text-xs font-medium text-gray-500">{{ t("providerRuntime.providerId") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("providerRuntime.requests") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("providerRuntime.success") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("providerRuntime.errors") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("providerRuntime.cancelled") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("providerRuntime.lastRequest") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("providerRuntime.lastError") }}</TableHead>
                <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("operationsStatistics.drilldown") }}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              <TableRow
                v-for="item in snapshot.items"
                :key="item.provider_id"
                tabindex="0"
                class="cursor-pointer border-b border-gray-100 transition-colors hover:bg-gray-50/70"
                @click="router.push({ name: RouteName.ProviderDetail, params: { id: item.provider_id } })"
                @keydown.enter="router.push({ name: RouteName.ProviderDetail, params: { id: item.provider_id } })"
              >
                <TableCell class="font-mono font-medium text-gray-900">
                  <RouterLink
                    class="underline-offset-4 hover:underline"
                    :to="{ name: RouteName.ProviderDetail, params: { id: item.provider_id } }"
                    @click.stop
                    @keydown.stop
                  >
                    {{ item.provider_id }}
                  </RouterLink>
                </TableCell>
                <TableCell class="font-mono text-sm tabular-nums text-gray-900">{{ item.request_count }}</TableCell>
                <TableCell class="font-mono text-sm tabular-nums text-emerald-700">{{ item.success_count }}</TableCell>
                <TableCell
                  class="font-mono text-sm tabular-nums"
                  :class="item.error_count > 0 ? 'font-medium text-red-600' : 'text-gray-500'"
                >
                  {{ item.error_count }}
                </TableCell>
                <TableCell class="font-mono text-sm tabular-nums text-gray-500">{{ item.cancelled_count }}</TableCell>
                <TableCell class="whitespace-nowrap font-mono text-xs text-gray-600">{{ date(item.last_request_at) }}</TableCell>
                <TableCell class="whitespace-nowrap font-mono text-xs text-gray-600">{{ date(item.last_error_at) }}</TableCell>
                <TableCell>
                  <div class="flex justify-end gap-1.5" @click.stop @keydown.stop>
                    <Button as-child variant="outline" size="sm" class="h-8 px-2.5 text-xs">
                      <RouterLink :to="statisticsLink(item.provider_id)">{{ t("operationsStatistics.openStatistics") }}</RouterLink>
                    </Button>
                    <Button as-child variant="ghost" size="sm" class="h-8 px-2.5 text-xs text-gray-600 hover:text-gray-950">
                      <RouterLink :to="recordsLink(item.provider_id)">{{ t("operationsStatistics.recordsAndCost") }}</RouterLink>
                    </Button>
                  </div>
                </TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>
      </template>
    </template>
  </div>
</template>
