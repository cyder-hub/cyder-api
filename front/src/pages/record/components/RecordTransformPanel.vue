<template>
  <div class="px-4 py-5 sm:px-6 sm:py-6">
    <div>
      <h3 class="text-sm font-semibold text-gray-900">
        {{ t("recordPage.diagnostics.transform.title") }}
      </h3>
      <p class="mt-1 max-w-2xl text-xs leading-5 text-gray-500">
        {{ t("recordPage.diagnostics.transform.description") }}
      </p>
    </div>

    <div v-if="loading" class="flex min-h-64 items-center justify-center">
      <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
      <span class="text-sm text-gray-500">
        {{ t("recordPage.diagnostics.loading") }}
      </span>
    </div>
    <div
      v-else-if="error"
      class="mt-4 rounded-lg border border-red-200 bg-red-50 p-4"
    >
      <div class="flex gap-3">
        <CircleAlert class="mt-0.5 h-5 w-5 flex-none text-red-500" />
        <div>
          <p class="text-sm font-semibold text-red-900">
            {{ t("recordPage.diagnostics.errorTitle") }}
          </p>
          <p class="mt-1 text-xs leading-5 text-red-700">{{ error }}</p>
          <Button class="mt-3" size="sm" variant="outline" @click="$emit('retry')">
            <RotateCcw class="mr-2 h-4 w-4" />
            {{ t("common.retry") }}
          </Button>
        </div>
      </div>
    </div>
    <template v-else-if="diagnostics">
      <div
        v-if="diagnostics.has_truncation"
        class="mt-4 flex gap-3 rounded-lg border border-amber-200 bg-amber-50 p-4"
        role="status"
      >
        <TriangleAlert class="mt-0.5 h-5 w-5 flex-none text-amber-600" />
        <p class="text-xs leading-5 text-amber-900">
          {{ t("recordPage.diagnostics.truncatedWarning") }}
        </p>
      </div>

      <div class="mt-5 rounded-lg border border-gray-200 bg-gray-50 px-4 py-3">
        <p class="text-[11px] font-semibold uppercase tracking-wide text-gray-500">
          {{ t("recordPage.diagnostics.transform.protocolPath") }}
        </p>
        <div class="mt-2 flex flex-wrap items-center gap-2 text-sm text-gray-900">
          <span class="font-mono text-xs font-semibold">
            {{ t(`recordPage.diagnostics.enum.${diagnostics.transform_context.downstream_protocol}`) }}
          </span>
          <ArrowRight class="h-4 w-4 text-gray-400" aria-hidden="true" />
          <span
            v-if="diagnostics.transform_context.upstream_protocol"
            class="font-mono text-xs font-semibold"
          >
            {{ t(`recordPage.diagnostics.enum.${diagnostics.transform_context.upstream_protocol}`) }}
          </span>
          <span v-else class="text-xs text-gray-500">
            {{ t("recordPage.diagnostics.transform.upstreamNotFrozen") }}
          </span>
        </div>
      </div>

      <div class="mt-5 space-y-5">
        <section
          v-for="segmentView in segmentViews"
          :key="segmentView.key"
          :aria-labelledby="`transform-segment-${segmentView.key}`"
          class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5"
          :class="segmentView.status === 'EVIDENCE_INCOMPLETE' ? 'border-red-200' : ''"
        >
          <div class="flex flex-wrap items-start justify-between gap-3">
            <div>
              <p class="text-[11px] font-semibold uppercase tracking-wide text-gray-500">
                {{ t("recordPage.diagnostics.transform.segment") }}
              </p>
              <h4
                :id="`transform-segment-${segmentView.key}`"
                class="mt-1 text-sm font-semibold text-gray-900"
              >
                {{ segmentLabel(segmentView.segment) }}
              </h4>
            </div>
            <Badge
              :variant="segmentView.status === 'EVIDENCE_INCOMPLETE' ? 'destructive' : 'outline'"
              :class="statusBadgeClass(segmentView.status)"
            >
              {{ t(`recordPage.diagnostics.transform.status.${segmentView.status}.label`) }}
            </Badge>
          </div>

          <div
            v-if="segmentView.status !== 'OBSERVED'"
            class="mt-4 rounded-lg border border-dashed border-gray-200 bg-gray-50 px-4 py-4"
            :class="segmentView.status === 'EVIDENCE_INCOMPLETE' ? 'border-red-200 bg-red-50' : ''"
          >
            <p
              class="text-xs leading-5 text-gray-600"
              :class="segmentView.status === 'EVIDENCE_INCOMPLETE' ? 'text-red-800' : ''"
            >
              {{ t(`recordPage.diagnostics.transform.status.${segmentView.status}.description`) }}
            </p>
          </div>

          <template v-else-if="segmentView.summary">
            <div class="mt-4 flex flex-wrap items-center gap-2 border-t border-gray-100 pt-4">
              <span class="text-xs font-medium text-gray-500">
                {{ t("recordPage.diagnostics.transform.highestOutcome") }}
              </span>
              <Badge
                :variant="outcomeBadgeVariant(segmentView.summary.detail.highest_outcome)"
                :class="outcomeBadgeClass(segmentView.summary.detail.highest_outcome)"
              >
                {{ t(`recordPage.diagnostics.enum.${segmentView.summary.detail.highest_outcome}`) }}
              </Badge>
            </div>

            <dl class="mt-4 grid grid-cols-2 gap-3 sm:grid-cols-5">
              <div
                v-for="metric in summaryMetrics(segmentView.summary)"
                :key="metric.label"
                class="rounded-lg border border-gray-100 bg-gray-50 px-3 py-3"
              >
                <dt class="text-[11px] leading-4 text-gray-500">
                  {{ t(`recordPage.diagnostics.transform.metrics.${metric.label}`) }}
                </dt>
                <dd class="mt-1 font-mono text-sm font-semibold text-gray-900">
                  {{ metric.value }}
                </dd>
              </div>
            </dl>

            <div class="mt-5 grid gap-5 lg:grid-cols-2">
              <div>
                <h5 class="text-xs font-semibold text-gray-700">
                  {{ t("recordPage.diagnostics.transform.outcomes") }}
                </h5>
                <dl class="mt-2 divide-y divide-gray-100 rounded-lg border border-gray-100">
                  <div
                    v-for="outcome in outcomeCounts(segmentView.summary)"
                    :key="outcome.key"
                    class="flex items-center justify-between gap-3 px-3 py-2"
                  >
                    <dt class="text-xs text-gray-600">
                      {{ t(`recordPage.diagnostics.enum.${outcome.key}`) }}
                    </dt>
                    <dd class="font-mono text-xs font-semibold text-gray-900">
                      {{ outcome.count }}
                    </dd>
                  </div>
                </dl>
              </div>
              <div>
                <h5 class="text-xs font-semibold text-gray-700">
                  {{ t("recordPage.diagnostics.transform.omissions") }}
                </h5>
                <dl class="mt-2 divide-y divide-gray-100 rounded-lg border border-gray-100">
                  <div
                    v-for="omission in omissionCounts(segmentView.summary)"
                    :key="omission.key"
                    class="flex items-center justify-between gap-3 px-3 py-2"
                  >
                    <dt class="text-xs text-gray-600">
                      {{ t(`recordPage.diagnostics.enum.${omission.key}`) }}
                    </dt>
                    <dd class="font-mono text-xs font-semibold text-gray-900">
                      {{ omission.count }}
                    </dd>
                  </div>
                </dl>
              </div>
            </div>

            <div class="mt-5 border-t border-gray-100 pt-5">
              <div class="flex items-center justify-between gap-3">
                <h5 class="text-xs font-semibold text-gray-700">
                  {{ t("recordPage.diagnostics.transform.groupedIssues") }}
                </h5>
                <Badge variant="outline" class="font-mono">
                  {{ segmentView.issues.length }}
                </Badge>
              </div>
              <p v-if="segmentView.issues.length === 0" class="mt-2 text-xs leading-5 text-gray-500">
                {{ t("recordPage.diagnostics.transform.noGroupedIssues") }}
              </p>
              <ol v-else class="mt-3 space-y-3">
                <li v-for="issue in segmentView.issues" :key="issue.sequence">
                  <DiagnosticEventCard :event="issue" />
                </li>
              </ol>
            </div>
          </template>

          <div
            v-else
            class="mt-4 rounded-lg border border-red-200 bg-red-50 px-4 py-4 text-xs leading-5 text-red-800"
          >
            {{ t("recordPage.diagnostics.transform.observedSummaryMissing") }}
          </div>
        </section>
      </div>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import {
  ArrowRight,
  CircleAlert,
  Loader2,
  RotateCcw,
  TriangleAlert,
} from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type {
  RequestDiagnosticTimeline,
  TransformOutcome,
  TransformSegment,
  TransformSegmentStatus,
} from "@/services/types";
import {
  transformOmittedIssueFactCount,
  transformSegmentViews,
  type TransformSummaryEvent,
} from "../composables/diagnosticPresentation";
import DiagnosticEventCard from "./DiagnosticEventCard.vue";

const props = defineProps<{
  loading: boolean;
  error: string | null;
  diagnostics: RequestDiagnosticTimeline | null;
}>();

defineEmits<{
  retry: [];
}>();

const { t } = useI18n();

const segmentViews = computed(() =>
  props.diagnostics ? transformSegmentViews(props.diagnostics) : [],
);

const segmentLabel = (segment: TransformSegment | null) =>
  segment
    ? t(`recordPage.diagnostics.enum.${segment}`)
    : t("recordPage.diagnostics.transform.responseNotFrozen");

const statusBadgeClass = (status: TransformSegmentStatus) => {
  if (status === "OBSERVED") return "border-gray-900 bg-gray-900 text-white";
  if (status === "NOT_REQUIRED") return "bg-gray-50 text-gray-700";
  return "";
};

const outcomeBadgeVariant = (outcome: TransformOutcome) =>
  outcome === "FATAL_ERROR" || outcome === "EXPLICIT_REJECT"
    ? "destructive"
    : "outline";

const outcomeBadgeClass = (outcome: TransformOutcome) =>
  outcome === "CONTROLLED_LOSS_MINOR" ||
  outcome === "CONTROLLED_LOSS_MAJOR" ||
  outcome === "OBSERVATION_DEGRADED"
    ? "border-amber-300 bg-amber-50 text-amber-800"
    : "";

const summaryMetrics = (event: TransformSummaryEvent) => [
  { label: "totalFacts", value: event.detail.total_fact_count },
  { label: "rawRetained", value: event.detail.internal_retained_count },
  { label: "rawDropped", value: event.detail.internal_dropped_count },
  { label: "issueGroups", value: event.detail.issue_group_retained_count },
  { label: "issueFactsOmitted", value: transformOmittedIssueFactCount(event.detail) },
];

const outcomeCounts = (event: TransformSummaryEvent) => [
  { key: "PASSTHROUGH", count: event.detail.passthrough_count },
  { key: "LOSSLESS", count: event.detail.lossless_count },
  { key: "CONTROLLED_LOSS_MINOR", count: event.detail.controlled_loss_minor_count },
  { key: "CONTROLLED_LOSS_MAJOR", count: event.detail.controlled_loss_major_count },
  { key: "OBSERVATION_DEGRADED", count: event.detail.observation_degraded_count },
  { key: "EXPLICIT_REJECT", count: event.detail.explicit_reject_count },
  { key: "FATAL_ERROR", count: event.detail.fatal_error_count },
];

const omissionCounts = (event: TransformSummaryEvent) => [
  { key: "FATAL_ERROR", count: event.detail.omitted_fatal_issue_fact_count },
  { key: "EXPLICIT_REJECT", count: event.detail.omitted_reject_issue_fact_count },
  { key: "CONTROLLED_LOSS_MAJOR", count: event.detail.omitted_major_loss_issue_fact_count },
  {
    key: "OBSERVATION_DEGRADED",
    count: event.detail.omitted_observation_degraded_issue_fact_count,
  },
  { key: "CONTROLLED_LOSS_MINOR", count: event.detail.omitted_minor_loss_issue_fact_count },
];
</script>
