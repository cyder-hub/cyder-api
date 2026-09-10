<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { CircleAlert, Loader2 } from "lucide-vue-next";

import SectionHeader from "@/components/SectionHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type {
  DashboardOperationsSection,
  DashboardProviderSignalItem,
  TransformDiagnosticIssueAggregate,
  TransformDiagnosticOutcome,
  UsageAggregate,
} from "@/services/types";
import type {
  DashboardFormatCount,
  DashboardFormatDateTime,
  DashboardFormatLatency,
  DashboardFormatLatencyCoverage,
  DashboardFormatPercentage,
  DashboardRuntimeLevelClass,
  DashboardRuntimeLevelLabel,
} from "../types";

const props = defineProps<{
  loading: boolean;
  error: string | null;
  operationsSection: DashboardOperationsSection;
  degradedProviders: DashboardProviderSignalItem[];
  formatCount: DashboardFormatCount;
  formatPercentage: DashboardFormatPercentage;
  formatLatency: DashboardFormatLatency;
  formatLatencyCoverage: DashboardFormatLatencyCoverage;
  formatDateTime: DashboardFormatDateTime;
  runtimeLevelBadgeClass: DashboardRuntimeLevelClass;
  runtimeLevelLabel: DashboardRuntimeLevelLabel;
  topTransformIssues: TransformDiagnosticIssueAggregate[];
  transformOutcomeBadgeClass: (outcome: TransformDiagnosticOutcome) => string;
  transformOutcomeLabel: (outcome: TransformDiagnosticOutcome) => string;
}>();

const emit = defineEmits<{
  viewRuntime: [];
  viewRecords: [];
  viewTransformOutcome: [outcome: TransformDiagnosticOutcome];
  viewTransformIssue: [issue: TransformDiagnosticIssueAggregate];
}>();

const { t: $t } = useI18n();

function formatKnownTokenLowerBound(usage: UsageAggregate) {
  const knownCount =
    usage.token_uncached_input.known_count +
    usage.token_cache_write.known_count +
    usage.token_cache_read.known_count +
    usage.token_output.known_count;
  return knownCount > 0
    ? props.formatCount(usage.known_token_lower_bound)
    : $t("common.notAvailable");
}
</script>

<template>
  <div
    v-if="props.loading"
    class="flex items-center justify-center rounded-lg border border-gray-200 bg-white px-4 py-16"
  >
    <Loader2 class="mr-2 h-4 w-4 animate-spin text-gray-400" />
    <span class="text-sm text-gray-500">{{ $t("common.loading") }}</span>
  </div>

  <div
    v-else-if="props.error"
    class="flex flex-col items-center justify-center rounded-lg border border-red-200 bg-red-50 px-4 py-16 text-center"
  >
    <CircleAlert class="mb-3 h-8 w-8 stroke-1 text-red-500" />
    <p class="text-sm font-medium text-red-500">
      {{ $t("dashboard.errorLoading", { error: props.error }) }}
    </p>
  </div>

  <div v-else class="flex flex-col gap-4 h-full">
    <section class="rounded-lg border border-gray-200 bg-white">
      <SectionHeader
        :title="$t('dashboard.sections.operations.title')"
        class="border-b border-gray-100 px-4 py-4 sm:px-6"
      />
      <div class="app-stack-sm px-4 py-4 sm:px-6">
        <div class="border-b border-gray-100 pb-4">
          <div class="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
            <div class="min-w-0">
              <p class="text-sm font-medium text-gray-900">
                {{ $t("dashboard.transform.title") }}
              </p>
              <p class="mt-1 text-xs leading-5 text-gray-500">
                {{ $t("dashboard.transform.window", {
                  window: $t(`providerRuntimePage.window.${props.operationsSection.transform_diagnostics.window}`),
                  scope: props.formatCount(props.operationsSection.transform_diagnostics.scope_request_count),
                }) }}
              </p>
            </div>
            <Badge
              v-if="props.operationsSection.transform_diagnostics.scope_request_count === 0"
              variant="outline"
              class="border-gray-200 bg-gray-50 text-gray-600"
            >
              {{ $t("dashboard.transform.noSamples") }}
            </Badge>
            <Badge
              v-else-if="props.operationsSection.transform_diagnostics.attention_request_count === 0"
              variant="outline"
              class="border-emerald-200 bg-emerald-50 text-emerald-700"
            >
              {{ $t("dashboard.transform.healthy") }}
            </Badge>
            <Badge v-else variant="outline" class="border-orange-200 bg-orange-50 text-orange-800">
              {{ $t("dashboard.transform.attention", {
                count: props.formatCount(props.operationsSection.transform_diagnostics.attention_request_count),
              }) }}
            </Badge>
          </div>

          <div class="mt-3 flex flex-wrap gap-2" :aria-label="$t('dashboard.transform.distribution')">
            <button
              v-for="bucket in props.operationsSection.transform_diagnostics.outcomes"
              :key="bucket.outcome"
              type="button"
              class="rounded-full focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-gray-300 disabled:cursor-default disabled:opacity-50"
              :disabled="bucket.request_count === 0"
              :aria-label="$t('dashboard.transform.outcomeRecords', {
                outcome: props.transformOutcomeLabel(bucket.outcome),
                count: props.formatCount(bucket.request_count),
              })"
              @click="emit('viewTransformOutcome', bucket.outcome)"
            >
              <Badge variant="outline" :class="props.transformOutcomeBadgeClass(bucket.outcome)">
                {{ props.transformOutcomeLabel(bucket.outcome) }}
                <span class="ml-1 font-mono">{{ props.formatCount(bucket.request_count) }}</span>
              </Badge>
            </button>
          </div>

          <div v-if="props.topTransformIssues.length" class="mt-4">
            <p class="text-xs font-medium uppercase tracking-wide text-gray-500">
              {{ $t("dashboard.transform.topIssues") }}
            </p>
            <ul class="mt-2 divide-y divide-gray-100 border-y border-gray-100">
              <li v-for="issue in props.topTransformIssues" :key="[
                issue.downstream_protocol,
                issue.upstream_protocol,
                issue.outcome,
                issue.action,
                issue.reason_code,
                issue.failure_origin,
              ].join('-')">
                <button
                  type="button"
                  class="flex w-full min-w-0 items-start justify-between gap-3 py-2.5 text-left hover:bg-gray-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-gray-300"
                  @click="emit('viewTransformIssue', issue)"
                >
                  <span class="min-w-0">
                    <span class="block truncate text-xs font-medium text-gray-800">
                      {{ $t(`recordPage.diagnostics.enum.${issue.reason_code}`) }}
                    </span>
                    <span class="mt-1 block truncate font-mono text-[10px] text-gray-500">
                      {{ issue.downstream_protocol }} →
                      {{ issue.upstream_protocol || $t("dashboard.transform.unknownUpstream") }}
                      · {{ issue.action }} ·
                      {{ issue.failure_origin || $t("dashboard.transform.noFailureOrigin") }}
                    </span>
                  </span>
                  <span class="flex shrink-0 flex-col items-end gap-1">
                    <Badge variant="outline" :class="props.transformOutcomeBadgeClass(issue.outcome)">
                      {{ props.transformOutcomeLabel(issue.outcome) }}
                    </Badge>
                    <span class="text-[10px] text-gray-500">
                      {{ $t("dashboard.transform.affectedRequests", {
                        count: props.formatCount(issue.affected_request_count),
                      }) }}
                    </span>
                  </span>
                </button>
              </li>
            </ul>
          </div>
        </div>

        <div class="border-b border-gray-100 pb-4">
          <div class="border-b border-gray-100 px-4 py-3">
            <p class="text-sm font-medium text-gray-900">
              {{ $t("dashboard.operationsGroups.degraded") }}
            </p>
          </div>
          <ul v-if="props.degradedProviders.length" class="divide-y divide-gray-100">
            <li
              v-for="item in props.degradedProviders"
              :key="`unstable-${item.provider_id}-${item.runtime_level}`"
              class="px-4 py-3"
            >
              <div class="flex items-start justify-between gap-3">
                <div class="min-w-0">
                  <p class="truncate text-sm font-medium text-gray-900">
                    {{ item.provider_name || item.provider_key }}
                  </p>
                  <p class="mt-1 font-mono text-xs text-gray-500">
                    {{ item.provider_key }}
                  </p>
                </div>
                <Badge :class="props.runtimeLevelBadgeClass(item.runtime_level)">
                  {{ props.runtimeLevelLabel(item.runtime_level) }}
                </Badge>
              </div>
              <div class="mt-3">
                <Button variant="outline" size="sm" @click="emit('viewRuntime')">
                  {{ $t("dashboard.actions.viewRuntime") }}
                </Button>
              </div>
            </li>
          </ul>
          <div v-else class="px-4 py-5 text-sm text-gray-500">
            {{ $t("dashboard.empty.noDegradedProviders") }}
          </div>
        </div>

        <div class="border-b border-gray-100 pb-4">
          <div class="border-b border-gray-100 px-4 py-3">
            <p class="text-sm font-medium text-gray-900">
              {{ $t("dashboard.operationsGroups.topErrors") }}
            </p>
          </div>
          <ul
            v-if="props.operationsSection.operational_signals.top_error_providers.length"
            class="divide-y divide-gray-100"
          >
            <li
              v-for="item in props.operationsSection.operational_signals.top_error_providers"
              :key="`error-${item.provider_id}`"
              class="px-4 py-3"
            >
              <div class="flex items-start justify-between gap-3">
                <div class="min-w-0">
                  <p class="truncate text-sm font-medium text-gray-900">
                    {{ item.provider_name || item.provider_key }}
                  </p>
                  <p class="mt-1 text-xs text-gray-500">
                    {{ $t("dashboard.metrics.errors") }}
                    {{ props.formatCount(item.error_count) }}
                    · {{ $t("dashboard.metrics.successRate") }}
                    {{ props.formatPercentage(item.success_rate) }}
                  </p>
                  <p class="mt-1 text-xs text-gray-400">
                    {{ $t("dashboard.metrics.lastError") }}
                    {{ props.formatDateTime(item.last_error_at) }}
                  </p>
                </div>
                <Button variant="outline" size="sm" @click="emit('viewRecords')">
                  {{ $t("dashboard.actions.viewRecords") }}
                </Button>
              </div>
            </li>
          </ul>
          <div v-else class="px-4 py-5 text-sm text-gray-500">
            {{ $t("dashboard.empty.noErrors") }}
          </div>
        </div>

      </div>
    </section>

    <section class="rounded-lg border border-gray-200 bg-white">
      <SectionHeader
        :title="$t('dashboard.sections.topProviders.title')"
        class="border-b border-gray-100 px-4 py-4 sm:px-6"
      />
      <div class="px-4 py-4 sm:px-6">
        <ul v-if="props.operationsSection.top_providers.length" class="divide-y divide-gray-100">
          <li
            v-for="item in props.operationsSection.top_providers"
            :key="item.provider_id"
            class="py-3 first:pt-0 last:pb-0"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <p class="truncate text-sm font-medium text-gray-900">
                  {{ item.provider_name || item.provider_key }}
                </p>
                <p class="mt-1 font-mono text-xs text-gray-500">
                  {{ item.provider_key }}
                </p>
                <p class="mt-1 text-xs text-gray-500">
                  {{ $t("dashboard.metrics.requests") }}
                  {{ props.formatCount(item.request_count) }}
                  · {{ $t("dashboard.metrics.successRate") }}
                  {{ props.formatPercentage(item.success_rate) }}
                </p>
                <p class="mt-1 text-xs text-gray-500">
                  {{ $t("dashboard.metrics.knownTokenLowerBound") }}
                  {{ formatKnownTokenLowerBound(item.usage) }}
                  · {{ $t("dashboard.metrics.usageGaps") }}
                  {{ props.formatCount(item.usage.token_usage_gap_count) }}
                </p>
              </div>
              <div class="text-right">
                <div class="mt-1 space-y-0.5 text-xs text-gray-400">
                  <p>
                    {{ $t("dashboard.kpi.firstResponseBody") }}
                    {{ props.formatLatencyCoverage(
                      item.avg_time_to_first_response_body_ms,
                      item.time_to_first_response_body_sample_count,
                    ) }}
                  </p>
                  <p>
                    {{ $t("dashboard.kpi.ttft") }}
                    {{ props.formatLatencyCoverage(item.avg_ttft_ms, item.ttft_sample_count) }}
                  </p>
                  <p>
                    {{ $t("dashboard.kpi.avgLatency") }}
                    {{ props.formatLatencyCoverage(item.avg_total_latency_ms, item.total_latency_sample_count) }}
                  </p>
                </div>
              </div>
            </div>
          </li>
        </ul>
        <div v-else class="py-12 text-center text-sm text-gray-500">
          {{ $t("dashboard.empty.noTopProviders") }}
        </div>
      </div>
    </section>

    <section class="rounded-lg border border-gray-200 bg-white">
      <SectionHeader
        :title="$t('dashboard.sections.topModels.title')"
        class="border-b border-gray-100 px-4 py-4 sm:px-6"
      />
      <div class="px-4 py-4 sm:px-6">
        <ul v-if="props.operationsSection.top_models.length" class="divide-y divide-gray-100">
          <li
            v-for="item in props.operationsSection.top_models"
            :key="`${item.provider_id}-${item.model_id}`"
            class="py-3 first:pt-0 last:pb-0"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <p class="truncate text-sm font-medium text-gray-900">
                  {{ item.public_name || item.upstream_model_name || $t("common.notAvailable") }}
                </p>
                <p class="mt-1 font-mono text-xs text-gray-500">
                  {{ item.provider_key }} / {{ item.upstream_model_name || item.public_name }}
                </p>
                <p class="mt-1 text-xs text-gray-500">
                  {{ $t("dashboard.metrics.requests") }}
                  {{ props.formatCount(item.request_count) }}
                  · {{ $t("dashboard.metrics.totalTokens") }}
                  {{ formatKnownTokenLowerBound(item.usage) }}
                  · {{ $t("dashboard.metrics.usageGaps") }}
                  {{ props.formatCount(item.usage.token_usage_gap_count) }}
                </p>
              </div>
            </div>
          </li>
        </ul>
        <div v-else class="py-12 text-center text-sm text-gray-500">
          {{ $t("dashboard.empty.noTopModels") }}
        </div>
      </div>
    </section>
  </div>
</template>
