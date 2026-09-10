<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { FileText, Pencil } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { ProviderRuntimeItem, ProviderRuntimeLevel } from "@/services/types";
import type { ProviderRuntimeMetric } from "../types";
import { formatSafeSourceBaseUrl } from "@/utils/sourceEvidence";
import { providerTransformDiagnosticsView } from "../composables/transformDiagnosticsPresentation";

const props = defineProps<{
  items: ProviderRuntimeItem[];
  buildPrimaryMetrics: (item: ProviderRuntimeItem) => ProviderRuntimeMetric[];
  formatDateTime: (value: number | null | undefined) => string;
  runtimeBadgeClass: (level: ProviderRuntimeLevel) => string;
  runtimeLevelLabel: (level: ProviderRuntimeLevel) => string;
}>();

const emit = defineEmits<{
  editProvider: [providerId: number, sourceId: number];
  viewRecords: [item: ProviderRuntimeItem];
  viewTransformRecords: [item: ProviderRuntimeItem];
}>();

const { t: $t } = useI18n();
const transformView = (item: ProviderRuntimeItem) =>
  providerTransformDiagnosticsView(item.transform_diagnostics);
const transformLabel = (item: ProviderRuntimeItem) => {
  const view = transformView(item);
  return view.outcome
    ? $t(`recordPage.diagnostics.enum.${view.outcome}`)
    : $t(`providerRuntimePage.transform.status.${view.state}`);
};
</script>

<template>
  <div class="grid grid-cols-1 gap-4 xl:hidden">
    <article
      v-for="item in props.items"
      :key="item.source_id"
      class="rounded-xl border border-gray-200 bg-white"
    >
      <div class="flex flex-col gap-4 px-4 py-4 sm:px-5">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-2">
              <h3 class="text-base font-semibold text-gray-900">
                {{ item.provider_name }}
              </h3>
              <Badge :class="props.runtimeBadgeClass(item.runtime_level)">
                {{ props.runtimeLevelLabel(item.runtime_level) }}
              </Badge>
            </div>
            <p class="mt-1 truncate font-mono text-xs text-gray-400" :title="item.provider_key">
              {{ item.provider_key }}
            </p>
          </div>
          <div class="flex flex-wrap gap-1.5">
            <Button
              variant="ghost"
              size="sm"
              class="h-7 px-2 text-xs text-gray-500"
              @click="emit('editProvider', item.provider_id, item.source_id)"
            >
              <Pencil class="mr-1 h-3.5 w-3.5" />
              {{ $t("providerRuntimePage.editProvider") }}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              class="h-7 px-2 text-xs text-gray-500"
              @click="emit('viewRecords', item)"
            >
              <FileText class="mr-1 h-3.5 w-3.5" />
              {{ $t("providerRuntimePage.viewRecords") }}
            </Button>
            <Badge variant="outline" class="bg-gray-50 text-[11px] text-gray-500">
              {{ $t("providerRuntimePage.metrics.models") }}: {{ item.enabled_model_count }}
            </Badge>
            <Badge variant="outline" class="bg-gray-50 text-[11px] text-gray-500">
              {{ $t("providerRuntimePage.metrics.credentials") }}:
              {{ item.enabled_provider_credential_count }}
            </Badge>
            <Badge variant="outline" class="bg-gray-50 text-[11px] text-gray-500">
              {{ $t("providerRuntimePage.metrics.proxy") }}:
              {{ item.source_use_proxy ? $t("common.yes") : $t("common.no") }}
            </Badge>
          </div>
        </div>
      </div>

      <div class="space-y-4 px-4 pb-4 sm:px-5">
        <div class="rounded-lg border border-gray-200 bg-gray-50/60 px-3 py-3">
          <div class="flex flex-wrap items-center gap-2">
            <span class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
              {{ $t("providerRuntimePage.source.title") }}
            </span>
            <Badge variant="outline" class="font-mono text-[10px]">
              {{ item.source_profile_type }}
            </Badge>
          </div>
          <p class="mt-2 truncate font-mono text-xs text-gray-600" :title="formatSafeSourceBaseUrl(item.source_base_url, '-')">
            {{ formatSafeSourceBaseUrl(item.source_base_url, "-") }}
          </p>
          <p class="mt-1 font-mono text-[11px] text-gray-400">
            source #{{ item.source_id }}
          </p>
          <div class="mt-3 flex min-w-0 items-center justify-between gap-2 border-t border-gray-200 pt-3">
            <span class="shrink-0 text-[11px] font-medium uppercase tracking-wide text-gray-500">
              {{ $t("providerRuntimePage.table.transform") }}
            </span>
            <button
              v-if="transformView(item).canDrillDown"
              type="button"
              class="flex min-w-0 items-center gap-2 rounded text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-gray-300"
              :aria-label="$t('providerRuntimePage.transform.viewRecords', {
                outcome: transformLabel(item),
                count: transformView(item).requestCount,
              })"
              @click="emit('viewTransformRecords', item)"
            >
              <Badge class="max-w-full truncate" :class="transformView(item).badgeClass">
                {{ transformLabel(item) }}
              </Badge>
              <span class="shrink-0 text-xs text-gray-600">
                {{ $t("providerRuntimePage.transform.requests", {
                  count: transformView(item).requestCount,
                }) }}
              </span>
            </button>
            <Badge v-else class="max-w-full truncate" :class="transformView(item).badgeClass">
              {{ transformLabel(item) }}
            </Badge>
          </div>
        </div>

        <div
          v-if="item.runtime_state_backend_degraded && item.runtime_state_backend_error"
          class="rounded-lg border border-orange-200 bg-orange-50 px-3 py-2 text-xs text-orange-700"
        >
          {{
            $t("providerRuntimePage.backendStatus.itemError", {
              error: item.runtime_state_backend_error,
            })
          }}
        </div>

        <div class="grid grid-cols-2 gap-px overflow-hidden rounded-lg border border-gray-200 bg-gray-100 sm:grid-cols-4">
          <div
            v-for="metric in props.buildPrimaryMetrics(item)"
            :key="metric.label"
            class="bg-white px-3 py-3"
          >
            <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
              {{ metric.label }}
            </p>
            <p class="mt-1 text-sm font-semibold text-gray-900">
              {{ metric.value }}
            </p>
          </div>
        </div>

        <div class="grid grid-cols-1 gap-px overflow-hidden rounded-lg border border-gray-200 bg-gray-100 text-sm text-gray-600 sm:grid-cols-2">
          <div class="bg-white px-3 py-3">
            <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
              {{ $t("providerRuntimePage.metrics.lastRequest") }}
            </p>
            <p class="mt-1 text-gray-900">{{ props.formatDateTime(item.last_request_at) }}</p>
          </div>
          <div class="bg-white px-3 py-3">
            <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
              {{ $t("providerRuntimePage.metrics.lastSuccess") }}
            </p>
            <p class="mt-1 text-gray-900">{{ props.formatDateTime(item.last_success_at) }}</p>
          </div>
          <div class="bg-white px-3 py-3 sm:col-span-2">
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
                  {{ $t("providerRuntimePage.metrics.lastError") }}
                </p>
                <p class="mt-1 text-gray-900">{{ props.formatDateTime(item.last_error_at) }}</p>
              </div>
            </div>
            <p class="mt-2 break-words text-xs text-gray-500">
              {{ item.last_error_summary || $t("providerRuntimePage.detail.noError") }}
            </p>
          </div>
        </div>

        <div>
          <div class="rounded-lg bg-gray-50/70 px-3 py-3">
            <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
              {{ $t("providerRuntimePage.detail.statusCode") }}
            </p>
            <div v-if="item.status_code_breakdown.length" class="mt-2 flex flex-wrap gap-2">
              <Badge
                v-for="statusCode in item.status_code_breakdown"
                :key="statusCode.status_code"
                variant="secondary"
                class="font-mono text-[11px]"
              >
                {{ statusCode.status_code }} · {{ statusCode.count }}
              </Badge>
            </div>
            <p v-else class="mt-2 text-xs text-gray-500">
              {{ $t("providerRuntimePage.detail.noStatusCode") }}
            </p>
          </div>

        </div>
      </div>
    </article>
  </div>
</template>
