<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import SensitiveContentSummary from "@/components/sensitive-content/SensitiveContentSummary.vue";
import RecordTransformSide from "./RecordTransformSide.vue";
import type { RequestDiagnosticFacts } from "@/services/types";
import { formatDate, formatMilliseconds } from "../composables/recordFormat";
defineProps<{ loading: boolean; error: string | null; facts: RequestDiagnosticFacts | null }>();
defineEmits<{ retry: [] }>();
const { t, te } = useI18n();
const label = (value: string) => te(`recordPage.diagnostics.enum.${value}`) ? t(`recordPage.diagnostics.enum.${value}`) : t("common.notAvailable");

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

<template>
  <div class="p-4 sm:p-5" data-request-diagnostics>
    <!-- Loading Skeleton -->
    <div v-if="loading" class="space-y-4">
      <div v-for="i in 3" :key="i" class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <div class="h-4 w-28 animate-pulse rounded bg-gray-100" />
        <div class="mt-3 grid gap-3 sm:grid-cols-2">
          <div class="h-10 animate-pulse rounded bg-gray-50" />
          <div class="h-10 animate-pulse rounded bg-gray-50" />
        </div>
      </div>
    </div>

    <!-- Error State -->
    <div
      v-else-if="error"
      class="flex flex-col items-center gap-3 rounded-xl border border-red-200/80 bg-red-50/40 px-4 py-12 text-center"
    >
      <p class="text-sm font-medium text-red-700" role="alert">{{ error }}</p>
      <Button variant="outline" size="sm" class="h-8 rounded-md bg-white text-xs shadow-none" @click="$emit('retry')">{{ t("common.retry") }}</Button>
    </div>

    <!-- Loaded Facts -->
    <div v-else-if="facts" class="flex flex-col gap-4">
      <!-- Basic Facts -->
      <section class="flex flex-col gap-3 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5" data-processing-basics>
        <div class="flex flex-wrap items-center justify-between gap-2 border-b border-gray-100 pb-3">
          <h3 class="text-sm font-semibold text-gray-900">{{ t('recordDiagnosticLabels.basicFacts') }}</h3>
          <div class="flex flex-wrap items-center gap-1.5">
            <span
              class="inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium"
              :class="statusBadgeClass(facts.status)"
            >
              <span class="size-1.5 rounded-full" :class="statusDotClass(facts.status)" />
              {{ label(facts.status) }}
            </span>
            <Badge variant="outline" class="rounded-full text-[11px]">{{ label(facts.detail.terminal_stage) }}</Badge>
            <Badge v-if="facts.request_source === 'ADMIN_DIAGNOSTIC'" variant="secondary" class="rounded-full text-[11px]">
              {{ t('recordUsageLabels.adminDiagnostic') }}
            </Badge>
          </div>
        </div>

        <dl class="grid grid-cols-1 gap-x-5 gap-y-3 text-sm sm:grid-cols-2">
          <div>
            <dt class="text-[11px] font-medium text-gray-500">{{ t('recordUsageLabels.requestId') }}</dt>
            <dd class="mt-1 break-all font-mono text-xs text-gray-900">{{ facts.request_id }}</dd>
          </div>
          <div v-if="facts.detail.request_contract">
            <dt class="text-[11px] font-medium text-gray-500">{{ t('recordMoneyLabels.requestContract') }}</dt>
            <dd class="mt-1 text-xs font-medium text-gray-900">{{ label(facts.detail.request_contract) }}</dd>
          </div>
          <div v-if="facts.detail.downstream_url" class="sm:col-span-2">
            <dt class="text-[11px] font-medium text-gray-500">{{ t('recordMoneyLabels.downstreamUrl') }}</dt>
            <dd class="mt-1 break-all rounded-md bg-gray-50 px-2.5 py-1.5 font-mono text-xs text-gray-800">{{ facts.detail.downstream_url }}</dd>
          </div>
          <div v-if="facts.detail.downstream_http_status !== undefined">
            <dt class="text-[11px] font-medium text-gray-500">{{ t('recordMoneyLabels.httpStatus') }}</dt>
            <dd class="mt-1 font-mono text-xs font-medium text-gray-900 tabular-nums">{{ facts.detail.downstream_http_status }}</dd>
          </div>
        </dl>

        <div
          v-if="facts.error_code || facts.detail.error_summary"
          class="space-y-1 rounded-lg border border-red-200/80 bg-red-50/70 px-3 py-2.5 text-xs text-red-700"
        >
          <p v-if="facts.error_code" class="break-words font-medium">{{ label(facts.error_code) }}</p>
          <p v-if="facts.detail.error_summary" class="whitespace-pre-wrap break-words text-red-600/90">{{ facts.detail.error_summary }}</p>
        </div>
      </section>

      <!-- Request Transform -->
      <RecordTransformSide :title="t('recordDiagnosticLabels.request')" :status="facts.request_transform_status" :side="facts.transform.request" />

      <!-- Protection & Patch -->
      <section class="flex flex-col gap-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5" data-processing-protection>
        <SensitiveContentSummary :summary="facts.sensitive_content" />
        <div class="flex flex-col gap-2.5" data-saved-patch>
          <div class="flex flex-wrap items-center gap-2">
            <h3 class="text-sm font-semibold text-gray-900">{{ t('recordMoneyLabels.patch') }}</h3>
            <Badge v-if="facts.detail.patch" variant="outline" class="rounded-full text-[11px]">
              {{ t(`recordMoneyLabels.patchStatuses.${facts.detail.patch.result}`) }}
            </Badge>
          </div>
          <template v-if="facts.detail.patch">
            <div class="flex flex-wrap gap-x-5 gap-y-1.5 text-xs text-gray-700">
              <p v-if="facts.detail.patch.planned_rules">{{ t('recordMoneyLabels.plannedRules', { count: facts.detail.patch.planned_rules.length }) }}</p>
              <p v-if="facts.detail.patch.overrides?.length">{{ t('recordMoneyLabels.overrides', { count: facts.detail.patch.overrides.length }) }}</p>
              <p v-if="facts.detail.patch.failed_rule">{{ t('recordMoneyLabels.failedRule', { version: facts.detail.patch.failed_rule.version_id, ordinal: facts.detail.patch.failed_rule.rule_ordinal }) }}</p>
            </div>
            <p v-if="facts.detail.patch.evaluation_issue" class="rounded-md border border-red-200/80 bg-red-50/70 px-2.5 py-1.5 text-xs text-red-700">
              {{ t(`recordMoneyLabels.patchIssues.${facts.detail.patch.evaluation_issue.code}`) }}
            </p>
            <p v-if="facts.detail.patch.conflicts?.length" class="rounded-md border border-red-200/80 bg-red-50/70 px-2.5 py-1.5 text-xs text-red-700">
              {{ t('recordMoneyLabels.conflicts', { count: facts.detail.patch.conflicts.length }) }}
            </p>
          </template>
          <p v-else class="text-xs text-gray-500">{{ t('recordDiagnosticLabels.patchMissing') }}</p>
        </div>
      </section>

      <!-- Upstream Facts -->
      <section class="flex flex-col gap-3 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5" data-processing-upstream>
        <h3 class="text-sm font-semibold text-gray-900">{{ t('recordDiagnosticLabels.upstreamFacts') }}</h3>
        <dl
          v-if="facts.detail.actual_upstream_method || facts.detail.actual_upstream_url || facts.detail.upstream_request_sent_at !== undefined"
          class="grid grid-cols-1 gap-x-5 gap-y-3 text-xs sm:grid-cols-2"
        >
          <div v-if="facts.detail.actual_upstream_method">
            <dt class="text-[11px] font-medium text-gray-500">{{ t('recordMoneyLabels.upstreamMethod') }}</dt>
            <dd class="mt-1">
              <span class="inline-flex rounded border border-gray-200 bg-gray-50 px-1.5 py-0.5 font-mono text-[11px] font-semibold text-gray-800">
                {{ facts.detail.actual_upstream_method }}
              </span>
            </dd>
          </div>
          <div v-if="facts.detail.upstream_request_sent_at !== undefined">
            <dt class="text-[11px] font-medium text-gray-500">{{ t('recordDiagnosticLabels.sentAt') }}</dt>
            <dd class="mt-1 text-gray-900 tabular-nums">{{ formatDate(facts.detail.upstream_request_sent_at) }}</dd>
          </div>
          <div v-if="facts.detail.upstream_response_headers_after_ms !== undefined">
            <dt class="text-[11px] font-medium text-gray-500">{{ t('recordDiagnosticLabels.responseHeaders') }}</dt>
            <dd class="mt-1 font-mono text-gray-900 tabular-nums">{{ formatMilliseconds(facts.detail.upstream_response_headers_after_ms) }}</dd>
          </div>
          <div v-if="facts.detail.upstream_first_body_chunk_after_ms !== undefined">
            <dt class="text-[11px] font-medium text-gray-500">{{ t('recordDiagnosticLabels.firstBody') }}</dt>
            <dd class="mt-1 font-mono text-gray-900 tabular-nums">{{ formatMilliseconds(facts.detail.upstream_first_body_chunk_after_ms) }}</dd>
          </div>
          <div v-if="facts.detail.actual_upstream_url" class="sm:col-span-2">
            <dt class="text-[11px] font-medium text-gray-500">{{ t('recordMoneyLabels.upstreamUrl') }}</dt>
            <dd class="mt-1 break-all rounded-md bg-gray-50 px-2.5 py-1.5 font-mono text-xs text-gray-800">{{ facts.detail.actual_upstream_url }}</dd>
          </div>
        </dl>
        <p v-else class="text-xs text-gray-500">{{ t('recordDiagnosticLabels.upstreamMissing') }}</p>
      </section>

      <!-- Response Transform -->
      <RecordTransformSide :title="t('recordDiagnosticLabels.response')" :status="facts.response_transform_status" :side="facts.transform.response" />
    </div>
  </div>
</template>
