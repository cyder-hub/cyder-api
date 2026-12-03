<template>
  <div class="p-4 sm:p-5">
    <!-- Initial Skeleton -->
    <div v-if="loading" class="space-y-4">
      <div class="rounded-xl border border-gray-200/80 bg-white p-4">
        <div class="flex flex-wrap gap-2">
          <div class="h-5 w-16 animate-pulse rounded-full bg-gray-100" />
          <div class="h-5 w-20 animate-pulse rounded-full bg-gray-100" />
          <div class="h-5 w-24 animate-pulse rounded-full bg-gray-100" />
        </div>
        <div class="mt-4 grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
          <div v-for="i in 8" :key="i" class="space-y-1.5">
            <div class="h-3 w-16 animate-pulse rounded bg-gray-100" />
            <div class="h-4 w-28 animate-pulse rounded bg-gray-100" />
          </div>
        </div>
      </div>
      <div class="rounded-xl border border-gray-200/80 bg-white p-4">
        <div class="h-4 w-28 animate-pulse rounded bg-gray-100" />
        <div class="mt-3 h-14 animate-pulse rounded-lg bg-gray-50" />
      </div>
    </div>

    <!-- Error State -->
    <div
      v-else-if="error"
      class="flex flex-col items-center justify-center rounded-xl border border-red-200/80 bg-red-50/40 px-4 py-12 text-center"
    >
      <p class="text-sm font-medium text-red-700">{{ error }}</p>
      <Button class="mt-4 h-8 rounded-md bg-white text-xs shadow-none" variant="outline" size="sm" @click="$emit('retry')">
        {{ t("common.retry") }}
      </Button>
    </div>

    <!-- Loaded Content -->
    <div v-else-if="record" class="space-y-4">
      <!-- Request Summary Card -->
      <section class="rounded-xl border border-gray-200/80 bg-white p-4">
        <div class="flex flex-wrap items-center gap-1.5 border-b border-gray-100 pb-3">
          <span
            class="inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium"
            :class="statusBadgeClass(record.status)"
          >
            <span class="size-1.5 rounded-full" :class="statusDotClass(record.status)" />
            {{ label(record.status) }}
          </span>
          <span class="inline-flex items-center rounded-full border border-gray-200 bg-gray-50 px-2.5 py-0.5 text-[11px] font-medium text-gray-700">
            {{ label(record.operation) }}
          </span>
          <span class="inline-flex items-center rounded-full border border-gray-200 bg-white px-2.5 py-0.5 text-[11px] text-gray-600">
            {{ label(record.detail.terminal_stage) }}
          </span>
          <Badge v-if="record.request_source === 'ADMIN_DIAGNOSTIC'" variant="secondary" class="rounded-full text-[11px]">
            {{ t("recordUsageLabels.adminDiagnostic") }}
          </Badge>
        </div>

        <!-- Balanced 2-Row × 4-Col Key Facts (only strictly paired items merged) -->
        <dl class="mt-3.5 grid gap-x-5 gap-y-3.5 sm:grid-cols-2 lg:grid-cols-4">
          <!-- Model (+ upstream reported model if present) -->
          <div class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.table.model") }}</dt>
            <dd class="mt-1 break-words text-sm font-medium text-gray-900">
              {{ record.requested_model_name ?? "—" }}
            </dd>
            <dd
              v-if="record.upstream_reported_model && record.upstream_reported_model !== record.requested_model_name"
              class="mt-0.5 truncate font-mono text-[11px] text-gray-500"
            >
              {{ t("recordMoneyLabels.upstreamReportedModel") }}: {{ record.upstream_reported_model }}
            </dd>
          </div>

          <!-- Request owner -->
          <div class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t(recordOwner(record).label) }}</dt>
            <dd class="mt-1 truncate text-sm font-medium text-gray-900">{{ recordOwner(record).name }}</dd>
          </div>

          <!-- API Key (+ Mask strictly paired) -->
          <div v-if="hasRecordConsumerKey(record)" class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.detail.fields.apiKey") }}</dt>
            <dd class="mt-1 truncate text-sm text-gray-900" data-record-key-name>{{ record.api_key_name }}</dd>
            <dd class="mt-0.5 truncate font-mono text-[11px] text-gray-500" data-record-key-mask>{{ record.api_key_mask }}</dd>
          </div>

          <!-- Provider (+ Credential Mask strictly paired) -->
          <div class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.detail.fields.provider") }}</dt>
            <dd class="mt-1 truncate text-sm text-gray-900" data-record-provider-name>
              {{ record.provider_name ?? "—" }}
            </dd>
            <dd v-if="record.provider_credential_mask" class="mt-0.5 truncate font-mono text-[11px] text-gray-500" data-record-provider-mask>
              {{ record.provider_credential_mask }}
            </dd>
            <dd v-if="record.request_source === 'ADMIN_DIAGNOSTIC'" class="mt-0.5 truncate font-mono text-[11px] text-gray-500">
              {{ label(record.channel_type) }} · {{ label(record.api_id) }}
            </dd>
          </div>

          <!-- Received Time -->
          <div class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.table.time") }}</dt>
            <dd class="mt-1 text-sm text-gray-900 tabular-nums">{{ formatDate(record.received_at) }}</dd>
          </div>

          <!-- Duration (+ First body / TTFT strictly paired latency breakdown) -->
          <div class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t("recordPage.detail.fields.totalDuration") }}</dt>
            <dd class="mt-1 font-mono text-sm font-medium text-gray-900 tabular-nums">
              {{ formatMilliseconds(record.total_duration_ms) }}
            </dd>
            <dd
              v-if="record.first_response_body_after_ms != null || record.first_token_after_ms != null"
              class="mt-0.5 flex flex-wrap items-center gap-x-2.5 gap-y-0.5 font-mono text-[11px] text-gray-500 tabular-nums"
            >
              <span v-if="record.first_response_body_after_ms != null">
                {{ t("recordUsageLabels.firstResponseBody") }} {{ formatMilliseconds(record.first_response_body_after_ms) }}
              </span>
              <span v-if="record.first_token_after_ms != null">
                TTFT {{ formatMilliseconds(record.first_token_after_ms) }}
              </span>
            </dd>
          </div>

          <!-- Response Visibility -->
          <div class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t("recordUsageLabels.visibility") }}</dt>
            <dd class="mt-1 text-sm text-gray-900">{{ label(record.visibility) }}</dd>
          </div>

          <!-- Usage Status -->
          <div v-if="record.totals.usage.status !== null" class="min-w-0">
            <dt class="text-[11px] font-medium text-gray-500">{{ t("recordMoneyLabels.usageStatus") }}</dt>
            <dd class="mt-1 text-sm text-gray-900">
              {{ t(`recordMoneyLabels.usageStatuses.${record.totals.usage.status}`) }}
            </dd>
          </div>
        </dl>

        <!-- Error Callout -->
        <div
          v-if="record.error_code"
          class="mt-3.5 flex items-center gap-2 rounded-lg border border-red-200/80 bg-red-50/70 px-3 py-2 text-xs font-medium text-red-700"
        >
          <span class="size-1.5 shrink-0 rounded-full bg-red-500" />
          <span>{{ label(record.error_code) }}</span>
        </div>
      </section>

      <!-- Usage & Cost Card -->
      <section class="rounded-xl border border-gray-200/80 bg-white p-4">
        <h2 class="mb-3 text-sm font-semibold text-gray-900">{{ t("recordUsageLabels.usageAndCost") }}</h2>
        <RecordUsageCostPanel :record="record" />
      </section>

      <!-- Diagnostics Shortcut Card -->
      <section class="flex items-center justify-between gap-3 rounded-xl border border-gray-200/80 bg-white px-4 py-2.5">
        <h2 class="text-sm font-semibold text-gray-900">{{ t("recordPage.detail.tabs.diagnostics") }}</h2>
        <Button
          variant="outline"
          size="sm"
          class="h-8 gap-1.5 rounded-md border-gray-200 bg-white text-xs font-medium text-gray-700 shadow-none hover:bg-gray-50 hover:text-gray-900"
          @click="$emit('open-diagnostics')"
        >
          {{ t("recordUsageLabels.openDiagnostics") }}
          <ArrowRight class="size-3.5" aria-hidden="true" />
        </Button>
      </section>
    </div>
  </div>
</template>

<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { ArrowRight } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { RequestRecordDetail } from "@/services/types";
import { formatDate, formatMilliseconds } from "../composables/recordFormat";
import { hasRecordConsumerKey, recordOwner } from "../composables/recordListPresentation";
import RecordUsageCostPanel from "./RecordUsageCostPanel.vue";

defineProps<{ loading: boolean; error: string | null; record: RequestRecordDetail | null }>();
defineEmits<{ retry: []; "open-diagnostics": [] }>();
const { t, te } = useI18n();
const label = (value: string | null) => {
  if (!value) return t("common.notAvailable");
  const key = `recordPage.diagnostics.enum.${value}`;
  return te(key) ? t(key) : t("common.notAvailable");
};

const statusBadgeClass = (status: string) => {
  if (status === "SUCCESS") return "border-emerald-200/80 bg-emerald-50/80 text-emerald-700";
  if (status === "ERROR") return "border-red-200/80 bg-red-50/80 text-red-700";
  if (status === "CANCELLED") return "border-amber-200/80 bg-amber-50/80 text-amber-700";
  return "border-gray-200 bg-gray-50 text-gray-700";
};

const statusDotClass = (status: string) => {
  if (status === "SUCCESS") return "bg-emerald-500";
  if (status === "ERROR") return "bg-red-500";
  if (status === "CANCELLED") return "bg-amber-500";
  return "bg-gray-400";
};
</script>
