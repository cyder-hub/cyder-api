<template>
  <div
    data-diagnostic-timeline
    class="space-y-8 px-4 py-5 sm:px-6 sm:py-6"
  >
    <section aria-labelledby="record-diagnostic-timeline-heading">
      <div class="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h3
            id="record-diagnostic-timeline-heading"
            class="text-sm font-semibold text-gray-900"
          >
            {{ t("recordPage.diagnostics.timeline.title") }}
          </h3>
          <p class="mt-1 max-w-2xl text-xs leading-5 text-gray-500">
            {{ t("recordPage.diagnostics.timeline.description") }}
          </p>
        </div>
        <Badge variant="outline">
          {{ t("recordPage.diagnostics.lifecycle.synthesized") }}
        </Badge>
      </div>

      <div v-if="detailLoading" class="mt-4 flex items-center text-sm text-gray-500">
        <Loader2 class="mr-2 h-4 w-4 animate-spin text-gray-400" />
        {{ t("recordPage.detail.loading") }}
      </div>
      <div
        v-else-if="detailError"
        class="mt-4 rounded-lg border border-red-200 bg-red-50 p-4"
      >
        <p class="text-sm font-medium text-red-800">
          {{ t("recordPage.diagnostics.lifecycle.unavailable") }}
        </p>
        <p class="mt-1 text-xs leading-5 text-red-700">{{ detailError }}</p>
        <Button class="mt-3" size="sm" variant="outline" @click="$emit('retry-detail')">
          <RotateCcw class="mr-2 h-4 w-4" />
          {{ t("common.retry") }}
        </Button>
      </div>
      <p v-else-if="!record" class="mt-4 text-sm text-gray-500">
        {{ t("recordPage.detail.noRecord") }}
      </p>
    </section>

    <section aria-labelledby="record-diagnostic-events-heading">
      <div class="sr-only">
        <h3 id="record-diagnostic-events-heading">
          {{ t("recordPage.diagnostics.timeline.title") }}
        </h3>
      </div>

      <div v-if="diagnosticsLoading" class="flex min-h-48 items-center justify-center">
        <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
        <span class="text-sm text-gray-500">
          {{ t("recordPage.diagnostics.loading") }}
        </span>
      </div>
      <div
        v-else-if="diagnosticsError"
        class="rounded-lg border border-red-200 bg-red-50 p-4"
      >
        <div class="flex gap-3">
          <CircleAlert class="mt-0.5 h-5 w-5 flex-none text-red-500" />
          <div>
            <p class="text-sm font-semibold text-red-900">
              {{ t("recordPage.diagnostics.errorTitle") }}
            </p>
            <p class="mt-1 text-xs leading-5 text-red-700">{{ diagnosticsError }}</p>
            <Button class="mt-3" size="sm" variant="outline" @click="$emit('retry-diagnostics')">
              <RotateCcw class="mr-2 h-4 w-4" />
              {{ t("common.retry") }}
            </Button>
          </div>
        </div>
      </div>
      <template v-else-if="diagnostics">
        <div
          v-if="diagnostics.has_truncation && !hasTruncationEvent"
          class="flex gap-3 rounded-lg border border-amber-200 bg-amber-50 p-4"
          role="status"
        >
          <TriangleAlert class="mt-0.5 h-5 w-5 flex-none text-amber-600" />
          <p class="text-xs leading-5 text-amber-900">
            {{ t("recordPage.diagnostics.truncatedWarning") }}
          </p>
        </div>

        <div
          v-if="timelineEntries.length === 0"
          class="rounded-lg border border-dashed border-gray-200 bg-gray-50 px-4 py-10 text-center"
        >
          <p class="text-sm font-medium text-gray-700">
            {{ t("recordPage.diagnostics.timeline.emptyTitle") }}
          </p>
          <p class="mt-1 text-xs leading-5 text-gray-500">
            {{ t("recordPage.diagnostics.timeline.emptyDescription") }}
          </p>
        </div>

        <ol
          v-else
          class="mt-4 space-y-3"
          :aria-label="t('recordPage.diagnostics.timeline.title')"
        >
          <li
            v-for="(entry, index) in timelineEntries"
            :key="entry.key"
            :data-diagnostic-entry="entry.type"
            class="relative pl-7"
          >
            <span
              v-if="index < timelineEntries.length - 1"
              class="absolute bottom-0 left-[0.34375rem] top-3 w-px bg-gray-200"
              aria-hidden="true"
            />
            <span
              class="absolute left-0 top-4 h-3 w-3 rounded-full border-2 border-gray-400 bg-white"
              aria-hidden="true"
            />

            <template v-if="entry.type === 'lifecycle'">
              <div class="rounded-lg border border-dashed border-gray-200 bg-gray-50 p-4">
                <div class="flex flex-wrap items-start justify-between gap-2">
                  <div class="min-w-0">
                    <p class="text-sm font-medium text-gray-900">
                      {{ t(`recordPage.diagnostics.lifecycle.anchors.${entry.anchor.key}`) }}
                    </p>
                    <p v-if="entry.anchor.description" class="mt-0.5 text-xs text-gray-500">
                      {{ entry.anchor.description }}
                    </p>
                  </div>
                  <span class="font-mono text-xs text-gray-500">
                    +{{ formatMilliseconds(entry.anchor.afterMs) }}
                  </span>
                </div>
              </div>
            </template>
            <DiagnosticEventCard
              v-else
              :event="entry.event"
            />
          </li>
        </ol>
      </template>
    </section>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import {
  CircleAlert,
  Loader2,
  RotateCcw,
  TriangleAlert,
} from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type {
  RequestDiagnosticTimeline,
  RequestRecordDetail,
} from "@/services/types";
import {
  diagnosticTimelineEntries,
  type DiagnosticTimelineLifecycleAnchor,
} from "../composables/diagnosticPresentation";
import { formatDate, formatMilliseconds } from "../composables/recordFormat";
import DiagnosticEventCard from "./DiagnosticEventCard.vue";

const props = defineProps<{
  detailLoading: boolean;
  detailError: string | null;
  record: RequestRecordDetail | null;
  diagnosticsLoading: boolean;
  diagnosticsError: string | null;
  diagnostics: RequestDiagnosticTimeline | null;
}>();

defineEmits<{
  "retry-detail": [];
  "retry-diagnostics": [];
}>();

const { t } = useI18n();

const lifecycleAnchors = computed<DiagnosticTimelineLifecycleAnchor[]>(() => {
  const record = props.record;
  if (!record) return [];
  const timing = record.timing;
  const anchors: DiagnosticTimelineLifecycleAnchor[] = [
    {
      key: "received",
      afterMs: 0,
      description: formatDate(timing.received_at),
    },
  ];
  const optionalAnchors: Array<[string, number | null]> = [
    ["upstreamSent", timing.upstream_request_sent_after_ms],
    ["upstreamHeaders", timing.upstream_response_headers_after_ms],
    ["upstreamFirstBody", timing.upstream_first_body_chunk_after_ms],
    ["downstreamFirstBody", timing.first_response_body_after_ms],
    ["firstToken", timing.first_token_after_ms],
  ];
  for (const [key, afterMs] of optionalAnchors) {
    if (afterMs != null) anchors.push({ key, afterMs });
  }
  anchors.push({
    key: "completed",
    afterMs: timing.total_duration_ms,
    description: `${t(`recordPage.diagnostics.enum.${record.outcome.status}`)} · ${t(`recordPage.diagnostics.enum.${record.outcome.terminal_stage}`)}`,
  });
  return anchors;
});

const timelineEntries = computed(() =>
  diagnosticTimelineEntries(
    lifecycleAnchors.value,
    props.diagnostics?.events ?? [],
  ),
);

const hasTruncationEvent = computed(() =>
  props.diagnostics?.events.some((event) => event.kind === "COLLECTION_TRUNCATED") ??
  false,
);
</script>
